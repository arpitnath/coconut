use std::path::{Path, PathBuf};

use lsp::types::Location;
use lsp::{LspCapability, LspManagerModel, LspServerModel};
use string_offset::CharOffset;
use warpui::elements::{CrossAxisAlignment, Flex, MouseStateHandle, ParentElement};
use warpui::{AppContext, Element, ModelHandle, SingletonEntity, ViewContext};

use super::{
    Appearance, FONT_SIZE, LineBarProvider, LineSelection, ReviewAction, ReviewView, SMALL, button,
    git, mono, text,
};

const MAX_ROWS: usize = 40;
const HISTORY_ROWS: &str = "10";

pub(super) struct Card {
    title: String,
    rows: Vec<CardRow>,
}

struct CardRow {
    label: String,
    sub: String,
    target: Option<(String, usize)>,
    mouse: MouseStateHandle,
}

pub struct Intel;

impl LineBarProvider for Intel {
    fn labels(&self, _: &LineSelection, _: &AppContext) -> Vec<String> {
        ["Go to definition", "Who uses", "Who touched this"]
            .map(String::from)
            .to_vec()
    }

    fn run(&self, item: usize, selection: &LineSelection, ctx: &mut ViewContext<ReviewView>) {
        let selection = LineSelection {
            path: selection.path.clone(),
            rev: selection.rev.clone(),
            start: selection.start,
            end: selection.end,
        };
        ctx.spawn(futures::future::ready(()), move |me, _, ctx| match item {
            0 | 1 => me.lookup(item == 1, &selection, ctx),
            _ => me.touched(&selection, ctx),
        });
    }
}

type Found = Vec<(PathBuf, usize)>;

impl ReviewView {
    /// The first name inside the selection, and where it sits in the file.
    fn symbol(&self, app: &AppContext) -> Option<(String, Location)> {
        let editor = self.shown.as_ref()?.editor.as_ref(app);
        let range = editor.selected_range(app)?;
        let selected = editor.selected_text(app)?;
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let start = selected.chars().position(is_word)?;
        let name: String = selected.chars().skip(start).take_while(|c| is_word(*c)).collect();
        let at = editor.offset_to_lsp_position(range.start + CharOffset::from(start), app);
        Some((name, at))
    }

    /// A ready language server for the file in the checkout; starts one when there is none yet.
    pub(super) fn server_for(
        &self,
        path: &Path,
        capability: LspCapability,
        ctx: &mut ViewContext<Self>,
    ) -> Option<ModelHandle<LspServerModel>> {
        let found = LspManagerModel::as_ref(ctx)
            .servers_for_path(path, ctx)
            .into_iter()
            .find(|server| {
                let server = server.as_ref(ctx);
                server.is_ready_for_requests() && server.supports(capability)
            });
        #[cfg(feature = "local_fs")]
        if found.is_none() {
            crate::code::local_code_editor::LocalCodeEditorView::start_lsp_for_path(
                path.to_path_buf(),
                ctx,
            );
        }
        found
    }

    fn lookup(&mut self, uses: bool, selection: &LineSelection, ctx: &mut ViewContext<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        if selection.rev != review.head_sha {
            self.show_toast("code intelligence reads the head: open the file first".into(), ctx);
            return;
        }
        let Some((name, at)) = self.symbol(ctx) else {
            self.show_toast("select a name".into(), ctx);
            return;
        };
        let dir = review.dir.clone();
        let path = dir.join(&selection.path);
        let capability = if uses {
            LspCapability::References
        } else {
            LspCapability::Definition
        };
        let Some(server) = self.server_for(&path, capability, ctx) else {
            self.show_toast("no language server is ready for this file yet".into(), ctx);
            return;
        };
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let (opened, definitions, references) = {
            let server = server.as_ref(ctx);
            (
                server.did_open_document(path.clone(), text, 0),
                (!uses).then(|| server.goto_definition(path.clone(), at.clone())),
                uses.then(|| server.find_references(path.clone(), at)),
            )
        };
        self.show_toast(
            format!("finding {} of {name}…", if uses { "uses" } else { "definition" }),
            ctx,
        );
        let title = format!("{} {name}", if uses { "uses of" } else { "definition of" });
        let work = async move {
            if let Ok(opened) = opened {
                let _ = opened.await;
            }
            let found: Found = if let Some(definitions) = definitions {
                definitions?
                    .await?
                    .into_iter()
                    .map(|found| (found.target.path, found.target.location.line))
                    .collect()
            } else if let Some(references) = references {
                references?
                    .await?
                    .into_iter()
                    .map(|found| (found.file_path, found.range.start.line))
                    .collect()
            } else {
                Vec::new()
            };
            anyhow::Ok(found)
        };
        ctx.spawn(work, move |me, result, ctx| {
            let found = match result {
                Ok(found) => found,
                Err(err) => {
                    me.show_toast(format!("{err:#}"), ctx);
                    return;
                }
            };
            let inside: Vec<(String, usize)> = found
                .iter()
                .filter_map(|(path, line)| {
                    let rel = path.strip_prefix(&dir).ok()?;
                    Some((rel.to_string_lossy().into_owned(), line + 1))
                })
                .collect();
            match (found.first(), inside.as_slice()) {
                (None, _) => me.show_toast(format!("{title}: nothing found"), ctx),
                (Some((outside, _)), []) => {
                    me.show_toast(format!("{title}: outside the checkout, {}", outside.display()), ctx)
                }
                (_, [(path, line)]) if !uses => me.open_at(path.clone(), *line, ctx),
                _ => {
                    let rows = inside
                        .into_iter()
                        .take(MAX_ROWS)
                        .map(|(path, line)| CardRow {
                            label: format!("{path}:{line}"),
                            sub: line_text(&dir, &path, line),
                            target: Some((path, line)),
                            mouse: MouseStateHandle::default(),
                        })
                        .collect();
                    me.card = Some(Card { title, rows });
                    me.toast = None;
                    ctx.notify();
                }
            }
        });
    }

