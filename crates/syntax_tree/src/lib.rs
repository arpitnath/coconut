pub mod brackets;
pub mod outline;
mod queries;
mod scopes;
use std::cell::{Ref, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;
use std::time::Duration;

use arborium::tree_sitter::{InputEdit, ParseOptions, ParseState, Parser, Tree};
use brackets::BracketPair;
use instant::Instant;
use languages::Language;
use parking_lot::Mutex;
use queries::highlight_query::HighlightQuery;
pub use queries::highlight_query::{ColorMap, TextSlice};
use queries::indent_query::{IndentDelta, indentation_delta};
use rangemap::{RangeMap, RangeSet};
use string_offset::{ByteOffset, CharOffset};
use warp_editor::content::buffer::{
    Buffer, BufferSnapshot, ToBufferByteOffset, ToBufferCharOffset,
};
use warp_editor::content::edit::PreciseDelta;
use warp_editor::content::text::IndentUnit;
use warp_editor::content::version::BufferVersion;
use warp_editor::decoration::DecorationLayer;
use warpui_core::color::ColorU;
use warpui_core::text::point::Point;
use warpui_core::{AppContext, Entity, ModelContext, WeakModelHandle};

const MAX_SYNTAX_TREES: usize = 3;

/// Maximum buffer size in bytes for which we attempt to parse a syntax tree.
/// Files larger than this are skipped to avoid tree-sitter's super-linear
/// memory growth on large inputs. See this tree-sitter issue:
/// https://github.com/tree-sitter/tree-sitter/issues/222#issuecomment-435987441
const MAX_PARSE_BYTES: usize = 2 * 1024 * 1024; // 2 MB

/// Time a parse may block the main thread before it moves to the background.
const SYNC_PARSE_BUDGET: Duration = Duration::from_millis(1);

thread_local! {
    static PARSER: RefCell<Parser> = RefCell::new(Parser::new());
}
pub enum DecorationStateEvent {
    DecorationUpdated { version: BufferVersion },
}

enum ParseOutcome {
    Parsed(Tree),
    TooLarge,
    OverBudget,
}

struct LanguageQueries {
    language: Arc<Language>,
    syntax_query: HighlightQuery,
}

/// Single-entry cache for highlight queries.
/// Stores the most recent highlight computation result.
struct HighlightCache {
    key: HighlightCacheKey,
    highlights: RangeMap<CharOffset, ColorU>,
}

struct HighlightCacheKey {
    version: BufferVersion,
    ranges: RangeSet<CharOffset>,
    language_id: Option<arborium::tree_sitter::Language>,
}

impl HighlightCacheKey {
    /// Check if this cache entry matches the given content version, ranges, and language.
    fn matches(
        &self,
        version: BufferVersion,
        ranges: &RangeSet<CharOffset>,
        language_id: &Option<arborium::tree_sitter::Language>,
    ) -> bool {
        if self.version != version {
            return false;
        }
        if &self.language_id != language_id {
            return false;
        }
        // RangeSet derives PartialEq, so we can compare directly
        &self.ranges == ranges
    }
}

/// Manages the decoration styles derived from the underlying text source (e.g. syntax highlighting).
/// The updates are computed asynchronously and we notify the editor model upon completion via
/// DecorationUpdated event.
pub struct SyntaxTreeState {
    syntax_tree: Mutex<HashMap<BufferVersion, Tree>>,
    language_queries: Option<LanguageQueries>,
    buffer_version: BufferVersion,
    color_map: ColorMap,
    buffer_handle: WeakModelHandle<Buffer>,
    /// Version being parsed in the background; at most one parse runs and it is never aborted.
    parse_in_flight: Option<BufferVersion>,
    /// Newest content edited while a parse was in flight, parsed as soon as it lands.
    pending_parse: Option<BufferSnapshot>,
    sync_parse_budget: Duration,
    /// Cache for highlight results to avoid recomputing for the same viewport ranges.
    highlight_cache: RefCell<Option<HighlightCache>>,
}

impl SyntaxTreeState {
    pub fn new(
        buffer_handle: WeakModelHandle<Buffer>,
        buffer_version: BufferVersion,
        color_map: ColorMap,
    ) -> Self {
        Self {
            color_map,
            syntax_tree: Mutex::new(HashMap::new()),
            buffer_version,
            buffer_handle,
            parse_in_flight: None,
            pending_parse: None,
            sync_parse_budget: SYNC_PARSE_BUDGET,
            language_queries: None,
            highlight_cache: RefCell::new(None),
        }
    }

    pub fn set_language(&mut self, language: Arc<Language>) {
        self.language_queries = Some(LanguageQueries {
            syntax_query: HighlightQuery::new(&language.highlight_query, self.color_map),
            language,
        });
    }

    pub fn has_supported_highlighting(&self) -> bool {
        self.language_queries.is_some()
    }

    pub fn indent_unit(&self) -> Option<IndentUnit> {
        self.language_queries
            .as_ref()
            .map(|queries| queries.language.indent_unit)
    }

    pub fn bracket_pairs(&self) -> Option<&[(char, char)]> {
        self.language_queries
            .as_ref()
            .map(|queries| queries.language.bracket_pairs.as_slice())
    }

    pub fn comment_prefix(&self) -> Option<&str> {
        self.language_queries
            .as_ref()
            .and_then(|queries| queries.language.comment_prefix.as_ref())
            .map(|s| s.as_str())
    }

    /// Given multiple character ranges, return their corresponding highlight colors.
    /// If the tree is not ready or the buffer model has been deallocated, this returns None.
    pub fn highlights_in_ranges(
        &self,
        ranges: RangeSet<CharOffset>,
        render_content_version: Option<BufferVersion>,
        ctx: &AppContext,
    ) -> Option<Ref<'_, RangeMap<CharOffset, ColorU>>> {
        // If no render content version is provided, default the most recent content version.
        let buffer_version = render_content_version.unwrap_or(self.buffer_version);

        let language_id = self
            .language_queries
            .as_ref()
            .map(|q| q.language.grammar.clone());

        // Check cache first
        if let Ok(cache) = Ref::filter_map(self.highlight_cache.borrow(), |c| c.as_ref())
            && cache.key.matches(buffer_version, &ranges, &language_id)
        {
            // Return a borrowed reference to the cached highlights
            return Some(Ref::map(cache, |c| &c.highlights));
        }

        // Cache miss - compute highlights
        let mut syntax_tree_lock = self.syntax_tree.lock();
        let tree = syntax_tree_lock.get(&buffer_version)?;
        let buffer = self.buffer_handle.upgrade(ctx)?;
        let language_queries = self.language_queries.as_ref()?;

        let mut combined_highlights = RangeMap::new();

        // Iterate over all ranges and collect highlights for each
        for range in ranges.iter() {
            let highlights = language_queries.syntax_query.get_highlighted_chunks(
                range.clone(),
                &language_queries.language.highlight_query,
                buffer.as_ref(ctx),
                tree,
            );

            // Merge the highlights into the combined map
            for (highlight_range, color) in highlights.iter() {
                combined_highlights.insert(highlight_range.clone(), *color);
            }
        }

        // Once we have rendered content version X, we could discard syntax trees belonging to versions before X.
        if let Some(render_content_version) = render_content_version {
            let mut dropped: Vec<Tree> = syntax_tree_lock
                .extract_if(|version, _| *version < render_content_version)
                .map(|(_, tree)| tree)
                .collect();
            dropped.extend(Self::truncate_tree_state(
                &mut syntax_tree_lock,
                self.buffer_version,
            ));
            drop_trees_in_background(dropped, ctx);
        }

        // Store in cache before returning
        *self.highlight_cache.borrow_mut() = Some(HighlightCache {
            key: HighlightCacheKey {
                version: buffer_version,
                ranges,
                language_id,
            },
            highlights: combined_highlights,
        });

        // Return a borrowed reference to the cached highlights
        Ref::filter_map(self.highlight_cache.borrow(), |c| {
            c.as_ref().map(|cache| &cache.highlights)
        })
        .ok()
    }

    /// The bracket at `offset` and its partner, or `None` when the tree isn't ready or no bracket
    /// token touches the offset.
    pub fn matching_bracket(
        &self,
        offset: CharOffset,
        ctx: &AppContext,
    ) -> Option<BracketPair<CharOffset>> {
        let syntax_tree_lock = self.syntax_tree.lock();
        let tree = syntax_tree_lock.get(&self.buffer_version)?;
        let buffer = self.buffer_handle.upgrade(ctx)?;
        let buffer = buffer.as_ref(ctx);
        // The tree's bytes start at the buffer's second byte; see `parse_text`.
        let byte = offset
            .to_buffer_byte_offset(buffer)
            .as_usize()
            .checked_sub(1)?;
        let pair =
            brackets::matching_bracket(tree, byte, self.bracket_pairs().unwrap_or_default())?;
        let to_chars = |range: Range<usize>| {
            ByteOffset::from(range.start + 1).to_buffer_char_offset(buffer)
                ..ByteOffset::from(range.end + 1).to_buffer_char_offset(buffer)
        };
        Some(BracketPair {
            open: to_chars(pair.open),
            close: to_chars(pair.close),
        })
    }

    /// 0-based line ranges of the functions, classes and similar blocks around `line`, outermost
    /// first. Empty when the tree isn't ready.
    pub fn enclosing_scopes(&self, line: usize) -> Vec<RangeInclusive<usize>> {
        let syntax_tree_lock = self.syntax_tree.lock();
        syntax_tree_lock
            .get(&self.buffer_version)
            .map(|tree| scopes::enclosing_scopes(tree, line))
            .unwrap_or_default()
    }

    /// Given a point in buffer, return the absolute indentation level the point should have.
    pub fn indentation_at_point(&self, point: Point, ctx: &AppContext) -> Option<IndentDelta> {
        let syntax_tree_lock = self.syntax_tree.lock();
        let tree = syntax_tree_lock.get(&self.buffer_version)?;
        let buffer = self.buffer_handle.upgrade(ctx)?;
        let language_queries = self.language_queries.as_ref()?;

        indentation_delta(
            buffer.as_ref(ctx),
            tree,
            point,
            language_queries.language.indents_query.as_ref()?,
        )
    }

    /// Re-parse the tree based on the updated tree and source content, giving up once `budget`
    /// has elapsed.
    fn parse_text(
        content: &BufferSnapshot,
        old_tree: Option<&Tree>,
        language: &Language,
        budget: Option<Duration>,
    ) -> ParseOutcome {
        if content.byte_len() > MAX_PARSE_BYTES {
            return ParseOutcome::TooLarge;
        }
        PARSER.with(|parser| {
            let mut parser = parser.borrow_mut();
            parser
                .set_language(&language.grammar)
                .expect("incompatible grammar");
            let mut bytes = content.bytes();
            let mut callback = |byte_offset: usize, _point: arborium::tree_sitter::Point| {
                // Add 1 since the buffer is 1 indexed.
                bytes.seek(ByteOffset::from(byte_offset + 1));
                bytes.next().unwrap_or_default()
            };
            let started = Instant::now();
            let mut over_budget =
                |_: &ParseState| budget.is_some_and(|budget| started.elapsed() > budget);
            let options = ParseOptions::new().progress_callback(&mut over_budget);
            match parser.parse_with_options(&mut callback, old_tree, Some(options)) {
                Some(tree) => ParseOutcome::Parsed(tree),
                None => {
                    parser.reset();
                    ParseOutcome::OverBudget
                }
            }
        })
    }

    /// Parses `content` for the current buffer version: synchronously when it fits the budget,
    /// otherwise as the single background parse.
    fn start_parse(
        &mut self,
        content: BufferSnapshot,
        old_tree: Option<Tree>,
        ctx: &mut ModelContext<Self>,
    ) {
        let Some(language) = self
            .language_queries
            .as_ref()
            .map(|queries| queries.language.clone())
        else {
            return;
        };
        let version = self.buffer_version;

        if !self.sync_parse_budget.is_zero() {
            match Self::parse_text(
                &content,
                old_tree.as_ref(),
                &language,
                Some(self.sync_parse_budget),
            ) {
                ParseOutcome::Parsed(tree) => return self.install_tree(version, Some(tree), ctx),
                ParseOutcome::TooLarge => return self.install_tree(version, None, ctx),
                ParseOutcome::OverBudget => {}
            }
        }

        self.parse_in_flight = Some(version);
        ctx.spawn(
            async move {
                match Self::parse_text(&content, old_tree.as_ref(), &language, None) {
                    ParseOutcome::Parsed(tree) => Some(tree),
                    ParseOutcome::TooLarge | ParseOutcome::OverBudget => None,
                }
            },
            move |model, new_tree, ctx| {
                model.parse_in_flight = None;
                model.install_tree(version, new_tree, ctx);
                if let Some(content) = model.pending_parse.take() {
                    let tree = model.syntax_tree.lock().get(&model.buffer_version).cloned();
                    model.start_parse(content, tree, ctx);
                }
            },
        );
    }

    /// Stores a finished parse for `version`; `None` means the buffer was too large to parse.
    fn install_tree(
        &mut self,
        version: BufferVersion,
        new_tree: Option<Tree>,
        ctx: &mut ModelContext<Self>,
    ) {
        let mut syntax_tree_lock = self.syntax_tree.lock();
        let mut dropped = Vec::new();
        match new_tree {
            None => dropped.extend(syntax_tree_lock.remove(&version)),
            Some(new_tree) => {
                if let Some(old_tree) = syntax_tree_lock.get_mut(&version) {
                    dropped.push(std::mem::replace(old_tree, new_tree));
                } else if version == self.buffer_version {
                    syntax_tree_lock.insert(version, new_tree);
                    dropped.extend(Self::truncate_tree_state(
                        &mut syntax_tree_lock,
                        self.buffer_version,
                    ));
                } else {
                    dropped.push(new_tree);
                }
            }
        }
        drop(syntax_tree_lock);
        drop_trees_in_background(dropped, ctx);
        self.invalidate_highlight_cache_for_version(version);
        ctx.emit(DecorationStateEvent::DecorationUpdated { version });
    }

    /// Translate an incoming edit delta into an InputEdit for incrementally updating the syntax
    /// tree. Uses the precomputed byte edit info (which was captured from the correct intermediate
    /// buffer state) and `replaced_points` instead of re-deriving from the final buffer.
    fn delta_to_input_edit(delta: &PreciseDelta) -> InputEdit {
        // Convert 1-indexed ByteOffset values to 0-indexed for tree-sitter.
        let start_byte = delta.replaced_byte_range.start.as_usize().saturating_sub(1);
        let old_end_byte = delta.replaced_byte_range.end.as_usize().saturating_sub(1);

        InputEdit {
            start_byte,
            old_end_byte,
            new_end_byte: start_byte + delta.new_byte_length,
            start_position: point_to_syntax_point(delta.replaced_points.start),
            old_end_position: point_to_syntax_point(delta.replaced_points.end),
            new_end_position: point_to_syntax_point(delta.new_end_point),
        }
    }

    pub fn invalidate_highlight_cache_for_version(&self, version: BufferVersion) {
        // Check if the cache exists and if it matches the version being invalidated
        let mut cache = self.highlight_cache.borrow_mut();
        if let Some(ref cached) = *cache
            && cached.key.version == version
        {
            *cache = None;
        }
    }

    pub fn set_color_map(&mut self, color_map: ColorMap) {
        self.color_map = color_map;
        if let Some(language_query) = self.language_queries.take() {
            self.set_language(language_query.language);
        }
        // Clear highlight cache since colors have changed
        *self.highlight_cache.borrow_mut() = None;
    }

    /// Truncates the syntax tree cache to maintain the MAX_SYNTAX_TREES policy.
    /// Keeps the oldest MAX_SYNTAX_TREES - 1 versions and the provided content_version, and
    /// returns the evicted trees.
    fn truncate_tree_state(
        syntax_tree_lock: &mut HashMap<BufferVersion, Tree>,
        buffer_version: BufferVersion,
    ) -> Vec<Tree> {
        if syntax_tree_lock.len() <= MAX_SYNTAX_TREES {
            return Vec::new();
        }

        let mut versions: Vec<BufferVersion> = syntax_tree_lock.keys().copied().collect();
        versions.sort();

        let mut keep: HashSet<BufferVersion> = versions
            .iter()
            .take(MAX_SYNTAX_TREES - 1)
            .copied()
            .collect();
        keep.insert(buffer_version);

        syntax_tree_lock
            .extract_if(|v, _| !keep.contains(v))
            .map(|(_, tree)| tree)
            .collect()
    }
}

