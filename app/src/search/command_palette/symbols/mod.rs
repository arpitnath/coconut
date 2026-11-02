//! "Go to symbol in project": workspace symbols from the project's language servers merged with
//! a tree-sitter outline of open, recently opened and indexed files, ranked by the fuzzy matcher.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use fuzzy_match::scored::{Candidate, match_candidates};
use ordered_float::OrderedFloat;
use warp_util::path::LineAndColumnArg;
use warpui::r#async::Timer;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Flex, Highlight, ParentElement, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::{AppContext, Element, Entity, SingletonEntity};

use crate::appearance::Appearance;
use crate::code::global_buffer_model::GlobalBufferModel;
use crate::code::opened_files::OpenedFilesModel;
use crate::code::symbols::{self, Symbol};
use crate::search::command_palette::mixer::CommandPaletteItemAction;
use crate::search::command_palette::styles;
use crate::search::data_source::{Query, QueryResult};
use crate::search::files::model::FileSearchModel;
use crate::search::item::SearchItem;
use crate::search::mixer::{AsyncDataSource, BoxFuture, DataSourceRunErrorWrapper};
use crate::search::result_renderer::ItemHighlightState;

const MAX_RESULTS: usize = 100;
const MAX_OUTLINE_FILES: usize = 300;
const MAX_INDEXED_SYMBOLS: usize = 200_000;
const LSP_TIMEOUT: Duration = Duration::from_millis(1500);

/// The outline symbols gathered once per palette session, prepared for matching.
struct OutlineIndex {
    symbols: Vec<Symbol>,
    candidates: Vec<Candidate>,
}

/// Inputs to the outline index, captured on the main thread and parsed in the background.
struct OutlineInputs {
    texts: Vec<(PathBuf, String)>,
    paths: Vec<PathBuf>,
    indexed: Vec<Symbol>,
}

pub struct SymbolDataSource {
    roots: Vec<PathBuf>,
    index: Arc<Mutex<Option<Arc<OutlineIndex>>>>,
}

impl SymbolDataSource {
    pub fn new(app: &AppContext) -> Self {
        let roots = FileSearchModel::as_ref(app)
            .search_roots(app)
            .into_iter()
            .filter_map(|root| root.to_local_path().map(Path::to_path_buf))
            .collect();
        Self {
            roots,
            index: Arc::default(),
        }
    }

    fn outline_inputs(&self, app: &AppContext) -> OutlineInputs {
        let texts = GlobalBufferModel::as_ref(app).loaded_local_texts(app);
        let open: HashSet<&PathBuf> = texts.iter().map(|(path, _)| path).collect();
        let opened = OpenedFilesModel::as_ref(app);
        let mut paths = Vec::new();
        for root in &self.roots {
            let location = warp_util::local_or_remote_path::LocalOrRemotePath::Local(root.clone());
            if let Some(files) = opened.opened_files_for_repo(&location) {
                let mut recent: Vec<_> = files.iter().collect();
                recent.sort_by_key(|(_, opened_at)| std::cmp::Reverse(**opened_at));
                paths.extend(
                    recent
                        .into_iter()
                        .map(|(relative, _)| root.join(relative))
                        .filter(|path| !open.contains(path)),
                );
            }
        }
        paths.truncate(MAX_OUTLINE_FILES.saturating_sub(texts.len()));
        OutlineInputs {
            texts,
            paths,
            indexed: indexed_symbols(&self.roots, app),
        }
    }
}

/// Symbols from the codebase outlines built for indexed repositories.
fn indexed_symbols(roots: &[PathBuf], app: &AppContext) -> Vec<Symbol> {
    use crate::ai::outline::{OutlineStatus, RepoOutlines};

    let mut out = Vec::new();
    for root in roots {
        let Some((OutlineStatus::Complete(outline), _)) =
            RepoOutlines::as_ref(app).get_outline(root)
        else {
            continue;
        };
        for (path, file) in outline.to_symbols_by_file(None) {
            for symbol in file.symbols().into_iter().flatten() {
                out.push(Symbol {
                    name: symbol.name.clone(),
                    kind: symbols::kind_for_outline(symbol.type_prefix.as_deref().unwrap_or("")),
                    container: None,
                    path: path.clone(),
                    line: symbol.line_number,
                    column: 0,
                    end_line: symbol.line_number,
                    depth: 0,
                });
                if out.len() >= MAX_INDEXED_SYMBOLS {
                    return out;
                }
            }
        }
    }
    out
}