    fn touched(&mut self, selection: &LineSelection, ctx: &mut ViewContext<Self>) {
        let Some(review) = &self.review else {
            return;
        };
        let (dir, pr, auth) = (review.dir.clone(), review.pr.clone(), self.auth.clone());
        let (rev, path) = (selection.rev.clone(), selection.path.clone());
        let range = format!("-L{},{}:{}", selection.start, selection.end, path);
        let in_pr: Vec<String> = review.commits.iter().map(|c| c.sha.clone()).collect();
        let title = format!("{path}:{}-{}", selection.start, selection.end);
        let work = async move {
            let args = ["log", "-n", HISTORY_ROWS, &range, "-s", "--format=%H%x1f%an%x1f%as%x1f%s", &rev];
            let out = git::git(&dir, &args, &auth).await?;
            let mut touches = parse_touches(&out);
            let mut have_gh = true;
            for touch in touches.iter_mut().filter(|t| t.pr.is_none()) {
                if !have_gh {
                    break;
                }
                match git::pr_for_commit(&pr, &touch.sha, &auth).await {
                    Ok(number) => touch.pr = number,
                    Err(_) => have_gh = false,
                }
            }
            anyhow::Ok(touches)
        };
        ctx.spawn(work, move |me, result, ctx| match result {
            Ok(touches) if !touches.is_empty() => {
                let rows = touches
                    .into_iter()
                    .map(|touch| {
                        let tag = match touch.pr {
                            Some(number) => format!("#{number}"),
                            None => touch.sha.chars().take(7).collect(),
                        };
                        let here = if in_pr.contains(&touch.sha) { " · this PR" } else { "" };
                        CardRow {
                            label: touch.subject,
                            sub: format!("{} · {} · {tag}{here}", touch.author, touch.date),
                            target: None,
                            mouse: MouseStateHandle::default(),
                        }
                    })
                    .collect();
                me.card = Some(Card { title, rows });
                ctx.notify();
            }
            Ok(_) => me.show_toast("no history for these lines".into(), ctx),
            Err(err) => me.show_toast(format!("{err:#}"), ctx),
        });
    }

    pub(super) fn pick_card_row(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let target = self
            .card
            .as_ref()
            .and_then(|card| card.rows.get(index))
            .and_then(|row| row.target.clone());
        if let Some((path, line)) = target {
            self.open_at(path, line, ctx);
        }
    }

    /// Opens a path as `open_path` does and puts the cursor on `line`.
    pub(super) fn open_at(&mut self, path: String, line: usize, ctx: &mut ViewContext<Self>) {
        self.card = None;
        self.pending_line = Some(line);
        self.open_path(path, ctx);
    }

    pub(super) fn render_card(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let card = self.card.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(text(card.title.clone(), SMALL + 1., muted, appearance));
        for (index, row) in card.rows.iter().enumerate() {
            let mut line = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(text(row.label.clone(), FONT_SIZE, fg, appearance));
            if !row.sub.is_empty() {
                line.add_child(super::gap(10.));
                line.add_child(mono(row.sub.clone(), muted, appearance));
            }
            column.add_child(button(
                line.finish(),
                false,
                &row.mouse,
                ReviewAction::CardRow(index),
                appearance,
            ));
        }
        Some(
            warpui::elements::Container::new(column.finish())
                .with_horizontal_padding(12.)
                .with_vertical_padding(6.)
                .finish(),
        )
    }
}

fn line_text(dir: &Path, path: &str, line: usize) -> String {
    std::fs::read_to_string(dir.join(path))
        .ok()
        .and_then(|body| body.lines().nth(line - 1).map(|l| l.trim().to_string()))
        .unwrap_or_default()
}

pub(super) struct Touch {
    pub sha: String,
    pub subject: String,
    pub author: String,
    pub date: String,
    pub pr: Option<u64>,
}

pub(super) fn parse_touches(out: &str) -> Vec<Touch> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\u{1f}');
            let (sha, author, date, subject) =
                (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            let pr = subject.rsplit_once("(#").and_then(|(_, rest)| {
                rest.strip_suffix(')')?.parse().ok()
            });
            Some(Touch {
                sha: sha.to_string(),
                subject: subject.to_string(),
                author: author.to_string(),
                date: date.to_string(),
                pr,
            })
        })
        .collect()
}