impl DecorationLayer for SyntaxTreeState {
    fn update_internal_state_with_delta(
        &mut self,
        deltas: &[PreciseDelta],
        version: BufferVersion,
        content: BufferSnapshot,
        ctx: &mut ModelContext<Self>,
    ) {
        if self.language_queries.is_none() {
            return;
        }

        let mut syntax_tree_lock = self.syntax_tree.lock();
        let mut tree = syntax_tree_lock.get(&self.buffer_version).cloned();
        let mut dropped = Vec::new();
        if let Some(tree) = &mut tree {
            for delta in deltas {
                let edit = Self::delta_to_input_edit(delta);
                tree.edit(&edit);
            }

            // We write to the tree immediately after editing first to prevent flickering in the render
            // state before reparsing gets completed.
            if let Some(existing) = syntax_tree_lock.get_mut(&version) {
                existing.clone_from(tree);
            } else {
                syntax_tree_lock.insert(version, tree.clone());
                dropped = Self::truncate_tree_state(&mut syntax_tree_lock, version);
            }
        }
        drop(syntax_tree_lock);
        drop_trees_in_background(dropped, ctx);

        self.buffer_version = version;
        if self.parse_in_flight.is_some() {
            self.pending_parse = Some(content);
        } else {
            self.start_parse(content, tree, ctx);
        }
    }
}

impl Entity for SyntaxTreeState {
    type Event = DecorationStateEvent;
}

fn drop_trees_in_background(trees: Vec<Tree>, ctx: &AppContext) {
    if !trees.is_empty() {
        ctx.background_executor()
            .spawn(async move { drop(trees) })
            .detach();
    }
}

/// Convert a 1-indexed buffer Point into a 0-indexed tree-sitter Point.
fn point_to_syntax_point(point: Point) -> arborium::tree_sitter::Point {
    // Subtracting 1 from row to convert from 1-indexed buffer rows to 0-indexed tree-sitter rows.
    arborium::tree_sitter::Point {
        row: point.row.saturating_sub(1) as usize,
        column: point.column as usize,
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
