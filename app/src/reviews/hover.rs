use std::path::{Path, PathBuf};
use std::time::Duration;

use lsp::types::Location;
use lsp::{HoverContents, LspCapability, LspManagerModel};
use markdown_parser::{FormattedText, FormattedTextFragment, FormattedTextLine};
use string_offset::CharOffset;
use warp_core::ui::theme::color::internal_colors;
use warpui::elements::{
    Border, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CornerRadius, CrossAxisAlignment, Fill, Flex, FormattedTextElement, HighlightedHyperlink,
    ParentElement, Radius, ScrollbarWidth,
};
use warpui::r#async::Timer;
use warpui::{AppContext, Element, SingletonEntity, ViewContext, ViewHandle};

use super::{
    Appearance, CodeEditorRenderOptions, CodeEditorView, Focus, InitialBufferState, InteractionState, ReviewView,
    SMALL, VerticalExpansionBehavior, git, text,
};

const HOVER_DELAY: Duration = Duration::from_millis(300);
const CARD_WIDTH: f32 = 420.;
const CARD_HEIGHT: f32 = 240.;

enum Segment {
    Text(FormattedText),
    Code(ViewHandle<CodeEditorView>),
}

pub(super) struct HoverCard {
    name: String,
    after: Vec<Segment>,
    before: Vec<Segment>,
    scroll: ClippedScrollStateHandle,
}

#[derive(Default)]
pub(super) struct HoverState {
    seq: u64,
    word: Option<std::ops::Range<CharOffset>>,
    pub(super) card: Option<HoverCard>,
}

impl HoverState {
    pub(super) fn clear(&mut self) -> bool {
        self.seq += 1;
        self.word = None;
        self.card.take().is_some()
    }
}

fn base_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match path.extension() {
        Some(ext) => format!("{stem}.coconut-base.{}", ext.to_string_lossy()),
        None => format!("{stem}.coconut-base"),
    };
    path.with_file_name(name)
}

/// Where `name` sits in the base text: the whole-word match nearest `line` (zero-based).
pub(super) fn base_position(base: &str, name: &str, line: usize) -> Option<Location> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut best: Option<(usize, Location)> = None;
    for (index, text) in base.lines().enumerate() {
        let chars: Vec<char> = text.chars().collect();
        let needle: Vec<char> = name.chars().collect();
        let Some(at) = (0..chars.len().saturating_sub(needle.len().saturating_sub(1))).find(|&at| {
            chars[at..].starts_with(&needle)
                && (at == 0 || !is_word(chars[at - 1]))
                && chars.get(at + needle.len()).is_none_or(|c| !is_word(*c))
        }) else {
            continue;
        };
        let distance = index.abs_diff(line);
        if best.as_ref().is_none_or(|(d, _)| distance < *d) {
            let prefix: String = chars[..at].iter().collect();
            best = Some((
                distance,
                Location {
                    line: index,
                    column: lsp::encoding::utf16_len(&prefix),
                },
            ));
        }
    }
    best.map(|(_, location)| location)
}