fn build_index(inputs: OutlineInputs) -> OutlineIndex {
    let mut symbols: Vec<Symbol> = inputs
        .texts
        .iter()
        .flat_map(|(path, text)| symbols::outline_symbols(path, text))
        .collect();
    for path in &inputs.paths {
        if let Ok(text) = std::fs::read_to_string(path) {
            symbols.extend(symbols::outline_symbols(path, &text));
        }
    }
    let parsed: HashSet<&Path> = symbols.iter().map(|symbol| symbol.path.as_path()).collect();
    let indexed: Vec<Symbol> = inputs
        .indexed
        .into_iter()
        .filter(|symbol| !parsed.contains(symbol.path.as_path()))
        .collect();
    symbols.extend(indexed);
    let candidates = symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| Candidate::new(index, &symbol.name))
        .collect();
    OutlineIndex {
        symbols,
        candidates,
    }
}

impl AsyncDataSource for SymbolDataSource {
    type Action = CommandPaletteItemAction;

    fn run_query(
        &self,
        query: &Query,
        app: &AppContext,
    ) -> BoxFuture<'static, Result<Vec<QueryResult<Self::Action>>, DataSourceRunErrorWrapper>> {
        let started = instant::Instant::now();
        let text = query.text.trim().to_string();
        let lsp_requests: Vec<_> = self
            .roots
            .iter()
            .filter_map(|root| lsp::LspManagerModel::as_ref(app).servers_for_workspace(root))
            .flatten()
            .filter_map(|server| server.as_ref(app).workspace_symbols(text.clone()).ok())
            .collect();
        let index = self.index.clone();
        let inputs = index
            .lock()
            .map(|guard| guard.is_none())
            .unwrap_or(false)
            .then(|| self.outline_inputs(app));
        let roots = self.roots.clone();

        async move {
            let outline = match inputs {
                Some(inputs) => {
                    let built = Arc::new(build_index(inputs));
                    if let Ok(mut guard) = index.lock() {
                        *guard = Some(built.clone());
                    }
                    built
                }
                None => index
                    .lock()
                    .ok()
                    .and_then(|guard| guard.clone())
                    .unwrap_or_else(|| {
                        Arc::new(build_index(OutlineInputs {
                            texts: Vec::new(),
                            paths: Vec::new(),
                            indexed: Vec::new(),
                        }))
                    }),
            };

            let lsp_symbols: Vec<Symbol> = if lsp_requests.is_empty() {
                Vec::new()
            } else {
                let requests = futures::future::join_all(lsp_requests);
                futures::select! {
                    responses = requests.fuse() => responses
                        .into_iter()
                        .filter_map(|response| response.ok().flatten())
                        .flat_map(symbols::from_workspace_symbols)
                        .collect(),
                    _ = Timer::after(LSP_TIMEOUT).fuse() => Vec::new(),
                }
            };

            let cancel = AtomicBool::new(false);
            let lsp_candidates: Vec<Candidate> = lsp_symbols
                .iter()
                .enumerate()
                .map(|(index, symbol)| Candidate::new(index, &symbol.name))
                .collect();
            let mut seen = HashSet::new();
            let mut items: Vec<SymbolSearchItem> = Vec::new();
            let lsp_matches = match_candidates(&text, &lsp_candidates, &cancel);
            let outline_matches = match_candidates(&text, &outline.candidates, &cancel);
            for (found, symbol) in lsp_matches
                .into_iter()
                .map(|found| {
                    let symbol = lsp_symbols[found.id].clone();
                    (found, symbol)
                })
                .chain(outline_matches.into_iter().map(|found| {
                    let symbol = outline.symbols[found.id].clone();
                    (found, symbol)
                }))
            {
                if !seen.insert((symbol.path.clone(), symbol.line, symbol.name.clone())) {
                    continue;
                }
                items.push(SymbolSearchItem::new(
                    symbol,
                    found.score,
                    found.positions,
                    &roots,
                ));
            }
            items.sort_by(|a, b| b.score.cmp(&a.score));
            items.truncate(MAX_RESULTS);
            log::info!(
                "[Symbols] {} results for {text:?} in {:?}",
                items.len(),
                started.elapsed()
            );
            Ok(items.into_iter().map(QueryResult::from).collect())
        }
        .boxed()
    }
}

