use std::path::PathBuf;

use string_offset::ByteOffset;

/// A single submatch span within a matched line.
#[derive(Clone, Debug)]
pub struct Submatch {
    /// Byte offset into `line_text` where this submatch starts.
    pub byte_start: ByteOffset,
    /// Byte offset into `line_text` where this submatch ends (exclusive).
    pub byte_end: ByteOffset,
}

/// A single search match: one line in one file, with submatch highlights.
#[derive(Clone, Debug)]
pub struct Match {
    pub file_path: PathBuf,
    pub line_number: u32,
    pub line_text: String,
    pub submatches: Vec<Submatch>,
}

/// What to search for and which files to consider.
#[derive(Clone, Debug, Default)]
pub struct SearchOptions {
    pub pattern: String,
    /// When false, `pattern` is matched literally.
    pub regex: bool,
    /// When false, case is smart: insensitive unless the pattern has an uppercase letter.
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub multiline: bool,
    /// Gitignore-style globs; when non-empty, only matching files are searched.
    pub include: Vec<String>,
    /// Gitignore-style globs for files to skip.
    pub exclude: Vec<String>,
}

#[cfg(not(target_family = "wasm"))]
mod engine {
    use std::collections::HashMap;
    use std::io;
    use std::ops::Not;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_channel::Sender;
    use futures::stream::Stream;
    use grep::matcher::Matcher as _;
    use grep::regex::{RegexMatcher, RegexMatcherBuilder};
    use grep::searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
    use ignore::overrides::{Override, OverrideBuilder};
    use ignore::{WalkBuilder, WalkState};
    use string_offset::ByteOffset;

    use super::{Match, SearchOptions, Submatch};

    /// Maximum line length (in bytes) the searcher will tolerate.
    /// Files containing lines longer than this are skipped, preventing
    /// unbounded memory growth from minified or generated files.
    /// Only applied in single-line mode; multiline search needs the full file
    /// in memory so the limit would be per-file rather than per-line.
    const SEARCHER_LINE_HEAP_LIMIT: usize = 64 * 1024;

    const CHANNEL_CAPACITY: usize = 1024;

    /// File contents that replace what is on disk, keyed by path (e.g. unsaved editor buffers).
    pub type Overlay = HashMap<PathBuf, String>;

    fn build_matcher(options: &SearchOptions) -> anyhow::Result<RegexMatcher> {
        let mut builder = RegexMatcherBuilder::new();
        builder
            .fixed_strings(!options.regex)
            .word(options.whole_word)
            .multi_line(true);
        if options.case_sensitive {
            builder.case_insensitive(false);
        } else {
            builder.case_smart(true);
        }
        if !options.multiline {
            builder.line_terminator(Some(b'\n'));
        }
        Ok(builder.build(&options.pattern)?)
    }

    fn build_overrides(root: &Path, options: &SearchOptions) -> anyhow::Result<Override> {
        let mut builder = OverrideBuilder::new(root);
        for glob in &options.include {
            builder.add(glob)?;
        }
        for glob in &options.exclude {
            builder.add(&format!("!{glob}"))?;
        }
        Ok(builder.build()?)
    }