fn sections_text(contents: &HoverContents) -> String {
    contents
        .sections
        .iter()
        .map(|section| section.value.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn segments(contents: HoverContents, ctx: &mut ViewContext<ReviewView>) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut pending: Vec<FormattedTextLine> = Vec::new();
    for section in contents.sections {
        let parsed = match lsp::MarkupKind::Markdown == section.kind {
            true => markdown_parser::parse_markdown(&section.value).ok(),
            false => None,
        }
        .unwrap_or_else(|| {
            FormattedText::new([FormattedTextLine::Line(vec![FormattedTextFragment::plain_text(
                section.value.clone(),
            )])])
        });
        for line in parsed.lines {
            match line {
                FormattedTextLine::CodeBlock(block) => {
                    if !pending.is_empty() {
                        out.push(Segment::Text(FormattedText::new(std::mem::take(&mut pending))));
                    }
                    let view = ctx.add_typed_action_view(|ctx| {
                        CodeEditorView::new(
                            None,
                            None,
                            CodeEditorRenderOptions::new(VerticalExpansionBehavior::InfiniteHeight),
                            ctx,
                        )
                        .with_can_show_diff_ui(false)
                        .with_show_line_numbers(false)
                    });
                    view.update(ctx, |view, ctx| {
                        view.set_show_current_line_highlights(false, ctx);
                        view.set_interaction_state(InteractionState::Selectable, ctx);
                        view.reset(InitialBufferState::plain_text(block.code.trim()), ctx);
                        view.set_language_with_name(&block.lang, ctx);
                    });
                    out.push(Segment::Code(view));
                }
                other => pending.push(other),
            }
        }
    }
    if !pending.is_empty() {
        out.push(Segment::Text(FormattedText::new(pending)));
    }
    out
}

impl ReviewView {
    pub(super) fn hovered(
        &mut self,
        offset: CharOffset,
        away: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let range = (!away)
            .then(|| {
                self.shown
                    .as_ref()?
                    .editor
                    .as_ref(ctx)
                    .word_range_at_offset(offset, ctx)
            })
            .flatten();
        let Some(range) = range else {
            if self.hover.clear() {
                ctx.notify();
            }
            return;
        };
        if self.hover.word.as_ref() == Some(&range) {
            return;
        }
        let changed = self.hover.clear();
        self.hover.word = Some(range.clone());
        let seq = self.hover.seq;
        ctx.spawn(Timer::after(HOVER_DELAY), move |me, _, ctx| {
            if me.hover.seq == seq {
                me.request_hover(range, seq, ctx);
            }
        });
        if changed {
            ctx.notify();
        }
    }

    fn request_hover(&mut self, range: std::ops::Range<CharOffset>, seq: u64, ctx: &mut ViewContext<Self>) {
        let (Some(review), Some(shown)) = (&self.review, &self.shown) else {
            return;
        };
        if shown.rev != review.head_sha || !matches!(shown.focus, Focus::File(_) | Focus::Repo(_)) {
            return;
        }
        let editor = shown.editor.as_ref(ctx);
        let name: String = (range.start.as_usize()..range.end.as_usize())
            .filter_map(|i| editor.char_at(CharOffset::from(i), ctx))
            .collect();
        if name.trim().is_empty() {
            return;
        }
        let at = editor.offset_to_lsp_position(range.start, ctx);
        let rel = shown.focus.path().to_string();
        let path = review.dir.join(&rel);
        let changed = review
            .file(&rel)
            .filter(|file| file.status != "A")
            .map(|file| file.old_path.clone().unwrap_or_else(|| rel.clone()));
        let (dir, base_sha, auth) = (review.dir.clone(), review.base_sha.clone(), self.auth.clone());
        let base = async move {
            match changed {
                Some(old) => Some(git::file_at(&dir, &base_sha, &old, &auth).await),
                None => None,
            }
        };
        ctx.spawn(base, move |me, base, ctx| {
            if me.hover.seq == seq {
                me.send_hover(name, path, at, base, seq, ctx);
            }
        });
    }

    fn send_hover(
        &mut self,
        name: String,
        path: PathBuf,
        at: Location,
        base: Option<String>,
        seq: u64,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(server) = LspManagerModel::as_ref(ctx)
            .servers_for_path(&path, ctx)
            .into_iter()
            .find(|server| {
                let server = server.as_ref(ctx);
                server.is_ready_for_requests() && server.supports(LspCapability::Hover)
            })
        else {
            return;
        };
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let before = base
            .and_then(|base| {
                let place = base_position(&base, &name, at.line)?;
                Some((base_path(&path), base, place))
            });
        let (open, hover, base_requests) = {
            let server = server.as_ref(ctx);
            let base_requests = before.map(|(vpath, base, place)| {
                (
                    server.did_open_document(vpath.clone(), base, 0),
                    server.hover(vpath, place),
                )
            });
            (
                server.did_open_document(path.clone(), text, 0),
                server.hover(path, at),
                base_requests,
            )
        };
        let work = async move {
            if let Ok(open) = open {
                let _ = open.await;
            }
            let after = match hover {
                Ok(hover) => hover.await.ok().flatten(),
                Err(_) => None,
            };
            let before = match base_requests {
                Some((open, Ok(hover))) => {
                    if let Ok(open) = open {
                        let _ = open.await;
                    }
                    hover.await.ok().flatten()
                }
                _ => None,
            };
            (after, before)
        };
        ctx.spawn(work, move |me, (after, before), ctx| {
            if me.hover.seq != seq {
                return;
            }
            let after = after.map(|h| h.contents).filter(|c| !c.is_empty());
            let before = before.map(|h| h.contents).filter(|c| !c.is_empty());
            let same = matches!((&after, &before), (Some(a), Some(b)) if sections_text(a) == sections_text(b));
            let before = if same { None } else { before };
            if after.is_none() && before.is_none() {
                return;
            }
            me.hover.card = Some(HoverCard {
                name,
                after: after.map(|c| segments(c, ctx)).unwrap_or_default(),
                before: before.map(|c| segments(c, ctx)).unwrap_or_default(),
                scroll: ClippedScrollStateHandle::default(),
            });
            ctx.notify();
        });
    }

    pub(super) fn render_hover(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let card = self.hover.card.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let render = |segments: &[Segment]| -> Vec<Box<dyn Element>> {
            segments
                .iter()
                .map(|segment| match segment {
                    Segment::Text(formatted) => FormattedTextElement::new(
                        formatted.clone(),
                        appearance.monospace_font_size(),
                        appearance.ui_font_family(),
                        appearance.monospace_font_family(),
                        theme.active_ui_text_color().into(),
                        HighlightedHyperlink::default(),
                    )
                    .finish(),
                    Segment::Code(view) => Container::new(ChildView::new(view).finish())
                        .with_padding_top(4.)
                        .with_horizontal_padding(8.)
                        .finish(),
                })
                .collect()
        };
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for element in render(&card.after) {
            column.add_child(element);
        }
        if !card.before.is_empty() {
            column.add_child(
                Container::new(text(
                    format!("before the change: {}", card.name),
                    SMALL + 1.,
                    muted,
                    appearance,
                ))
                .with_vertical_padding(4.)
                .finish(),
            );
            for element in render(&card.before) {
                column.add_child(element);
            }
        }
        let scrollable = ClippedScrollable::vertical(
            card.scroll.clone(),
            column.finish(),
            ScrollbarWidth::Auto,
            theme.disabled_ui_text_color().into(),
            theme.active_ui_text_color().into(),
            Fill::None,
        )
        .finish();
        Some(
            Container::new(
                ConstrainedBox::new(scrollable)
                    .with_width(CARD_WIDTH)
                    .with_max_height(CARD_HEIGHT)
                    .finish(),
            )
            .with_horizontal_padding(8.)
            .with_vertical_padding(6.)
            .with_background(theme.background())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .with_border(Border::all(1.).with_border_fill(internal_colors::neutral_4(theme)))
            .finish(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_nearest_whole_word() {
        let base = "fn a() {}\nfn run(x: u8) {}\nlet running = run(1);\n";
        let at = base_position(base, "run", 2).unwrap();
        assert_eq!((at.line, at.column), (2, 14));
        let at = base_position(base, "run", 0).unwrap();
        assert_eq!((at.line, at.column), (1, 3));
        assert!(base_position(base, "walk", 0).is_none());
    }

    #[test]
    fn base_path_stays_beside_the_file() {
        assert_eq!(base_path(Path::new("/a/b/c.ts")), PathBuf::from("/a/b/c.coconut-base.ts"));
    }
}
