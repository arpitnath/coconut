use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use string_offset::CharOffset;
use warp_editor::render::model::LineCount;
use warpui::elements::{
    Border, ChildView, Clipped, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment,
    Expanded, Flex, Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement,
    Radius, Rect, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::{EditableBinding, FixedBinding};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{
    AppContext, Element, EntityId, SingletonEntity, TypedActionView as _, ViewContext, ViewHandle,
    WindowId,
};

use super::{CodeReviewAction, CodeReviewView, CodeReviewViewState, FileState};
use crate::appearance::Appearance;
use crate::code::editor::comment_editor::create_readonly_comment_markdown_editor;
use crate::code::editor::line::EditorLineLocation;
use crate::code::local_code_editor::LocalCodeEditorView;
use crate::code_review::comment_rendering::{HeaderClickHandler, render_note_card};
use crate::code_review::diff_state::DiffMode;
use crate::editor::{
    EditorOptions, EditorView, Event as EditorEvent, InteractionState, TextOptions,
};
use crate::notebooks::editor::view::RichTextEditorView;
use crate::projects::ProjectsModel;
use crate::reviews::doubts::{self, Doubt, Live, Relation, Session};
use crate::reviews::store::ReviewStore;
use crate::reviews::{
    Chunk, Opened, PrRef, Review, Verdict, git, is_noise, log_event, reading_order, signals,
};
use crate::terminal::cli_agent_sessions::{
    CLIAgentSessionContext, CLIAgentSessionStatus, CLIAgentSessionsModel,
    CLIAgentSessionsModelEvent,
};
use crate::terminal::{CLIAgent, TerminalView};
use crate::view_components::DismissibleToast;
use crate::workspace::{ToastStack, WorkspaceAction};

const SMALL: f32 = 11.;
const METER_WIDTH: f32 = 96.;
const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";
const BIG_HISTORY: u64 = 5_000_000;

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    let keys = id!("PrReviewKeys");
    let pr = CodeReviewAction::Pr;
    app.register_fixed_bindings([
        FixedBinding::new("j", pr(PrAction::Move(true)), keys.clone()),
        FixedBinding::new("k", pr(PrAction::Move(false)), keys.clone()),
        FixedBinding::new("space", pr(PrAction::NextHunk), keys.clone()),
        FixedBinding::new("u", pr(PrAction::MarkRead), keys),
        FixedBinding::new("escape", pr(PrAction::Escape), id!("PrReview")),
    ]);
    let commands = [
        (
            "review:mark_read",
            "Review: Mark read, go to the next unread",
            PrAction::MarkRead,
        ),
        (
            "review:next_file",
            "Review: Next file",
            PrAction::Move(true),
        ),
        (
            "review:previous_file",
            "Review: Previous file",
            PrAction::Move(false),
        ),
        (
            "review:next_change",
            "Review: Next change",
            PrAction::NextHunk,
        ),
        (
            "review:skip_noise",
            "Review: Skip noise files",
            PrAction::SkipNoise,
        ),
        ("review:sync", "Review: Sync with GitHub", PrAction::Sync),
        (
            "review:since_read",
            "Review: Show changes since your read",
            PrAction::ShowSince,
        ),
        (
            "review:back_to_pr",
            "Review: Back to the pull request",
            PrAction::BackToPr,
        ),
        (
            "review:description",
            "Review: Toggle the PR description",
            PrAction::ToggleDescription,
        ),
        (
            "review:commits",
            "Review: Go to Commits",
            PrAction::Tab(PrTab::Commits),
        ),
        (
            "review:doubts",
            "Review: Go to Doubts",
            PrAction::Tab(PrTab::Doubts),
        ),
    ];
    app.register_editable_bindings(commands.map(|(name, description, action)| {
        EditableBinding::new(name, description, CodeReviewAction::Pr(action))
            .with_context_predicate(id!("PrReview"))
    }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrTab {
    Files,
    Commits,
    Doubts,
}

/// What the panel diffs: the PR against its merge-base, the head against the head read last, or
/// one commit against its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Base {
    Pr,
    Since,
    Commit { sha: String, path: String },
}

/// Where a doubt goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A session already running in a terminal here.
    Terminal { id: EntityId, title: String },
    /// A session on disk, resumed in a new terminal.
    Resume {
        session_id: String,
        cwd: PathBuf,
        title: String,
    },
    /// A new session in the PR checkout.
    New,
}

impl Target {
    fn title(&self, pr: &PrRef) -> String {
        match self {
            Target::Terminal { title, .. } | Target::Resume { title, .. } => title.clone(),
            Target::New => format!("new · {}#{}", pr.repo, pr.number),
        }
    }

    fn of(session: &Session) -> Self {
        let title = session.title.clone();
        match session.terminal {
            Some(id) => Target::Terminal { id, title },
            None => Target::Resume {
                session_id: session.id.clone(),
                cwd: session.cwd.clone(),
                title,
            },
        }
    }

    fn key(&self) -> String {
        match self {
            Target::Terminal { id, .. } => format!("t{id:?}"),
            Target::Resume { session_id, .. } => format!("r{session_id}"),
            Target::New => "new".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PrAction {
    Tab(PrTab),
    Move(bool),
    NextHunk,
    MarkRead,
    MarkFile(String),
    SkipNoise,
    ToggleDescription,
    Sync,
    ShowSince,
    BackToPr,
    ToggleCommit(String),
    OpenCommitFile { sha: String, path: String },
    MarkCommit(String),
    Pick,
    Target(Target),
    Send,
    Cancel,
    ToggleDoubt(String),
    Resolve(String),
    Jump(String),
    Escape,
}

struct Composer {
    path: String,
    start: u32,
    end: u32,
    snippet: String,
    question: ViewHandle<EditorView>,
    target: Target,
    /// The user picked the target, so loading sessions must not replace it.
    chosen: bool,
    picking: bool,
}

/// A doubt waiting for its session to be free.
struct Outgoing {
    doubt: String,
    /// Unknown until a session started for it shows up in `cwd`.
    terminal: Option<EntityId>,
    cwd: PathBuf,
    /// Terminals that already ran a session when it was sent.
    known: HashSet<EntityId>,
    text: String,
}

pub(super) struct PrReview {
    pr: PrRef,
    store: Option<ReviewStore>,
    review: Option<Review>,
    error: Option<String>,
    auth: git::Auth,
    tab: PrTab,
    base: Base,
    description: Option<ViewHandle<RichTextEditorView>>,
    description_open: bool,
    syncing: bool,
    open_commits: HashSet<String>,
    /// File index and hunk index of the last change `space` went to.
    hunk: Option<(usize, usize)>,
    /// A file, and a line in it, to show once the diffs load.
    pending: Option<(String, Option<u32>)>,
    doubts: Vec<Doubt>,
    answers: HashMap<String, ViewHandle<RichTextEditorView>>,
    open_doubts: HashSet<String>,
    composer: Option<Composer>,
    sessions: Vec<Session>,
    loading_sessions: bool,
    outbox: Vec<Outgoing>,
    /// Terminals handed a doubt that the user has not submitted yet.
    pasted: HashSet<EntityId>,
    last: Option<Target>,
    mice: RefCell<HashMap<String, MouseStateHandle>>,
}

impl PrReview {
    fn mouse(&self, key: &str) -> MouseStateHandle {
        self.mice
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    fn queued(&self, id: &str) -> bool {
        self.outbox.iter().any(|out| out.doubt == id)
    }

    fn unseen(&self) -> usize {
        self.doubts
            .iter()
            .filter(|d| !d.answer.is_empty() && !d.seen)
            .count()
    }

    fn state(&self, doubt: &Doubt) -> &'static str {
        if doubt.resolved {
            "resolved"
        } else if !doubt.answer.is_empty() {
            if doubt.done {
                "answered"
            } else {
                "answering…"
            }
        } else if self.queued(&doubt.id) {
            "waiting on you"
        } else if doubt.done {
            "no answer recorded"
        } else {
            "waiting…"
        }
    }

    fn save_doubt(&self, doubt: &Doubt) {
        if let Some(store) = &self.store
            && let Err(err) = store.save_doubt(&self.pr, doubt)
        {
            log::warn!("Failed to save doubt {}: {err:#}", doubt.id);
        }
    }

    /// Whether `path` reads as done in what the panel shows.
    fn is_read(&self, path: &str) -> bool {
        let Some(review) = &self.review else {
            return false;
        };
        match &self.base {
            Base::Commit { sha, .. } => review
                .chunks
                .iter()
                .any(|c| &c.sha == sha && c.path == path && c.verdict != Verdict::None),
            Base::Pr | Base::Since => review.is_read(path),
        }
    }

    /// The sidebar's tags for a file: kind badge, `ws`, and signal glyphs.
    fn tags(&self, path: &str) -> Vec<&'static str> {
        let Some(review) = &self.review else {
            return Vec::new();
        };
        let mut tags = Vec::new();
        if let Some(file) = review.file(path) {
            tags.extend(file.kind.badge());
            if file.ws_only {
                tags.push("ws");
            }
        }
        if let Some(found) = review.signals.get(path) {
            tags.extend(
                found
                    .iter()
                    .filter_map(|signal| signals::glyph(&signal.kind)),
            );
        }
        tags
    }

    fn noise_left(&self) -> usize {
        self.review.as_ref().map_or(0, |review| {
            review
                .files
                .iter()
                .filter(|file| is_noise(file) && !review.is_read(&file.path))
                .count()
        })
    }

    fn pill(
        &self,
        key: &str,
        label: Box<dyn Element>,
        action: PrAction,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let (outline, hover) = (theme.outline(), theme.surface_2());
        let action = CodeReviewAction::Pr(action);
        Hoverable::new(self.mouse(key), move |state| {
            let mut container = Container::new(label)
                .with_horizontal_padding(8.)
                .with_vertical_padding(3.)
                .with_border(Border::all(1.).with_border_fill(outline))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if state.is_hovered() {
                container = container.with_background(hover);
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
    }

    fn row(
        &self,
        key: &str,
        child: Box<dyn Element>,
        action: PrAction,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let hover = appearance.theme().surface_2();
        let action = CodeReviewAction::Pr(action);
        Hoverable::new(self.mouse(key), move |state| {
            let mut container = Container::new(child)
                .with_vertical_padding(4.)
                .with_horizontal_padding(8.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if state.is_hovered() {
                container = container.with_background(hover);
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
    }
}

fn text(
    content: impl Into<std::borrow::Cow<'static, str>>,
    size: f32,
    color: pathfinder_color::ColorU,
    appearance: &Appearance,
) -> Box<dyn Element> {
    Text::new(content, appearance.ui_font_family(), size)
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::end())
        .finish()
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

fn lines_of(text: &str, start: u32, end: u32) -> String {
    text.lines()
        .skip(start.saturating_sub(1) as usize)
        .take(end.saturating_sub(start) as usize + 1)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Claude Code sessions in this window's terminals.
fn live_sessions(window: WindowId, app: &AppContext) -> Vec<Live> {
    let model = CLIAgentSessionsModel::as_ref(app);
    app.views_of_type::<TerminalView>(window)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|view| {
            let session = model.session(view.id())?;
            if session.agent != CLIAgent::Claude {
                return None;
            }
            let context = &session.session_context;
            // ponytail: a session reports InProgress from its start until its first turn; with no
            // query yet and its plugin connected, it is at its prompt.
            let idle = match &session.status {
                CLIAgentSessionStatus::InProgress => {
                    context.query.is_none() && session.listener.is_some()
                }
                CLIAgentSessionStatus::Blocked { .. } => false,
                CLIAgentSessionStatus::Success
                | CLIAgentSessionStatus::Failed { .. }
                | CLIAgentSessionStatus::Cancelled => true,
            };
            Some(Live {
                terminal: view.id(),
                session_id: context.session_id.clone(),
                cwd: context
                    .cwd
                    .clone()
                    .or_else(|| view.as_ref(app).pwd_if_local(app))
                    .map(PathBuf::from),
                idle,
            })
        })
        .collect()
}

/// What a session will see when it reads files, said before the doubt is sent.
fn note(target: &Target, sessions: &[Session]) -> Option<(String, bool)> {
    let chosen = match target {
        Target::New => {
            return Some((
                "A fresh session in this PR's checkout. It knows nothing yet and reads what it needs."
                    .to_string(),
                false,
            ));
        }
        Target::Terminal { .. } => return Some(("Open in coconut now.".to_string(), false)),
        Target::Resume { session_id, .. } => sessions.iter().find(|s| &s.id == session_id)?,
    };
    let big = (chosen.size > BIG_HISTORY).then(|| {
        format!(
            " {} MB of history makes every answer slower and costlier.",
            chosen.size / 1_000_000
        )
    });
    let base = match chosen.relation {
        Relation::ThisPr => {
            "Runs in this PR's checkout, and keeps what it learned from earlier questions."
                .to_string()
        }
        Relation::OtherPr => {
            "Runs in another PR's checkout: the files it reads will not match this diff."
                .to_string()
        }
        Relation::Clone => format!(
            "Runs in your own clone: it reads that branch, not this PR, unless told to.{}",
            chosen
                .branch
                .as_ref()
                .map_or(String::new(), |b| format!(" (branch {b})"))
        ),
        Relation::Other => String::new(),
    };
    let warn = matches!(chosen.relation, Relation::OtherPr | Relation::Clone) || big.is_some();
    Some((format!("{base}{}", big.unwrap_or_default()), warn))
}

impl CodeReviewView {
    /// Turns this panel into the review of the pull request whose checkout it shows.
    pub(super) fn attach_pr_review(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(dir) = self
            .repo_path()
            .and_then(|path| path.to_local_path())
            .map(|path| path.to_path_buf())
        else {
            return;
        };
        let Some(pr) = crate::reviews::pr_for_checkout(&dir, ctx) else {
            return;
        };
        let store = crate::reviews::store_for(&pr, ctx);
        let doubts = store
            .as_ref()
            .map(|store| store.doubts(&pr))
            .unwrap_or_default();
        self.pr = Some(Box::new(PrReview {
            pr,
            store,
            review: None,
            error: None,
            auth: git::Auth::default(),
            tab: PrTab::Files,
            base: Base::Pr,
            description: None,
            description_open: false,
            syncing: false,
            open_commits: HashSet::new(),
            hunk: None,
            pending: None,
            doubts,
            answers: HashMap::new(),
            open_doubts: HashSet::new(),
            composer: None,
            sessions: Vec::new(),
            loading_sessions: false,
            outbox: Vec::new(),
            pasted: HashSet::new(),
            last: None,
            mice: Default::default(),
        }));
        self.file_sidebar_expanded = true;
        self.pr_answer_editors(ctx);
        ctx.subscribe_to_model(&CLIAgentSessionsModel::handle(ctx), |me, _, event, ctx| {
            me.on_agent_event(event, ctx);
        });
        self.pr_open(false, ctx);
    }

    pub(super) fn is_pr_review(&self) -> bool {
        self.pr.is_some()
    }

    /// A review reads the checkout: no edits, no reverts, and Ask on a selection.
    pub(super) fn pr_prepare_editor(
        &self,
        local: &ViewHandle<LocalCodeEditorView>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(pr) = &self.pr else {
            return;
        };
        let changed: Arc<HashSet<String>> = Arc::new(
            pr.review
                .iter()
                .flat_map(|review| review.files.iter().map(|file| file.path.clone()))
                .collect(),
        );
        let root = pr.pr.checkout_dir();
        local.update(ctx, |local, ctx| {
            local.enable_ask_doubt();
            if let Some(root) = root {
                local.enable_hover_intel(root, changed);
            }
            local.editor().update(ctx, |editor, ctx| {
                editor.hide_revert_diff_hunk_button();
                editor.set_interaction_state(InteractionState::Selectable, ctx);
            });
        });
    }

    fn pr_toast(&self, text: String, ctx: &mut ViewContext<Self>) {
        let window_id = self.window_id;
        ToastStack::handle(ctx).update(ctx, |stack, ctx| {
            stack.add_ephemeral_toast(DismissibleToast::default(text), window_id, ctx);
        });
    }

    fn pr_open(&mut self, sync: bool, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        if pr.syncing {
            return;
        }
        pr.syncing = true;
        let open = crate::reviews::open_for(pr.pr.clone(), ctx);
        ctx.spawn(open, move |me, result, ctx| {
            if let Some(pr) = me.pr.as_mut() {
                pr.syncing = false;
            }
            match result {
                Ok(opened) => me.pr_opened(opened, sync, ctx),
                Err(err) if sync => me.pr_toast(format!("{err:#}"), ctx),
                Err(err) => {
                    if let Some(pr) = me.pr.as_mut() {
                        pr.error = Some(format!("{err:#}"));
                    }
                }
            }
            ctx.notify();
        });
        ctx.notify();
    }

    fn pr_opened(&mut self, opened: Opened, sync: bool, ctx: &mut ViewContext<Self>) {
        let Opened {
            review,
            auth,
            head_changed,
            ..
        } = opened;
        let (id, title) = (review.pr.project_id(), review.title.clone());
        let saved = ProjectsModel::handle(ctx).update(ctx, |model, ctx| {
            model.update_config(
                &id,
                |config| match &mut config.review {
                    Some(section) if section.title.as_ref() != Some(&title) => {
                        section.title = Some(title);
                        true
                    }
                    Some(_) | None => false,
                },
                ctx,
            )
        });
        if let Err(err) = saved {
            log::warn!("Failed to save the review title: {err:#}");
        }
        if !sync {
            log_event(
                "open",
                &review.pr,
                serde_json::json!({ "head": review.head_sha }),
            );
        }
        let toast = sync.then(|| {
            if head_changed {
                let changed = review.changed_since.len();
                format!(
                    "new head {}: {changed} file{} changed, {} still read",
                    short(&review.head_sha),
                    if changed == 1 { "" } else { "s" },
                    review.read_files.len()
                )
            } else {
                "head unchanged".to_string()
            }
        });
        let description = (!review.body.trim().is_empty())
            .then(|| create_readonly_comment_markdown_editor(&review.body, false, None, ctx));
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        if let Some(store) = &pr.store {
            store.touch(&pr.pr);
        }
        pr.error = None;
        pr.auth = auth;
        pr.description = description;
        let since = sync && head_changed && !review.changed_since.is_empty();
        if !sync {
            let order = reading_order(&review.files);
            pr.pending = order
                .iter()
                .find(|file| !review.is_read(&file.path) && !is_noise(file))
                .map(|file| (file.path.clone(), None));
        }
        pr.review = Some(review);
        if let Some(toast) = toast {
            self.pr_toast(toast, ctx);
        }
        let base = if since { Base::Since } else { Base::Pr };
        self.pr_set_base(base, ctx);
    }

    /// Checks out what `base` reads and points the diff at it.
    fn pr_set_base(&mut self, base: Base, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let Some(review) = &pr.review else {
            return;
        };
        let (rev, from) = match &base {
            Base::Pr => (review.head_sha.clone(), review.base_sha.clone()),
            Base::Since => (review.head_sha.clone(), git::prev_head_ref(&pr.pr)),
            Base::Commit { sha, path } => {
                let parent = review
                    .commits
                    .iter()
                    .find(|commit| &commit.sha == sha)
                    .and_then(|commit| commit.parents.first().cloned())
                    .unwrap_or_else(|| format!("{sha}^"));
                pr.pending = Some((path.clone(), None));
                (sha.clone(), parent)
            }
        };
        pr.base = base;
        pr.hunk = None;
        let (dir, auth) = (review.dir.clone(), pr.auth.clone());
        ctx.spawn(
            async move { git::git(&dir, &["checkout", "--quiet", "--detach", &rev], &auth).await },
            move |me, result, ctx| {
                if let Err(err) = result {
                    me.pr_toast(format!("{err:#}"), ctx);
                }
                let mode = DiffMode::OtherBranch(from);
                let preferred_session = me.preferred_review_session(ctx);
                let same = me
                    .diff_state_model
                    .read(ctx, |model, ctx| model.diff_mode(ctx))
                    == mode;
                me.diff_state_model.update(ctx, |model, ctx| {
                    if same {
                        model.load_diffs_for_current_repo(false, true, preferred_session, ctx);
                    } else {
                        model.set_diff_mode(mode, false, true, preferred_session, ctx);
                    }
                });
            },
        );
        ctx.notify();
    }

    /// Reading order for the loaded files in a PR review.
    pub(super) fn pr_sort(&self, files: &mut [FileState]) {
        let Some(review) = self.pr.as_ref().and_then(|pr| pr.review.as_ref()) else {
            return;
        };
        let rank: HashMap<&str, usize> = reading_order(&review.files)
            .into_iter()
            .enumerate()
            .map(|(index, file)| (file.path.as_str(), index))
            .collect();
        files.sort_by_key(|file| {
            rank.get(file.file_diff.file_path.as_str())
                .copied()
                .unwrap_or(usize::MAX)
        });
    }

    /// Lands a pending jump once the diffs are in.
    pub(super) fn pr_after_load(&mut self, ctx: &mut ViewContext<Self>) {
        let Some((path, line)) = self.pr.as_mut().and_then(|pr| pr.pending.take()) else {
            return;
        };
        let Some(index) = self.pr_index_of(&path) else {
            return;
        };
        self.handle_action(&CodeReviewAction::FileSelected(index), ctx);
        if let Some(line) = line {
            let line = line.saturating_sub(1) as usize;
            let location = EditorLineLocation::Current {
                line_number: LineCount::from(line),
                line_range: LineCount::from(line)..LineCount::from(line + 1),
            };
            self.scroll_to_line(index, &location, 0., ctx);
        }
    }

    fn pr_index_of(&self, path: &str) -> Option<usize> {
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return None;
        };
        state.file_states.get_index_of(path)
    }

    /// The file at the top of the diff list.
    fn pr_current(&self) -> Option<(usize, String)> {
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return None;
        };
        let index = self.viewported_list_state.get_scroll_index();
        state
            .file_states
            .get_index(index)
            .map(|(path, _)| (index, path.clone()))
    }

    pub(super) fn pr_keymap_context(&self, context: &mut warpui::keymap::Context, typing: bool) {
        let Some(pr) = &self.pr else {
            return;
        };
        context.set.insert("PrReview");
        if !typing && pr.composer.is_none() {
            context.set.insert("PrReviewKeys");
        }
    }

    pub(super) fn handle_pr_action(&mut self, action: &PrAction, ctx: &mut ViewContext<Self>) {
        match action {
            PrAction::Tab(tab) => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.tab = *tab;
                }
                self.file_sidebar_expanded = true;
            }
            PrAction::Move(forward) => {
                let index = self.pr_current().map_or(0, |(index, _)| index);
                let len = match self.state() {
                    CodeReviewViewState::Loaded(state) => state.file_states.len(),
                    _ => 0,
                };
                let next = if *forward {
                    (index + 1 < len).then_some(index + 1)
                } else {
                    index.checked_sub(1)
                };
                if let Some(next) = next {
                    self.handle_action(&CodeReviewAction::FileSelected(next), ctx);
                }
            }
            PrAction::NextHunk => self.pr_next_hunk(ctx),
            PrAction::MarkRead => {
                if let Some((_, path)) = self.pr_current() {
                    self.pr_mark(&path, true, ctx);
                }
            }
            PrAction::MarkFile(path) => self.pr_mark(path, false, ctx),
            PrAction::SkipNoise => self.pr_skip_noise(ctx),
            PrAction::ToggleDescription => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.description_open = !pr.description_open;
                }
            }
            PrAction::Sync => {
                self.pr_toast("syncing…".to_string(), ctx);
                self.pr_open(true, ctx);
            }
            PrAction::ShowSince => self.pr_set_base(Base::Since, ctx),
            PrAction::BackToPr => self.pr_set_base(Base::Pr, ctx),
            PrAction::ToggleCommit(sha) => {
                if let Some(pr) = self.pr.as_mut()
                    && !pr.open_commits.remove(sha)
                {
                    pr.open_commits.insert(sha.clone());
                }
            }
            PrAction::OpenCommitFile { sha, path } => {
                let base = Base::Commit {
                    sha: sha.clone(),
                    path: path.clone(),
                };
                if self.pr.as_ref().is_some_and(|pr| pr.base == base) {
                    if let Some(index) = self.pr_index_of(path) {
                        self.handle_action(&CodeReviewAction::FileSelected(index), ctx);
                    }
                } else {
                    self.pr_set_base(base, ctx);
                }
            }
            PrAction::MarkCommit(sha) => self.pr_mark_commit(sha, ctx),
            PrAction::Pick => {
                if let Some(composer) = self.pr.as_mut().and_then(|pr| pr.composer.as_mut()) {
                    composer.picking = !composer.picking;
                }
            }
            PrAction::Target(target) => {
                if let Some(composer) = self.pr.as_mut().and_then(|pr| pr.composer.as_mut()) {
                    composer.target = target.clone();
                    composer.chosen = true;
                    composer.picking = false;
                    ctx.focus(&composer.question);
                }
            }
            PrAction::Send => self.pr_send_doubt(ctx),
            PrAction::Cancel => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.composer = None;
                }
                ctx.focus_self();
            }
            PrAction::ToggleDoubt(id) => {
                if let Some(pr) = self.pr.as_mut() {
                    if !pr.open_doubts.remove(id) {
                        pr.open_doubts.insert(id.clone());
                    }
                    if let Some(doubt) = pr.doubts.iter_mut().find(|d| &d.id == id)
                        && !doubt.answer.is_empty()
                        && !doubt.seen
                    {
                        doubt.seen = true;
                        let doubt = doubt.clone();
                        pr.save_doubt(&doubt);
                    }
                }
            }
            PrAction::Resolve(id) => {
                if let Some(pr) = self.pr.as_mut()
                    && let Some(doubt) = pr.doubts.iter_mut().find(|d| &d.id == id)
                {
                    doubt.resolved = !doubt.resolved;
                    let doubt = doubt.clone();
                    pr.save_doubt(&doubt);
                }
            }
            PrAction::Jump(id) => self.pr_jump_to_doubt(id, ctx),
            PrAction::Escape => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.composer = None;
                }
                if let CodeReviewViewState::Loaded(state) = self.state() {
                    for file in state.file_states.values() {
                        if let Some(editor) = &file.editor_state {
                            editor.editor().update(ctx, |local, ctx| {
                                local
                                    .editor()
                                    .update(ctx, |editor, ctx| editor.clear_selection(ctx))
                            });
                        }
                    }
                }
            }
        }
        if matches!(
            action,
            PrAction::ToggleDoubt(_) | PrAction::Resolve(_) | PrAction::Jump(_) | PrAction::Send
        ) {
            self.pr_relayout();
        }
        ctx.notify();
    }

    /// Doubt cards live inside the diff list, whose rows cache their heights.
    fn pr_relayout(&self) {
        if let CodeReviewViewState::Loaded(state) = self.state() {
            for index in 0..state.file_states.len() {
                self.viewported_list_state
                    .invalidate_height_for_index(index);
            }
        }
    }

    /// Scrolls to the next change: the next hunk in the file on top, or the first of the next file.
    fn pr_next_hunk(&mut self, ctx: &mut ViewContext<Self>) {
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return;
        };
        let top = self.viewported_list_state.get_scroll_index();
        let last = self.pr.as_ref().and_then(|pr| pr.hunk);
        let (mut file, mut hunk) = match last {
            Some((file, hunk)) if file == top => (file, hunk + 1),
            _ => (top, 0),
        };
        let found = loop {
            let Some((_, state)) = state.file_states.get_index(file) else {
                break None;
            };
            if let Some(found) = state.file_diff.hunks.get(hunk) {
                break Some((file, hunk, found.new_start_line.max(1)));
            }
            file += 1;
            hunk = 0;
        };
        let Some((file, hunk, line)) = found else {
            return;
        };
        if let Some(pr) = self.pr.as_mut() {
            pr.hunk = Some((file, hunk));
        }
        let location = EditorLineLocation::Current {
            line_number: LineCount::from(line - 1),
            line_range: LineCount::from(line - 1)..LineCount::from(line),
        };
        self.scroll_to_line(file, &location, 0., ctx);
    }

    fn pr_save_verdicts(&mut self, target: impl Fn(&Chunk) -> bool, verdict: Verdict) -> usize {
        let Some(pr) = self.pr.as_mut() else {
            return 0;
        };
        let Some(review) = pr.review.as_mut() else {
            return 0;
        };
        let count = review.set_verdict(&target, verdict);
        if let Some(store) = &pr.store
            && let Err(err) = store.save_verdicts(review, &target)
        {
            log::warn!("Failed to save a review verdict: {err:#}");
        }
        count
    }

    /// Marks `path` read, or unread when it already is; `advance` then goes to the next unread.
    fn pr_mark(&mut self, path: &str, advance: bool, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let verdict = if pr.is_read(path) {
            Verdict::None
        } else {
            Verdict::Understood
        };
        let commit = match &pr.base {
            Base::Commit { sha, .. } => Some(sha.clone()),
            Base::Pr | Base::Since => None,
        };
        let count = self.pr_save_verdicts(
            |chunk| chunk.path == path && commit.as_ref().is_none_or(|sha| &chunk.sha == sha),
            verdict,
        );
        if let Some(pr) = &self.pr {
            log_event(
                "verdict",
                &pr.pr,
                serde_json::json!({
                    "verdict": verdict.as_str(),
                    "target": if commit.is_some() { "chunk" } else { "file" },
                    "count": count,
                    "path": path,
                }),
            );
        }
        if !advance || verdict == Verdict::None {
            return;
        }
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return;
        };
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let paths: Vec<&String> = state.file_states.keys().collect();
        let from = paths.iter().position(|p| *p == path).unwrap_or(0);
        let next = paths[from + 1..]
            .iter()
            .chain(&paths[..from])
            .position(|p| !pr.is_read(p))
            .map(|offset| (from + 1 + offset) % paths.len());
        if let Some(next) = next {
            self.handle_action(&CodeReviewAction::FileSelected(next), ctx);
        }
    }

    fn pr_skip_noise(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(review) = self.pr.as_ref().and_then(|pr| pr.review.as_ref()) else {
            return;
        };
        let paths: HashSet<String> = review
            .files
            .iter()
            .filter(|file| is_noise(file) && !review.is_read(&file.path))
            .map(|file| file.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        let count = self.pr_save_verdicts(|chunk| paths.contains(&chunk.path), Verdict::Understood);
        if let Some(pr) = &self.pr {
            log_event(
                "verdict",
                &pr.pr,
                serde_json::json!({ "verdict": "understood", "target": "files", "count": count }),
            );
        }
        ctx.notify();
    }

    fn pr_mark_commit(&mut self, sha: &str, ctx: &mut ViewContext<Self>) {
        let Some(review) = self.pr.as_ref().and_then(|pr| pr.review.as_ref()) else {
            return;
        };
        let all_read = review
            .chunks
            .iter()
            .filter(|chunk| chunk.sha == sha)
            .all(|chunk| chunk.verdict != Verdict::None);
        let verdict = if all_read {
            Verdict::None
        } else {
            Verdict::Understood
        };
        let count = self.pr_save_verdicts(|chunk| chunk.sha == sha, verdict);
        if let Some(pr) = &self.pr {
            log_event(
                "verdict",
                &pr.pr,
                serde_json::json!({ "verdict": verdict.as_str(), "target": "commit", "count": count }),
            );
        }
        ctx.notify();
    }

    pub(super) fn pr_start_doubt(
        &mut self,
        path: String,
        (start, end): (u32, u32),
        selected: String,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.pr.is_none() {
            return;
        }
        let snippet = self
            .repo_path()
            .and_then(|repo| repo.to_local_path())
            .and_then(|repo| std::fs::read_to_string(repo.join(&path)).ok())
            .map(|text| lines_of(&text, start, end))
            .unwrap_or(selected);
        let question = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let mut editor = EditorView::new(
                EditorOptions {
                    text: TextOptions::ui_text(Some(appearance.ui_font_size()), appearance),
                    autogrow: true,
                    soft_wrap: true,
                    ..Default::default()
                },
                ctx,
            );
            editor.set_placeholder_text("What don't you get about these lines?", ctx);
            editor
        });
        ctx.subscribe_to_view(&question, |me, _, event, ctx| match event {
            EditorEvent::Enter => me.handle_pr_action(&PrAction::Send, ctx),
            EditorEvent::Escape => me.handle_pr_action(&PrAction::Cancel, ctx),
            _ => {}
        });
        ctx.focus(&question);
        let live: HashSet<EntityId> = live_sessions(ctx.window_id(), ctx)
            .into_iter()
            .map(|live| live.terminal)
            .collect();
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let remembered = pr.last.clone().filter(|target| match target {
            Target::Terminal { id, .. } => live.contains(id),
            Target::Resume { .. } | Target::New => true,
        });
        pr.composer = Some(Composer {
            path,
            start,
            end,
            snippet,
            question,
            chosen: remembered.is_some(),
            target: remembered.unwrap_or(Target::New),
            picking: false,
        });
        self.pr_refresh_sessions(ctx);
        ctx.notify();
    }

    fn pr_refresh_sessions(&mut self, ctx: &mut ViewContext<Self>) {
        let live = live_sessions(ctx.window_id(), ctx);
        let dir = ProjectsModel::config_dir(ctx);
        let trails: Vec<(PathBuf, Vec<PathBuf>)> = ProjectsModel::as_ref(ctx)
            .projects_by_last_opened()
            .into_iter()
            .map(|(id, config)| {
                (
                    dir.join(id.as_str()).join("trail.sqlite"),
                    config.canonical_roots().to_vec(),
                )
            })
            .collect();
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let Some(checkout) = pr.pr.checkout_dir() else {
            return;
        };
        let key = pr.pr.clone();
        pr.loading_sessions = true;
        ctx.spawn(
            async move { doubts::sessions(live, trails, &checkout, &key) },
            |me, sessions, ctx| {
                let Some(pr) = me.pr.as_mut() else {
                    return;
                };
                pr.loading_sessions = false;
                if let Some(composer) = &mut pr.composer
                    && !composer.chosen
                    && let Some(newest) = sessions
                        .iter()
                        .find(|s| s.relation == Relation::ThisPr && !s.missing)
                {
                    composer.target = Target::of(newest);
                }
                pr.sessions = sessions;
                ctx.notify();
            },
        );
    }

    fn pr_send_doubt(&mut self, ctx: &mut ViewContext<Self>) {
        let known: HashSet<EntityId> = live_sessions(ctx.window_id(), ctx)
            .into_iter()
            .map(|live| live.terminal)
            .collect();
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let (Some(review), Some(composer)) = (&pr.review, &pr.composer) else {
            return;
        };
        let question = composer.question.as_ref(ctx).buffer_text(ctx);
        if question.trim().is_empty() {
            return;
        }
        let dir = review.dir.clone();
        let rev = match &pr.base {
            Base::Commit { sha, .. } => sha.clone(),
            Base::Pr | Base::Since => review.head_sha.clone(),
        };
        let Some(composer) = pr.composer.take() else {
            return;
        };
        let mut doubt = Doubt::new(
            composer.path,
            (composer.start, composer.end),
            question.trim().to_string(),
            composer.snippet,
            rev,
        );
        doubt.title = composer.target.title(&pr.pr);
        let (terminal, cwd, command) = match &composer.target {
            Target::Terminal { id, .. } => {
                ctx.dispatch_typed_action_deferred(WorkspaceAction::FocusTerminalViewInWorkspace {
                    terminal_view_id: *id,
                });
                (Some(*id), dir, None)
            }
            Target::Resume {
                session_id, cwd, ..
            } => (
                None,
                cwd.clone(),
                Some(format!("claude --resume {session_id}")),
            ),
            Target::New => (None, dir, Some("claude".to_string())),
        };
        if let Some(input) = command {
            ctx.dispatch_typed_action_deferred(WorkspaceAction::AddTerminalTabIn {
                dir: cwd.clone(),
                input,
            });
        }
        log_event(
            "doubt",
            &pr.pr,
            serde_json::json!({
                "path": doubt.path,
                "lines": { "start": doubt.line_start, "end": doubt.line_end },
            }),
        );
        pr.save_doubt(&doubt);
        pr.outbox.push(Outgoing {
            doubt: doubt.id.clone(),
            terminal,
            cwd,
            known,
            text: format!("{PASTE_START}{}{PASTE_END}", doubt.message(&pr.pr)),
        });
        let id = doubt.id.clone();
        pr.open_doubts.insert(id.clone());
        pr.doubts.push(doubt);
        pr.last = Some(composer.target);
        self.pr_drain(ctx);
        let queued = self.pr.as_ref().is_some_and(|pr| pr.queued(&id));
        let toast = if terminal.is_none() {
            "press Enter in the new tab to start claude; the doubt goes in once it is ready"
        } else if queued {
            "waiting on you: the doubt goes in once the session is at its prompt"
        } else {
            "sent"
        };
        self.pr_toast(toast.to_string(), ctx);
    }

    /// Hands each waiting doubt to its session once that session is at its prompt.
    fn pr_drain(&mut self, ctx: &mut ViewContext<Self>) {
        let window = ctx.window_id();
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        if pr.outbox.is_empty() {
            return;
        }
        let live = live_sessions(window, ctx);
        let mut index = 0;
        while index < pr.outbox.len() {
            let out = &mut pr.outbox[index];
            if out.terminal.is_none() {
                out.terminal = live
                    .iter()
                    .find(|l| !out.known.contains(&l.terminal) && l.cwd.as_ref() == Some(&out.cwd))
                    .map(|l| l.terminal);
                if let Some(id) = out.terminal
                    && let Some(last) = &pr.last
                    && !matches!(last, Target::Terminal { .. })
                {
                    let title = last.title(&pr.pr);
                    pr.last = Some(Target::Terminal { id, title });
                }
            }
            let out = &pr.outbox[index];
            let ready = out.terminal.and_then(|id| {
                let session = live.iter().find(|l| l.terminal == id && l.idle)?;
                (!pr.pasted.contains(&id)).then_some((id, session.session_id.clone()))
            });
            let Some((id, session_id)) = ready else {
                index += 1;
                continue;
            };
            let text = out.text.clone();
            let written = ctx
                .view_with_id::<TerminalView>(window, id)
                .is_some_and(|view| {
                    view.update(ctx, |view, ctx| view.try_send_text_to_cli_agent(text, ctx))
                });
            if !written {
                index += 1;
                continue;
            }
            pr.pasted.insert(id);
            let out = pr.outbox.remove(index);
            if let Some(doubt) = pr.doubts.iter_mut().find(|d| d.id == out.doubt) {
                doubt.session_id = session_id.or(doubt.session_id.take());
                let doubt = doubt.clone();
                pr.save_doubt(&doubt);
            }
        }
        ctx.notify();
    }

    fn on_agent_event(&mut self, event: &CLIAgentSessionsModelEvent, ctx: &mut ViewContext<Self>) {
        match event {
            CLIAgentSessionsModelEvent::StatusChanged {
                terminal_view_id,
                status,
                is_prompt_submit,
                session_context,
                ..
            } => {
                if *is_prompt_submit && let Some(pr) = self.pr.as_mut() {
                    pr.pasted.remove(terminal_view_id);
                }
                if *status == CLIAgentSessionStatus::Success {
                    self.pr_take_answers(session_context, ctx);
                }
            }
            CLIAgentSessionsModelEvent::Ended {
                terminal_view_id, ..
            } => {
                if let Some(pr) = self.pr.as_mut() {
                    pr.pasted.remove(terminal_view_id);
                }
            }
            CLIAgentSessionsModelEvent::Started { .. }
            | CLIAgentSessionsModelEvent::SessionUpdated { .. } => {}
        }
        self.pr_drain(ctx);
    }

    /// At the end of a turn, reads the session's transcript for the turns that carry a pending
    /// doubt's marker and keeps what the assistant said in them.
    fn pr_take_answers(&mut self, context: &CLIAgentSessionContext, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let Some(path) = context.transcript_path.clone() else {
            return;
        };
        let pending: Vec<(String, String)> = pr
            .doubts
            .iter()
            .filter(|d| !d.done && !pr.queued(&d.id))
            .map(|d| (d.id.clone(), d.marker.clone()))
            .collect();
        if pending.is_empty() {
            return;
        }
        let response = context.response.clone().unwrap_or_default();
        let session_id = context.session_id.clone();
        ctx.spawn(
            async move { std::fs::read_to_string(path).unwrap_or_default() },
            move |me, transcript, ctx| {
                let Some(pr) = me.pr.as_mut() else {
                    return;
                };
                for (id, marker) in pending {
                    let Some((answer, _)) = doubts::answer_to(&transcript, &marker) else {
                        continue;
                    };
                    let Some(doubt) = pr.doubts.iter_mut().find(|d| d.id == id) else {
                        continue;
                    };
                    doubt.answer = if answer.is_empty() {
                        response.clone()
                    } else {
                        answer
                    };
                    doubt.done = true;
                    doubt.session_id = session_id.clone().or(doubt.session_id.take());
                    let doubt = doubt.clone();
                    pr.answers.remove(&doubt.id);
                    log_event(
                        "answer",
                        &pr.pr,
                        serde_json::json!({ "doubt": doubt.id, "path": doubt.path }),
                    );
                    pr.save_doubt(&doubt);
                }
                me.pr_answer_editors(ctx);
                me.pr_relayout();
                ctx.notify();
            },
        );
    }

    /// The Markdown views that answered doubts render in.
    fn pr_answer_editors(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_ref() else {
            return;
        };
        let missing: Vec<(String, String)> = pr
            .doubts
            .iter()
            .filter(|d| !d.answer.is_empty() && !pr.answers.contains_key(&d.id))
            .map(|d| (d.id.clone(), d.answer.clone()))
            .collect();
        for (id, answer) in missing {
            let editor = create_readonly_comment_markdown_editor(&answer, true, None, ctx);
            if let Some(pr) = self.pr.as_mut() {
                pr.answers.insert(id, editor);
            }
        }
    }

    fn pr_jump_to_doubt(&mut self, id: &str, ctx: &mut ViewContext<Self>) {
        let Some(pr) = self.pr.as_mut() else {
            return;
        };
        let Some(doubt) = pr.doubts.iter_mut().find(|d| d.id == id) else {
            return;
        };
        doubt.seen |= !doubt.answer.is_empty();
        let doubt = doubt.clone();
        pr.save_doubt(&doubt);
        pr.open_doubts.insert(doubt.id.clone());
        pr.pending = Some((doubt.path.clone(), Some(doubt.line_end as u32)));
        let in_commit = matches!(pr.base, Base::Commit { .. });
        if in_commit {
            self.pr_set_base(Base::Pr, ctx);
        } else {
            self.pr_after_load(ctx);
        }
    }

    /// Shown instead of the diffs while the review opens, or when it could not.
    pub(super) fn render_pr_placeholder(
        &self,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        if pr.review.is_some() {
            return None;
        }
        Some(match &pr.error {
            Some(err) => self.render_error_state(err, appearance),
            None => Self::render_loading_state(appearance),
        })
    }

    pub(super) fn render_pr_header(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let review = pr.review.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();

        let title = Text::new(
            format!("#{} {}", review.pr.number, review.title),
            appearance.ui_font_family(),
            size + 1.,
        )
        .with_style(Properties::default().weight(Weight::Semibold))
        .with_color(fg)
        .soft_wrap(false)
        .with_clip(ClipConfig::end())
        .finish();
        let sub = text(
            format!(
                "{}/{} · {} · {} ← {}",
                review.pr.owner,
                review.pr.repo,
                review.author,
                review.base_ref,
                short(&review.head_sha)
            ),
            SMALL + 1.,
            muted,
            appearance,
        );
        let left = Flex::column()
            .with_child(title)
            .with_child(Container::new(sub).with_margin_top(2.).finish())
            .finish();

        let total = review.files.len();
        let read = review.read_files.len();
        let filled = if total == 0 {
            0.
        } else {
            METER_WIDTH * read as f32 / total as f32
        };
        let bar = |width: f32, fill: warp_core::ui::theme::Fill| {
            ConstrainedBox::new(Rect::new().with_background(fill).finish())
                .with_width(width)
                .with_height(4.)
                .finish()
        };
        let meter = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(bar(filled, theme.accent()))
            .with_child(bar(METER_WIDTH - filled, theme.surface_3()))
            .with_child(
                Container::new(text(
                    format!("{read} of {total} read"),
                    size,
                    fg,
                    appearance,
                ))
                .with_margin_left(8.)
                .finish(),
            )
            .finish();

        let mut right = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(Container::new(meter).with_margin_right(6.).finish());
        if pr.description.is_some() {
            right.add_child(pr.pill(
                "description",
                text("Description", size, fg, appearance),
                PrAction::ToggleDescription,
                appearance,
            ));
        }
        let sync = if pr.syncing { "Syncing…" } else { "Sync" };
        right.add_child(pr.pill(
            "sync",
            text(sync, size, fg, appearance),
            PrAction::Sync,
            appearance,
        ));
        let changed = review.changed_since.len();
        if changed > 0 && review.prev_head_sha.is_some() {
            right.add_child(pr.pill(
                "since",
                text(
                    format!("{changed} changed"),
                    size,
                    theme.ui_warning_color(),
                    appearance,
                ),
                PrAction::ShowSince,
                appearance,
            ));
        }
        let unseen = pr.unseen();
        let agent = if unseen > 0 {
            format!("Agent · {unseen} new")
        } else {
            "Agent".to_string()
        };
        right.add_child(pr.pill(
            "agent",
            text(agent, size, fg, appearance),
            PrAction::Tab(PrTab::Doubts),
            appearance,
        ));
        right.add_child(
            ConstrainedBox::new(ChildView::new(&self.file_nav_button).finish())
                .with_height(warp_core::ui::icons::ICON_DIMENSIONS)
                .with_width(warp_core::ui::icons::ICON_DIMENSIONS)
                .finish(),
        );

        let header = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Shrinkable::new(1., Clipped::new(left).finish()).finish())
            .with_child(right.finish())
            .finish();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Container::new(header).with_margin_bottom(8.).finish());
        if let Some(banner) = self.render_pr_banner(pr, review, appearance) {
            column.add_child(banner);
        }
        if pr.description_open
            && let Some(description) = &pr.description
        {
            column.add_child(
                Container::new(
                    ConstrainedBox::new(ChildView::new(description).finish())
                        .with_max_height(280.)
                        .finish(),
                )
                .with_uniform_padding(8.)
                .with_margin_bottom(8.)
                .with_border(Border::all(1.).with_border_fill(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
                .finish(),
            );
        }
        Some(
            Container::new(column.finish())
                .with_margin_top(super::CONTENT_TOP_MARGIN)
                .finish(),
        )
    }

    fn render_pr_banner(
        &self,
        pr: &PrReview,
        review: &Review,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let (label, extra) = match &pr.base {
            Base::Pr => return None,
            Base::Since => (
                format!(
                    "Changes since your read: {} → {}",
                    review.prev_head_sha.as_deref().map_or("", short),
                    short(&review.head_sha)
                ),
                None,
            ),
            Base::Commit { sha, .. } => {
                let subject = review
                    .commits
                    .iter()
                    .find(|commit| &commit.sha == sha)
                    .map_or("", |commit| commit.subject.as_str());
                (
                    format!("Commit {} {subject}", short(sha)),
                    Some(pr.pill(
                        "banner-mark-commit",
                        text("Mark commit read", size, fg, appearance),
                        PrAction::MarkCommit(sha.clone()),
                        appearance,
                    )),
                )
            }
        };
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(Expanded::new(1., text(label, size, fg, appearance)).finish());
        if let Some(extra) = extra {
            row.add_child(extra);
        }
        row.add_child(pr.pill(
            "banner-back",
            text("Back to the PR", size, fg, appearance),
            PrAction::BackToPr,
            appearance,
        ));
        Some(
            Container::new(row.finish())
                .with_horizontal_padding(8.)
                .with_vertical_padding(6.)
                .with_margin_bottom(8.)
                .with_background(theme.surface_1())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                .finish(),
        )
    }

    /// The sidebar's dim state and tags for a changed file.
    pub(super) fn pr_file_marks(&self, path: &str) -> Option<(bool, Vec<&'static str>)> {
        let pr = self.pr.as_ref()?;
        Some((pr.is_read(path), pr.tags(path)))
    }

    /// The tabs over the sidebar, and the Commits or Doubts list in place of the files.
    pub(super) fn render_pr_sidebar(
        &self,
        files: Box<dyn Element>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let Some((pr, review)) = self
            .pr
            .as_ref()
            .and_then(|pr| Some((pr, pr.review.as_ref()?)))
        else {
            return files;
        };
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let open = pr.doubts.iter().filter(|d| !d.resolved).count();
        let mut tabs = Flex::row().with_spacing(4.);
        for (tab, label) in [
            (PrTab::Files, format!("Files {}", review.files.len())),
            (PrTab::Commits, format!("Commits {}", review.commits.len())),
            (PrTab::Doubts, format!("Doubts {open}")),
        ] {
            let color = if tab == pr.tab { fg } else { muted };
            tabs.add_child(pr.row(
                &format!("tab:{label}"),
                text(label, size, color, appearance),
                PrAction::Tab(tab),
                appearance,
            ));
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(tabs.finish())
                    .with_margin_bottom(6.)
                    .finish(),
            );
        match pr.tab {
            PrTab::Files => {
                let noise = pr.noise_left();
                let mut counts = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Expanded::new(
                            1.,
                            text(
                                format!(
                                    "{} of {} read",
                                    review.read_files.len(),
                                    review.files.len()
                                ),
                                SMALL + 1.,
                                muted,
                                appearance,
                            ),
                        )
                        .finish(),
                    );
                if noise > 0 {
                    counts.add_child(pr.pill(
                        "skip-noise",
                        text(format!("Skip noise {noise}"), SMALL + 1., fg, appearance),
                        PrAction::SkipNoise,
                        appearance,
                    ));
                }
                column.add_child(
                    Container::new(counts.finish())
                        .with_horizontal_padding(8.)
                        .with_margin_bottom(4.)
                        .finish(),
                );
                column.add_child(files);
            }
            PrTab::Commits => column.add_child(self.render_pr_commits(pr, review, appearance)),
            PrTab::Doubts => column.add_child(self.render_pr_doubt_list(pr, appearance)),
        }
        column.finish()
    }

    fn render_pr_commits(
        &self,
        pr: &PrReview,
        review: &Review,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let shown = match &pr.base {
            Base::Commit { sha, path } => Some((sha.as_str(), path.as_str())),
            Base::Pr | Base::Since => None,
        };
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for commit in &review.commits {
            let chunks: Vec<&Chunk> = review
                .chunks
                .iter()
                .filter(|chunk| chunk.sha == commit.sha)
                .collect();
            let all_read = chunks.iter().all(|chunk| chunk.verdict != Verdict::None);
            let open = pr.open_commits.contains(&commit.sha);
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(text(
                    if open { "▾ " } else { "▸ " },
                    size,
                    muted,
                    appearance,
                ))
                .with_child(text(
                    short(&commit.sha).to_string(),
                    SMALL + 1.,
                    muted,
                    appearance,
                ))
                .with_child(
                    Expanded::new(
                        1.,
                        Container::new(text(
                            commit.subject.clone(),
                            size,
                            if all_read { muted } else { fg },
                            appearance,
                        ))
                        .with_margin_left(6.)
                        .finish(),
                    )
                    .finish(),
                )
                .with_child(text(
                    format!("{}", chunks.len()),
                    SMALL + 1.,
                    muted,
                    appearance,
                ))
                .finish();
            column.add_child(pr.row(
                &format!("commit:{}", commit.sha),
                row,
                PrAction::ToggleCommit(commit.sha.clone()),
                appearance,
            ));
            if !open {
                continue;
            }
            for chunk in chunks {
                let current = shown == Some((chunk.sha.as_str(), chunk.path.as_str()));
                let name = chunk
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&chunk.path)
                    .to_string();
                let color = if chunk.verdict != Verdict::None {
                    muted
                } else {
                    fg
                };
                let row = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(Expanded::new(1., text(name, size, color, appearance)).finish())
                    .with_child(text(
                        format!("+{}/-{}", chunk.adds, chunk.dels),
                        SMALL + 1.,
                        muted,
                        appearance,
                    ))
                    .finish();
                let mut entry = Container::new(pr.row(
                    &format!("chunk:{}:{}", chunk.sha, chunk.path),
                    row,
                    PrAction::OpenCommitFile {
                        sha: chunk.sha.clone(),
                        path: chunk.path.clone(),
                    },
                    appearance,
                ))
                .with_margin_left(16.);
                if current {
                    entry = entry
                        .with_background(theme.surface_2())
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                }
                column.add_child(entry.finish());
            }
            let label = if all_read {
                "Mark commit unread"
            } else {
                "Mark commit read"
            };
            column.add_child(
                Container::new(pr.pill(
                    &format!("mark-commit:{}", commit.sha),
                    text(label, SMALL + 1., fg, appearance),
                    PrAction::MarkCommit(commit.sha.clone()),
                    appearance,
                ))
                .with_margin_left(16.)
                .with_margin_top(4.)
                .finish(),
            );
        }
        column.finish()
    }

    fn render_pr_doubt_list(&self, pr: &PrReview, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if pr.doubts.is_empty() {
            column.add_child(
                Container::new(text(
                    "Select lines and Ask a doubt.",
                    size,
                    muted,
                    appearance,
                ))
                .with_horizontal_padding(8.)
                .finish(),
            );
        }
        for doubt in pr.doubts.iter().rev() {
            let fresh = !doubt.answer.is_empty() && !doubt.seen;
            let state = if fresh { "new answer" } else { pr.state(doubt) };
            let body = Flex::column()
                .with_child(text(
                    doubt
                        .question
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_string(),
                    size,
                    if doubt.resolved { muted } else { fg },
                    appearance,
                ))
                .with_child(text(
                    format!("{} · {state}", doubt.place()),
                    SMALL + 1.,
                    if fresh {
                        theme.ui_warning_color()
                    } else {
                        muted
                    },
                    appearance,
                ))
                .finish();
            let check = pr.pill(
                &format!("resolve:{}", doubt.id),
                text(
                    if doubt.resolved { "✓" } else { " " },
                    SMALL + 1.,
                    fg,
                    appearance,
                ),
                PrAction::Resolve(doubt.id.clone()),
                appearance,
            );
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Container::new(check).with_margin_right(8.).finish())
                .with_child(
                    Expanded::new(
                        1.,
                        pr.row(
                            &format!("doubt:{}", doubt.id),
                            body,
                            PrAction::Jump(doubt.id.clone()),
                            appearance,
                        ),
                    )
                    .finish(),
                )
                .finish();
            column.add_child(Container::new(row).with_horizontal_padding(8.).finish());
        }
        column.finish()
    }

    /// "Mark read" on a file header.
    pub(super) fn render_pr_mark_button(
        &self,
        path: &str,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let theme = appearance.theme();
        let (label, color) = if pr.is_read(path) {
            ("Read ✓", theme.nonactive_ui_text_color().into_solid())
        } else {
            ("Mark read", theme.active_ui_text_color().into_solid())
        };
        Some(pr.pill(
            &format!("mark:{path}"),
            text(label, appearance.ui_font_size(), color, appearance),
            PrAction::MarkFile(path.to_string()),
            appearance,
        ))
    }

    /// "change i/n" on the file at the top of the viewport (i is the last hunk that has reached
    /// the top), "n changes" on the others.
    pub(super) fn render_pr_change_label(
        &self,
        path: &str,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        self.pr.as_ref()?;
        let CodeReviewViewState::Loaded(state) = self.state() else {
            return None;
        };
        let (index, _, file) = state.file_states.get_full(path)?;
        let count = file.file_diff.hunks.len();
        if count == 0 {
            return None;
        }
        let label = if index == self.viewported_list_state.get_scroll_index() {
            let top = self.viewported_list_state.get_scroll_offset().as_f32();
            let editor = file.editor_state.as_ref()?.editor.as_ref(app).editor();
            let reached = file
                .file_diff
                .hunks
                .iter()
                .filter(|hunk| {
                    let line = LineCount::from(hunk.new_start_line.max(1) - 1);
                    let location = EditorLineLocation::Current {
                        line_number: line,
                        line_range: line..LineCount::from(hunk.new_start_line.max(1)),
                    };
                    let (start, _) = editor.read(app, |view, ctx| view.line_location_to_offsets(&location, ctx));
                    self.get_match_character_bounds(index, start, start + CharOffset::from(1), app)
                        .is_some_and(|(y, _)| y.as_f32() <= top + 1.)
                })
                .count();
            format!("change {}/{count}", reached.max(1))
        } else {
            format!("{count} changes")
        };
        Some(text(
            label,
            SMALL + 1.,
            appearance.theme().nonactive_ui_text_color().into_solid(),
            appearance,
        ))
    }

    /// The owners line and the file's signals, under its header.
    pub(super) fn render_pr_signals(
        &self,
        path: &str,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let found = self.pr.as_ref()?.review.as_ref()?.signals.get(path)?;
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let warn = theme.ui_warning_color();
        let mut ordered: Vec<_> = found.iter().collect();
        ordered.sort_by_key(|signal| signal.kind != "owners");
        let mut line = Text::new("", appearance.ui_font_family(), SMALL + 1.)
            .soft_wrap(true)
            .with_color(muted);
        for (index, signal) in ordered.into_iter().enumerate() {
            if index > 0 {
                line.add_text_with_highlights("  ·  ", muted, Properties::default());
            }
            let label = match signals::glyph(&signal.kind) {
                Some(glyph) => format!("{glyph} {} ", signal.kind),
                None => format!("{} ", signal.kind),
            };
            line.add_text_with_highlights(label, warn, Properties::default());
            line.add_text_with_highlights(signals::line_note(signal), muted, Properties::default());
        }
        Some(
            Container::new(line.finish())
                .with_horizontal_padding(16.)
                .with_vertical_padding(4.)
                .with_background(theme.surface_1())
                .finish(),
        )
    }

    /// The doubts on `path` as comment cards, answer first, collapsible.
    pub(super) fn render_pr_doubts(
        &self,
        path: &str,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let fg = theme.active_ui_text_color().into_solid();
        let mine: Vec<&Doubt> = pr.doubts.iter().filter(|d| d.path == path).collect();
        if mine.is_empty() {
            return None;
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.);
        for doubt in mine {
            let title = format!(
                "Doubt · lines {}-{} · {}",
                doubt.line_start,
                doubt.line_end,
                pr.state(doubt)
            );
            let open = pr.open_doubts.contains(&doubt.id);
            let id = doubt.id.clone();
            let click = HeaderClickHandler {
                mouse_state: pr.mouse(&format!("card:{id}")),
                on_click: std::rc::Rc::new(move |ctx| {
                    ctx.dispatch_typed_action(CodeReviewAction::Pr(PrAction::ToggleDoubt(
                        id.clone(),
                    )))
                }),
            };
            let resolve = pr.pill(
                &format!("card-resolve:{}", doubt.id),
                text(
                    if doubt.resolved {
                        "Resolved ✓"
                    } else {
                        "Resolve"
                    },
                    SMALL + 1.,
                    fg,
                    appearance,
                ),
                PrAction::Resolve(doubt.id.clone()),
                appearance,
            );
            let body = open.then(|| {
                let mut body = Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_child(
                        Text::new(
                            doubt.question.clone(),
                            appearance.ui_font_family(),
                            appearance.ui_font_size(),
                        )
                        .with_color(muted)
                        .finish(),
                    );
                let answer: Box<dyn Element> = match pr.answers.get(&doubt.id) {
                    Some(editor) => ChildView::new(editor).finish(),
                    None => text(
                        pr.state(doubt),
                        appearance.ui_font_size(),
                        muted,
                        appearance,
                    ),
                };
                body.add_child(Container::new(answer).with_margin_top(8.).finish());
                body.finish()
            });
            column.add_child(render_note_card(
                &title,
                Some(resolve),
                Some(&click),
                body,
                app,
            ));
        }
        Some(
            Container::new(column.finish())
                .with_uniform_padding(8.)
                .finish(),
        )
    }

    /// The doubt box: where, the code, the question and where it goes.
    pub(super) fn render_pr_composer(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let pr = self.pr.as_ref()?;
        let composer = pr.composer.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(text(
                format!(
                    "Your doubt on {}. The file, lines and code go with it.",
                    doubts::place(&composer.path, composer.start, composer.end)
                ),
                size,
                muted,
                appearance,
            ));
        if !composer.snippet.is_empty() {
            column.add_child(
                Container::new(
                    ConstrainedBox::new(
                        Clipped::new(
                            Text::new(
                                composer.snippet.clone(),
                                appearance.monospace_font_family(),
                                SMALL,
                            )
                            .with_color(muted)
                            .finish(),
                        )
                        .finish(),
                    )
                    .with_max_height(120.)
                    .finish(),
                )
                .with_margin_top(6.)
                .with_uniform_padding(6.)
                .with_background(theme.background())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish(),
            );
        }
        column.add_child(
            Container::new(
                ConstrainedBox::new(ChildView::new(&composer.question).finish())
                    .with_min_height(54.)
                    .finish(),
            )
            .with_margin_top(6.)
            .with_uniform_padding(6.)
            .with_background(theme.background())
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
            .finish(),
        );
        column.add_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.)
                    .with_child(text("Send to", size, muted, appearance))
                    .with_child(pr.pill(
                        "pick",
                        text(
                            format!("{} ▾", composer.target.title(&pr.pr)),
                            size,
                            fg,
                            appearance,
                        ),
                        PrAction::Pick,
                        appearance,
                    ))
                    .finish(),
            )
            .with_margin_top(8.)
            .finish(),
        );
        if composer.picking {
            column.add_child(self.render_pr_targets(pr, composer, appearance));
        }
        if let Some((note, warn)) = note(&composer.target, &pr.sessions) {
            let color = if warn {
                theme.ui_warning_color()
            } else {
                muted
            };
            column.add_child(
                Container::new(
                    Text::new(note, appearance.ui_font_family(), SMALL + 1.)
                        .with_color(color)
                        .finish(),
                )
                .with_margin_top(4.)
                .finish(),
            );
        }
        let send = if composer.target == Target::New {
            "Start session and send"
        } else {
            "Send"
        };
        column.add_child(
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.)
                    .with_child(
                        Expanded::new(
                            1.,
                            text(
                                "enter sends · shift enter for a new line · esc cancels",
                                SMALL + 1.,
                                muted,
                                appearance,
                            ),
                        )
                        .finish(),
                    )
                    .with_child(pr.pill(
                        "cancel",
                        text("Cancel", size, fg, appearance),
                        PrAction::Cancel,
                        appearance,
                    ))
                    .with_child(pr.pill(
                        "send",
                        text(send, size, fg, appearance),
                        PrAction::Send,
                        appearance,
                    ))
                    .finish(),
            )
            .with_margin_top(8.)
            .finish(),
        );
        Some(
            ConstrainedBox::new(
                Container::new(column.finish())
                    .with_uniform_padding(12.)
                    .with_background(theme.surface_1())
                    .with_border(Border::all(1.).with_border_fill(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
                    .finish(),
            )
            .with_max_width(560.)
            .finish(),
        )
    }

    /// The Send to choices, grouped by what each session will see when it reads files.
    fn render_pr_targets(
        &self,
        pr: &PrReview,
        composer: &Composer,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let mut group = |label: &str, options: Vec<(String, Target, bool)>| {
            if options.is_empty() {
                return;
            }
            column.add_child(
                Container::new(text(label.to_string(), SMALL, muted, appearance))
                    .with_margin_top(6.)
                    .finish(),
            );
            for (label, target, disabled) in options {
                let color = if disabled { muted } else { fg };
                let mut row = text(label, size, color, appearance);
                if target == composer.target {
                    row = Container::new(row)
                        .with_background(theme.surface_2())
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                        .finish();
                }
                if disabled {
                    column.add_child(Container::new(row).with_horizontal_padding(8.).finish());
                } else {
                    column.add_child(pr.row(
                        &format!("target:{}", target.key()),
                        row,
                        PrAction::Target(target),
                        appearance,
                    ));
                }
            }
        };
        let label = |s: &Session| {
            let summary: String = s.title.chars().take(60).collect();
            let date = s
                .modified
                .map_or(String::new(), |at| format!(" · {}", at.format("%b %-d")));
            let gone = if s.missing { " · folder gone" } else { "" };
            format!("{summary}{date}{gone}")
        };
        group(
            "Open in coconut",
            pr.sessions
                .iter()
                .filter(|s| s.terminal.is_some())
                .map(|s| (s.title.clone(), Target::of(s), false))
                .collect(),
        );
        for (relation, name) in [
            (Relation::ThisPr, "This PR"),
            (Relation::OtherPr, "Other PRs in this repo"),
            (Relation::Clone, "Your clone of this repo"),
        ] {
            group(
                name,
                pr.sessions
                    .iter()
                    .filter(|s| s.terminal.is_none() && s.relation == relation)
                    .map(|s| (label(s), Target::of(s), s.missing))
                    .collect(),
            );
        }
        group(
            "New",
            vec![(
                "New session in this PR's checkout".to_string(),
                Target::New,
                false,
            )],
        );
        if pr.loading_sessions {
            column.add_child(text("loading sessions…", SMALL, muted, appearance));
        }
        Container::new(
            ConstrainedBox::new(column.finish())
                .with_max_height(260.)
                .finish(),
        )
        .with_margin_top(4.)
        .with_uniform_padding(6.)
        .with_border(Border::all(1.).with_border_fill(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish()
    }
}