    struct MatchSink<'a> {
        matcher: &'a RegexMatcher,
        path: &'a Path,
        tx: &'a Sender<Match>,
        sent: &'a AtomicUsize,
    }

    impl Sink for MatchSink<'_> {
        type Error = io::Error;

        fn matched(&mut self, _: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, io::Error> {
            let bytes = mat.bytes();
            let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
            let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
            let Ok(line_text) = std::str::from_utf8(bytes) else {
                return Ok(true);
            };
            let mut submatches = Vec::new();
            self.matcher
                .find_iter(bytes, |m| {
                    submatches.push(Submatch {
                        byte_start: ByteOffset::from(m.start()),
                        byte_end: ByteOffset::from(m.end()),
                    });
                    true
                })
                .map_err(io::Error::other)?;
            let sent = self.tx.send_blocking(Match {
                file_path: self.path.to_path_buf(),
                line_number: mat.line_number().unwrap_or(0) as u32,
                line_text: line_text.to_owned(),
                submatches,
            });
            if sent.is_err() {
                return Ok(false);
            }
            self.sent.fetch_add(1, Ordering::Relaxed);
            Ok(true)
        }
    }

    /// A validated search, ready to run.
    struct Prepared {
        matcher: RegexMatcher,
        roots: Vec<(PathBuf, Override)>,
    }

    fn prepare(options: &SearchOptions, roots: &[PathBuf]) -> anyhow::Result<Prepared> {
        Ok(Prepared {
            matcher: build_matcher(options)?,
            roots: roots
                .iter()
                .map(|root| Ok((root.clone(), build_overrides(root, options)?)))
                .collect::<anyhow::Result<_>>()?,
        })
    }

    fn run(
        prepared: Prepared,
        options: &SearchOptions,
        overlay: &Overlay,
        tx: &Sender<Match>,
    ) -> usize {
        let Prepared { matcher, roots } = prepared;
        let sent = AtomicUsize::new(0);
        // ponytail: roots are walked one after another; walk them concurrently if multi-root search gets slow.
        for (root, overrides) in roots {
            if tx.is_closed() {
                break;
            }
            let walker = WalkBuilder::new(root)
                .require_git(false)
                .overrides(overrides)
                .build_parallel();
            walker.run(|| {
                let matcher = &matcher;
                let sent = &sent;
                let mut searcher = SearcherBuilder::new()
                    .binary_detection(BinaryDetection::quit(b'\x00'))
                    .line_number(true)
                    .multi_line(options.multiline)
                    .heap_limit(options.multiline.not().then_some(SEARCHER_LINE_HEAP_LIMIT))
                    .build();
                Box::new(move |entry| {
                    if tx.is_closed() {
                        return WalkState::Quit;
                    }
                    let entry = match entry {
                        Ok(entry) => entry,
                        Err(err) => {
                            log::warn!("search walk error: {err}");
                            return WalkState::Continue;
                        }
                    };
                    if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                        return WalkState::Continue;
                    }
                    let path = entry.path();
                    let mut sink = MatchSink {
                        matcher,
                        path,
                        tx,
                        sent,
                    };
                    let result = match overlay.get(path) {
                        Some(text) => searcher.search_slice(matcher, text.as_bytes(), &mut sink),
                        None => searcher.search_path(matcher, path, &mut sink),
                    };
                    if let Err(err) = result {
                        log::warn!("search error for {}: {err}", path.display());
                    }
                    WalkState::Continue
                })
            });
        }
        sent.into_inner()
    }

    /// Searches `roots` with a parallel, gitignore-aware walk, sending each
    /// match to `tx`. Files in `overlay` are searched from memory instead of
    /// disk. Stops early once `tx` is closed. Returns the number of matches sent.
    pub fn search_blocking(
        options: &SearchOptions,
        roots: &[PathBuf],
        overlay: &Overlay,
        tx: &Sender<Match>,
    ) -> anyhow::Result<usize> {
        Ok(run(prepare(options, roots)?, options, overlay, tx))
    }

    /// Validates the search, then runs it on a background thread and returns
    /// a stream of matches. Dropping the stream cancels the search.
    pub fn search_streaming(
        options: SearchOptions,
        roots: &[PathBuf],
        overlay: Arc<Overlay>,
    ) -> anyhow::Result<impl Stream<Item = Match> + use<>> {
        let prepared = prepare(&options, roots)?;
        let (tx, rx) = async_channel::bounded(CHANNEL_CAPACITY);
        std::thread::Builder::new()
            .name("project-search".to_owned())
            .spawn(move || run(prepared, &options, &overlay, &tx))?;
        Ok(rx)
    }
}

#[cfg(not(target_family = "wasm"))]
pub use engine::{Overlay, search_blocking, search_streaming};

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