impl Entity for SymbolDataSource {
    type Event = ();
}

/// One symbol row: kind icon, name with matched chars bold, container and path.
#[derive(Debug)]
pub struct SymbolSearchItem {
    symbol: Symbol,
    score: i64,
    positions: Vec<usize>,
    project_directory: String,
    relative_path: String,
}

impl SymbolSearchItem {
    fn new(symbol: Symbol, score: i64, positions: Vec<usize>, roots: &[PathBuf]) -> Self {
        let root = roots.iter().find(|root| symbol.path.starts_with(root));
        let (project_directory, relative_path) = match root {
            Some(root) => (
                root.display().to_string(),
                symbol
                    .path
                    .strip_prefix(root)
                    .unwrap_or(&symbol.path)
                    .display()
                    .to_string(),
            ),
            None => (String::new(), symbol.path.display().to_string()),
        };
        Self {
            symbol,
            score,
            positions,
            project_directory,
            relative_path,
        }
    }
}

impl SearchItem for SymbolSearchItem {
    type Action = CommandPaletteItemAction;

    fn render_icon(
        &self,
        highlight_state: ItemHighlightState,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let (icon, _) = symbols::icon_for_kind(self.symbol.kind);
        let color = highlight_state.icon_fill(appearance).into_solid();
        Container::new(
            ConstrainedBox::new(
                icon.to_warpui_icon(warp_core::ui::theme::Fill::Solid(color))
                    .finish(),
            )
            .with_width(styles::SEARCH_ITEM_TEXT_PADDING * 4.0)
            .with_height(styles::SEARCH_ITEM_TEXT_PADDING * 4.0)
            .finish(),
        )
        .with_margin_right(styles::SEARCH_ITEM_TEXT_PADDING)
        .finish()
    }

    fn render_item(
        &self,
        highlight_state: ItemHighlightState,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let main = highlight_state.main_text_fill(appearance).into_solid();
        let sub = highlight_state.sub_text_fill(appearance).into_solid();
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Text::new_inline(
                    self.symbol.name.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(main)
                .with_single_highlight(
                    Highlight::new().with_properties(Properties::default().weight(Weight::Bold)),
                    self.positions.clone(),
                )
                .finish(),
            );
        let mut detail = String::new();
        if let Some(container) = &self.symbol.container {
            detail.push_str(container);
            detail.push_str("  ");
        }
        detail.push_str(&format!("{}:{}", self.relative_path, self.symbol.line + 1));
        row.add_child(
            Shrinkable::new(
                1.,
                Container::new(
                    Text::new_inline(
                        detail,
                        appearance.ui_font_family(),
                        appearance.ui_font_size() - 1.,
                    )
                    .with_color(sub)
                    .with_clip(warpui::text_layout::ClipConfig::start())
                    .finish(),
                )
                .with_margin_left(10.)
                .finish(),
            )
            .finish(),
        );
        row.finish()
    }

    fn score(&self) -> OrderedFloat<f64> {
        OrderedFloat(self.score as f64)
    }

    fn accept_result(&self) -> Self::Action {
        CommandPaletteItemAction::OpenFile {
            path: self.relative_path.clone(),
            project_directory: self.project_directory.clone(),
            line_and_column_arg: Some(LineAndColumnArg {
                line_num: self.symbol.line + 1,
                column_num: Some(self.symbol.column + 1),
            }),
        }
    }

    fn execute_result(&self) -> Self::Action {
        self.accept_result()
    }

    fn accessibility_label(&self) -> String {
        format!("Symbol: {} in {}", self.symbol.name, self.relative_path)
    }

    fn accessibility_help_message(&self) -> Option<String> {
        Some("Press Enter to go to this symbol".to_string())
    }
}
