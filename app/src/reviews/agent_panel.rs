//! Asking about lines: the doubt box and where it goes, delivery into a session's terminal,
//! answers above the code, the Doubts tab, and the agent panel with its Updates tray.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use warpui::clipboard::ClipboardContent;
use warpui::elements::new_scrollable::{NewScrollable, ScrollableAppearance, SingleAxisConfig};
use warpui::elements::{
    Border, ChildView, Clipped, ClippedScrollStateHandle, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, Expanded, Fill, Flex, Hoverable, MainAxisSize, MouseStateHandle,
    ParentElement, Radius, ScrollbarWidth, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::{AppContext, Element, EntityId, SingletonEntity, ViewContext, ViewHandle, WindowId};

use super::{FONT_SIZE, ReviewAction, ReviewView, SMALL, Tab, button, gap, mono, text};
use crate::appearance::Appearance;
use crate::editor::{
    EditorOptions, EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions,
};
use crate::projects::ProjectsModel;
use crate::reviews::doubts::{self, Doubt, Live, Relation, Session};
use crate::reviews::{LineBarProvider, LineSelection, PrRef, log_event};
use crate::terminal::cli_agent_sessions::{
    CLIAgentSessionContext, CLIAgentSessionStatus, CLIAgentSessionsModel,
    CLIAgentSessionsModelEvent,
};
use crate::terminal::{CLIAgent, TerminalView};
use crate::workspace::WorkspaceAction;

const PANEL_WIDTH: f32 = 400.;
const ANSWERS_HEIGHT: f32 = 260.;
const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";
const BIG_HISTORY: u64 = 5_000_000;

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
}

#[derive(Debug, Clone, PartialEq)]
pub enum AskAction {
    Start,
    Copy { code: bool },
    Pick,
    Target(Target),
    Send,
    Cancel,
    ToggleAnswer(String),
    Resolve(String),
    Jump(String),
    ToggleTray,
    Open(Target),
    Close,
}

/// The line bar's own actions.
pub(super) struct AskBar;

impl LineBarProvider for AskBar {
    fn labels(&self, _: &LineSelection, _: &AppContext) -> Vec<String> {
        ["Ask a doubt", "Copy ref", "Copy with code"]
            .map(String::from)
            .to_vec()
    }

    fn run(&self, item: usize, _: &LineSelection, ctx: &mut ViewContext<ReviewView>) {
        let action = match item {
            0 => AskAction::Start,
            1 => AskAction::Copy { code: false },
            _ => AskAction::Copy { code: true },
        };
        ctx.dispatch_typed_action_deferred(ReviewAction::Ask(action));
    }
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

pub(super) struct Ask {
    pub(super) doubts: Vec<Doubt>,
    composer: Option<Composer>,
    sessions: Vec<Session>,
    loading: bool,
    panel: bool,
    tray: bool,
    filter: ViewHandle<EditorView>,
    open_answers: HashSet<String>,
    outbox: Vec<Outgoing>,
    /// Terminals handed a doubt that the user has not submitted yet.
    pasted: HashSet<EntityId>,
    last: Option<Target>,
    jump: Option<u32>,
    answers_scroll: ClippedScrollStateHandle,
    panel_scroll: ClippedScrollStateHandle,
    mice: RefCell<HashMap<String, MouseStateHandle>>,
}

impl Ask {
    pub(super) fn new(ctx: &mut ViewContext<ReviewView>) -> Self {
        let filter = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let mut editor = EditorView::single_line(
                SingleLineEditorOptions {
                    text: TextOptions::ui_text(Some(FONT_SIZE), appearance),
                    ..Default::default()
                },
                ctx,
            );
            editor.set_placeholder_text("filter sessions by path, branch or summary…", ctx);
            editor
        });
        ctx.subscribe_to_view(&filter, |_, _, event, ctx| {
            if matches!(event, EditorEvent::Edited(_)) {
                ctx.notify();
            }
        });
        ctx.subscribe_to_model(&CLIAgentSessionsModel::handle(ctx), |me, _, event, ctx| {
            me.on_agent_event(event, ctx);
        });
        Self {
            doubts: Vec::new(),
            composer: None,
            sessions: Vec::new(),
            loading: false,
            panel: false,
            tray: true,
            filter,
            open_answers: HashSet::new(),
            outbox: Vec::new(),
            pasted: HashSet::new(),
            last: None,
            jump: None,
            answers_scroll: Default::default(),
            panel_scroll: Default::default(),
            mice: Default::default(),
        }
    }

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

    fn waiting(&self, doubt: &Doubt) -> &'static str {
        if self.queued(&doubt.id) {
            "waiting on you: it goes in once the session is at its prompt"
        } else if doubt.done {
            "no answer recorded"
        } else {
            "waiting for the session…"
        }
    }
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

fn lines_of(text: &str, start: u32, end: u32) -> String {
    text.lines()
        .skip(start.saturating_sub(1) as usize)
        .take(end.saturating_sub(start) as usize + 1)
        .collect::<Vec<_>>()
        .join("\n")
}

fn short_path(path: &str) -> String {
    let parts: Vec<&str> = path.rsplitn(3, '/').collect();
    parts
        .into_iter()
        .take(2)
        .rev()
        .collect::<Vec<_>>()
        .join("/")
}

fn short_cwd(cwd: &std::path::Path) -> String {
    let cwd = cwd.to_string_lossy().into_owned();
    match dirs::home_dir().map(|home| home.to_string_lossy().into_owned()) {
        Some(home) if cwd.starts_with(&home) => format!("~{}", &cwd[home.len()..]),
        _ => cwd,
    }
}

fn ago(at: Option<chrono::DateTime<chrono::Utc>>) -> String {
    let Some(at) = at else {
        return "unknown".to_string();
    };
    let s = (chrono::Utc::now() - at).num_seconds().max(0);
    match s {
        0..60 => "just now".to_string(),
        60..3600 => format!("{}m ago", s / 60),
        3600..86400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

/// What a session will see when it reads files, said before the doubt is sent.
fn note(target: &Target, sessions: &[Session]) -> Option<(String, bool)> {
    let session = |id: &str| sessions.iter().find(|s| s.id == id);
    let chosen = match target {
        Target::New => {
            return Some((
                "A fresh session in this PR's checkout. It knows nothing yet and reads what it needs."
                    .to_string(),
                false,
            ));
        }
        Target::Terminal { .. } => return Some(("Open in coconut now.".to_string(), false)),
        Target::Resume { session_id, .. } => session(session_id)?,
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

impl ReviewView {
    pub(super) fn handle_ask(&mut self, action: &AskAction, ctx: &mut ViewContext<Self>) {
        match action {
            AskAction::Start => self.start_doubt(ctx),
            AskAction::Copy { code } => self.copy_ref(*code, ctx),
            AskAction::Pick => {
                if let Some(composer) = &mut self.ask.composer {
                    composer.picking = !composer.picking;
                }
            }
            AskAction::Target(target) => {
                if let Some(composer) = &mut self.ask.composer {
                    composer.target = target.clone();
                    composer.chosen = true;
                    composer.picking = false;
                    ctx.focus(&composer.question);
                }
            }
            AskAction::Send => self.send_doubt(ctx),
            AskAction::Cancel => {
                self.ask.composer = None;
                ctx.focus_self();
            }
            AskAction::ToggleAnswer(id) => {
                if !self.ask.open_answers.remove(id) {
                    self.ask.open_answers.insert(id.clone());
                }
            }
            AskAction::Resolve(id) => {
                if let Some(doubt) = self.ask.doubts.iter_mut().find(|d| &d.id == id) {
                    doubt.resolved = !doubt.resolved;
                    let doubt = doubt.clone();
                    self.save_doubt(&doubt);
                }
            }
            AskAction::Jump(id) => self.jump_to_doubt(id, ctx),
            AskAction::ToggleTray => self.ask.tray = !self.ask.tray,
            AskAction::Open(target) => self.open_session(target, ctx),
            AskAction::Close => self.ask.panel = false,
        }
        ctx.notify();
    }

    pub(super) fn toggle_agent(&mut self, ctx: &mut ViewContext<Self>) {
        self.ask.panel = !self.ask.panel;
        if self.ask.panel {
            self.refresh_sessions(ctx);
        }
        ctx.notify();
    }

    pub(super) fn ask_panel_open(&self) -> bool {
        self.ask.panel
    }

    /// Keys go to the doubt box or the session filter, not the review's shortcuts.
    pub(super) fn ask_typing(&self, app: &AppContext) -> bool {
        self.ask.composer.is_some() || self.ask.filter.is_focused(app)
    }

    /// A tab's name; Doubts carries how many are not resolved.
    pub(super) fn tab_label(&self, tab: Tab) -> String {
        let open = self.ask.doubts.iter().filter(|d| !d.resolved).count();
        match tab {
            Tab::Doubts if open > 0 => format!("{} {open}", tab.label()),
            Tab::Changes | Tab::Commits | Tab::Repo | Tab::Doubts => tab.label().to_string(),
        }
    }

    pub(super) fn load_doubts(&mut self) {
        if let Some(store) = &self.store {
            self.ask.doubts = store.doubts(&self.pr);
        }
    }

    fn save_doubt(&self, doubt: &Doubt) {
        if let Some(store) = &self.store
            && let Err(err) = store.save_doubt(&self.pr, doubt)
        {
            log::warn!("Failed to save doubt {}: {err:#}", doubt.id);
        }
    }

    fn shown_text(&self, app: &AppContext) -> String {
        self.shown.as_ref().map_or_else(String::new, |shown| {
            shown.editor.as_ref(app).text(app).as_str().to_string()
        })
    }

    fn copy_ref(&mut self, code: bool, ctx: &mut ViewContext<Self>) {
        let Some(selection) = self.selection(ctx) else {
            self.show_toast("select lines first".to_string(), ctx);
            return;
        };
        let reference = doubts::place(&selection.path, selection.start, selection.end);
        let content = if code {
            let from = selection.start.saturating_sub(3).max(1);
            let body = lines_of(&self.shown_text(ctx), from, selection.end + 3);
            format!("```\n// {reference}\n{body}\n```")
        } else {
            reference.clone()
        };
        ctx.clipboard().write(ClipboardContent::plain_text(content));
        let toast = if code {
            "copied with context".to_string()
        } else {
            format!("copied {reference}")
        };
        self.show_toast(toast, ctx);
    }

    fn start_doubt(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(selection) = self.selection(ctx) else {
            return;
        };
        let snippet = lines_of(&self.shown_text(ctx), selection.start, selection.end);
        let question = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let mut editor = EditorView::new(
                EditorOptions {
                    text: TextOptions::ui_text(Some(FONT_SIZE), appearance),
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
            EditorEvent::Enter => me.handle_ask(&AskAction::Send, ctx),
            EditorEvent::Escape => me.handle_ask(&AskAction::Cancel, ctx),
            _ => {}
        });
        ctx.focus(&question);
        let live: HashSet<EntityId> = live_sessions(ctx.window_id(), ctx)
            .into_iter()
            .map(|live| live.terminal)
            .collect();
        let remembered = self.ask.last.clone().filter(|target| match target {
            Target::Terminal { id, .. } => live.contains(id),
            Target::Resume { .. } | Target::New => true,
        });
        self.ask.composer = Some(Composer {
            path: selection.path,
            start: selection.start,
            end: selection.end,
            snippet,
            question,
            chosen: remembered.is_some(),
            target: remembered.unwrap_or(Target::New),
            picking: false,
        });
        self.refresh_sessions(ctx);
    }

    fn refresh_sessions(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(review) = &self.review else {
            return;
        };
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
        let checkout = review.dir.clone();
        let pr = review.pr.clone();
        self.ask.loading = true;
        ctx.spawn(
            async move { doubts::sessions(live, trails, &checkout, &pr) },
            |me, sessions, ctx| {
                me.ask.loading = false;
                if let Some(composer) = &mut me.ask.composer
                    && !composer.chosen
                    && let Some(newest) = sessions
                        .iter()
                        .find(|s| s.relation == Relation::ThisPr && !s.missing)
                {
                    composer.target = Target::of(newest);
                }
                me.ask.sessions = sessions;
                ctx.notify();
            },
        );
    }

    fn send_doubt(&mut self, ctx: &mut ViewContext<Self>) {
        let (Some(review), Some(composer)) = (&self.review, &self.ask.composer) else {
            return;
        };
        let question = composer.question.as_ref(ctx).buffer_text(ctx);
        if question.trim().is_empty() {
            return;
        }
        let (pr, dir, head) = (
            review.pr.clone(),
            review.dir.clone(),
            review.head_sha.clone(),
        );
        let Some(composer) = self.ask.composer.take() else {
            return;
        };
        let mut doubt = Doubt::new(
            composer.path,
            (composer.start, composer.end),
            question.trim().to_string(),
            composer.snippet,
            head,
        );
        doubt.title = composer.target.title(&pr);
        let known = live_sessions(ctx.window_id(), ctx)
            .into_iter()
            .map(|live| live.terminal)
            .collect();
        let (terminal, cwd) = match &composer.target {
            Target::Terminal { id, .. } => {
                ctx.dispatch_typed_action_deferred(WorkspaceAction::FocusTerminalViewInWorkspace {
                    terminal_view_id: *id,
                });
                (Some(*id), dir)
            }
            Target::Resume {
                session_id, cwd, ..
            } => {
                self.open_terminal(cwd.clone(), format!("claude --resume {session_id}"), ctx);
                (None, cwd.clone())
            }
            Target::New => {
                self.open_terminal(dir.clone(), "claude".to_string(), ctx);
                (None, dir)
            }
        };
        log_event(
            "doubt",
            &pr,
            serde_json::json!({
                "path": doubt.path,
                "lines": { "start": doubt.line_start, "end": doubt.line_end },
            }),
        );
        self.save_doubt(&doubt);
        self.ask.outbox.push(Outgoing {
            doubt: doubt.id.clone(),
            terminal,
            cwd,
            known,
            text: format!("{PASTE_START}{}{PASTE_END}", doubt.message(&pr)),
        });
        let id = doubt.id.clone();
        self.ask.doubts.push(doubt);
        let fresh = terminal.is_none();
        self.ask.last = Some(composer.target);
        self.drain(ctx);
        let toast = if fresh {
            "press Enter in the new tab to start claude; the doubt goes in once it is ready"
        } else if self.ask.queued(&id) {
            "waiting on you: the doubt goes in once the session is at its prompt"
        } else {
            "sent"
        };
        self.show_toast(toast.to_string(), ctx);
    }

    /// A terminal tab in `dir` with `command` typed; the user runs it.
    fn open_terminal(&mut self, dir: PathBuf, command: String, ctx: &mut ViewContext<Self>) {
        ctx.dispatch_typed_action_deferred(WorkspaceAction::AddTerminalTabIn {
            dir,
            input: command,
        });
    }

    fn open_session(&mut self, target: &Target, ctx: &mut ViewContext<Self>) {
        match target {
            Target::Terminal { id, .. } => {
                ctx.dispatch_typed_action_deferred(WorkspaceAction::FocusTerminalViewInWorkspace {
                    terminal_view_id: *id,
                });
            }
            Target::Resume {
                session_id, cwd, ..
            } => self.open_terminal(cwd.clone(), format!("claude --resume {session_id}"), ctx),
            Target::New => {
                if let Some(review) = &self.review {
                    self.open_terminal(review.dir.clone(), "claude".to_string(), ctx);
                }
            }
        }
    }

    /// Hands each waiting doubt to its session once that session is at its prompt.
    fn drain(&mut self, ctx: &mut ViewContext<Self>) {
        if self.ask.outbox.is_empty() {
            return;
        }
        let window = ctx.window_id();
        let live = live_sessions(window, ctx);
        let mut index = 0;
        while index < self.ask.outbox.len() {
            let out = &mut self.ask.outbox[index];
            if out.terminal.is_none() {
                out.terminal = live
                    .iter()
                    .find(|l| !out.known.contains(&l.terminal) && l.cwd.as_ref() == Some(&out.cwd))
                    .map(|l| l.terminal);
                if let Some(id) = out.terminal
                    && let Some(last) = &self.ask.last
                    && !matches!(last, Target::Terminal { .. })
                {
                    let title = last.title(&self.pr);
                    self.ask.last = Some(Target::Terminal { id, title });
                }
            }
            let out = &self.ask.outbox[index];
            let ready = out.terminal.and_then(|id| {
                let session = live.iter().find(|l| l.terminal == id && l.idle)?;
                (!self.ask.pasted.contains(&id)).then_some((id, session.session_id.clone()))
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
            self.ask.pasted.insert(id);
            let out = self.ask.outbox.remove(index);
            if let Some(doubt) = self.ask.doubts.iter_mut().find(|d| d.id == out.doubt) {
                doubt.session_id = session_id.or(doubt.session_id.take());
                let doubt = doubt.clone();
                self.save_doubt(&doubt);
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
                if *is_prompt_submit {
                    self.ask.pasted.remove(terminal_view_id);
                }
                if *status == CLIAgentSessionStatus::Success {
                    self.take_answers(session_context, ctx);
                }
            }
            CLIAgentSessionsModelEvent::Ended {
                terminal_view_id, ..
            } => {
                self.ask.pasted.remove(terminal_view_id);
            }
            CLIAgentSessionsModelEvent::Started { .. }
            | CLIAgentSessionsModelEvent::SessionUpdated { .. } => {}
        }
        self.drain(ctx);
    }

    /// At the end of a turn, reads the session's transcript for the turns that carry a pending
    /// doubt's marker and keeps what the assistant said in them.
    fn take_answers(&mut self, context: &CLIAgentSessionContext, ctx: &mut ViewContext<Self>) {
        let Some(path) = context.transcript_path.clone() else {
            return;
        };
        let pending: Vec<(String, String)> = self
            .ask
            .doubts
            .iter()
            .filter(|d| !d.done && !self.ask.queued(&d.id))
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
                let shown = me
                    .shown
                    .as_ref()
                    .map(|shown| shown.focus.path().to_string());
                for (id, marker) in pending {
                    let Some((answer, _)) = doubts::answer_to(&transcript, &marker) else {
                        continue;
                    };
                    let Some(doubt) = me.ask.doubts.iter_mut().find(|d| d.id == id) else {
                        continue;
                    };
                    doubt.answer = if answer.is_empty() {
                        response.clone()
                    } else {
                        answer
                    };
                    doubt.done = true;
                    doubt.session_id = session_id.clone().or(doubt.session_id.take());
                    doubt.seen = shown.as_deref() == Some(doubt.path.as_str());
                    let doubt = doubt.clone();
                    log_event(
                        "answer",
                        &me.pr,
                        serde_json::json!({ "doubt": doubt.id, "path": doubt.path }),
                    );
                    me.save_doubt(&doubt);
                }
                ctx.notify();
            },
        );
    }

    fn jump_to_doubt(&mut self, id: &str, ctx: &mut ViewContext<Self>) {
        let Some(doubt) = self.ask.doubts.iter_mut().find(|d| d.id == id) else {
            return;
        };
        if !doubt.answer.is_empty() && !doubt.seen {
            doubt.seen = true;
        }
        let doubt = doubt.clone();
        self.save_doubt(&doubt);
        self.ask.open_answers.insert(doubt.id.clone());
        self.ask.jump = Some(doubt.line_start as u32);
        let shown = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.focus.path() == doubt.path);
        if shown && self.load.is_none() {
            self.after_shown(ctx);
        } else {
            self.open_path(doubt.path, ctx);
        }
    }

    /// Runs once the centre shows a file: a pending jump lands, and answers on it count as seen.
    pub(super) fn after_shown(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(shown) = &self.shown else {
            return;
        };
        if let Some(line) = self.ask.jump.take() {
            shown.editor.update(ctx, |editor, ctx| {
                editor.jump_to_line_column(line as usize, None, ctx)
            });
        }
        let path = shown.focus.path().to_string();
        let fresh: Vec<Doubt> = self
            .ask
            .doubts
            .iter_mut()
            .filter(|d| d.path == path && !d.answer.is_empty() && !d.seen)
            .map(|d| {
                d.seen = true;
                d.clone()
            })
            .collect();
        for doubt in &fresh {
            self.save_doubt(doubt);
        }
    }

    // ---- rendering ------------------------------------------------------------------------------

    fn clickable(&self, key: &str, action: AskAction, child: Box<dyn Element>) -> Box<dyn Element> {
        let action = ReviewAction::Ask(action);
        Hoverable::new(self.ask.mouse(key), |_| child)
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
            .finish()
    }

    fn ask_button(
        &self,
        key: &str,
        label: &str,
        action: AskAction,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let fg = appearance.theme().active_ui_text_color().into_solid();
        button(
            text(label.to_string(), FONT_SIZE, fg, appearance),
            false,
            &self.ask.mouse(key),
            ReviewAction::Ask(action),
            appearance,
        )
    }

    /// The Agent button's label, with the count of answers not looked at yet.
    pub(super) fn agent_label(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(text("Agent", FONT_SIZE, fg, appearance));
        let unseen = self.ask.unseen();
        if unseen > 0 {
            row.add_child(gap(6.));
            row.add_child(badge(format!("{unseen} new"), appearance));
        }
        row.finish()
    }

    /// The doubt box, in place of the line bar while a doubt is being written.
    pub(super) fn render_composer(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let composer = self.ask.composer.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let where_ = doubts::place(&composer.path, composer.start, composer.end);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Flex::row()
                    .with_child(text("Your doubt on ", FONT_SIZE, muted, appearance))
                    .with_child(mono(where_, fg, appearance))
                    .with_child(text(
                        ". The file, lines and code go with it.",
                        FONT_SIZE,
                        muted,
                        appearance,
                    ))
                    .finish(),
            );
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
                    .with_child(text("Send to", FONT_SIZE, muted, appearance))
                    .with_child(gap(8.))
                    .with_child(self.ask_button(
                        "pick",
                        &format!("{} ▾", composer.target.title(&self.pr)),
                        AskAction::Pick,
                        app,
                    ))
                    .finish(),
            )
            .with_margin_top(8.)
            .finish(),
        );
        if composer.picking {
            column.add_child(self.render_targets(composer, app));
        }
        if let Some((note, warn)) = note(&composer.target, &self.ask.sessions) {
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
                    .with_child(self.ask_button("cancel", "Cancel", AskAction::Cancel, app))
                    .with_child(gap(6.))
                    .with_child(self.ask_button("send", send, AskAction::Send, app))
                    .finish(),
            )
            .with_margin_top(8.)
            .finish(),
        );
        Some(
            Container::new(column.finish())
                .with_horizontal_padding(12.)
                .with_vertical_padding(8.)
                .with_background(theme.surface_1())
                .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                .finish(),
        )
    }

    /// The Send to choices, grouped by what each session will see when it reads files.
    fn render_targets(&self, composer: &Composer, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let group = |column: &mut Flex, label: &str, options: Vec<(String, Target, bool)>| {
            if options.is_empty() {
                return;
            }
            column.add_child(
                Container::new(text(label.to_string(), SMALL, muted, appearance))
                    .with_margin_top(6.)
                    .finish(),
            );
            for (index, (label, target, disabled)) in options.into_iter().enumerate() {
                let on = target == composer.target;
                let color = if disabled { muted } else { fg };
                let row = Container::new(text(label, FONT_SIZE, color, appearance))
                    .with_horizontal_padding(8.)
                    .with_vertical_padding(3.)
                    .with_background(if on {
                        theme.background()
                    } else {
                        theme.surface_1()
                    })
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .finish();
                if disabled {
                    column.add_child(row);
                } else {
                    let key = format!("target:{}:{index}", column_key(&target));
                    column.add_child(self.clickable(&key, AskAction::Target(target), row));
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
        let open: Vec<(String, Target, bool)> = self
            .ask
            .sessions
            .iter()
            .filter(|s| s.terminal.is_some())
            .map(|s| (s.title.clone(), Target::of(s), false))
            .collect();
        group(&mut column, "Open in coconut", open);
        for (relation, name) in [
            (Relation::ThisPr, "This PR"),
            (Relation::OtherPr, "Other PRs in this repo"),
            (Relation::Clone, "Your clone of this repo"),
        ] {
            let options = self
                .ask
                .sessions
                .iter()
                .filter(|s| s.terminal.is_none() && s.relation == relation)
                .map(|s| (label(s), Target::of(s), s.missing))
                .collect();
            group(&mut column, name, options);
        }
        group(
            &mut column,
            "New",
            vec![(
                "New session in this PR's checkout".to_string(),
                Target::New,
                false,
            )],
        );
        if self.ask.loading {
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

    /// Answers to doubts on the file shown, by line, each collapsible.
    pub(super) fn render_answers(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let shown = self.shown.as_ref()?;
        let path = shown.focus.path();
        let mut here: Vec<&Doubt> = self
            .ask
            .doubts
            .iter()
            .filter(|d| d.path == path && !d.resolved)
            .collect();
        if here.is_empty() {
            return None;
        }
        here.sort_by_key(|d| d.line_end);
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for doubt in here {
            let open = self.ask.open_answers.contains(&doubt.id);
            let mut body = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    Flex::row()
                        .with_child(mono(format!("{} ", doubt.place()), muted, appearance))
                        .with_child(
                            Expanded::new(
                                1.,
                                Text::new(
                                    format!("you: {}", doubt.question),
                                    appearance.ui_font_family(),
                                    SMALL + 1.,
                                )
                                .with_color(muted)
                                .finish(),
                            )
                            .finish(),
                        )
                        .with_child(text(
                            if open { "▾" } else { "▸" },
                            SMALL + 1.,
                            muted,
                            appearance,
                        ))
                        .finish(),
                );
            let answer = if doubt.answer.is_empty() {
                let spinner = if self.ask.queued(&doubt.id) || doubt.done {
                    ""
                } else {
                    "◌ "
                };
                Text::new(
                    format!("{spinner}{}", self.ask.waiting(doubt)),
                    appearance.ui_font_family(),
                    FONT_SIZE,
                )
                .with_color(muted)
                .finish()
            } else {
                let content = if open {
                    doubt.answer.clone()
                } else {
                    doubt.answer.lines().take(3).collect::<Vec<_>>().join("\n")
                };
                Text::new(content, appearance.ui_font_family(), FONT_SIZE)
                    .with_color(fg)
                    .finish()
            };
            body.add_child(Container::new(answer).with_margin_top(4.).finish());
            let card = Container::new(body.finish())
                .with_uniform_padding(8.)
                .with_margin_bottom(6.)
                .with_background(theme.surface_1())
                .with_border(Border::left(3.).with_border_fill(theme.accent()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish();
            column.add_child(self.clickable(
                &format!("answer:{}", doubt.id),
                AskAction::ToggleAnswer(doubt.id.clone()),
                card,
            ));
        }
        Some(
            ConstrainedBox::new(
                Container::new(
                    NewScrollable::vertical(
                        SingleAxisConfig::Clipped {
                            handle: self.ask.answers_scroll.clone(),
                            child: Container::new(column.finish())
                                .with_horizontal_padding(12.)
                                .with_padding_top(6.)
                                .finish(),
                        },
                        theme.nonactive_ui_detail().into(),
                        theme.active_ui_detail().into(),
                        Fill::None,
                    )
                    .with_vertical_scrollbar(ScrollableAppearance::new(ScrollbarWidth::Auto, false))
                    .finish(),
                )
                .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                .finish(),
            )
            .with_max_height(ANSWERS_HEIGHT)
            .finish(),
        )
    }

    /// The Doubts tab: every doubt, latest first.
    pub(super) fn render_doubts(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        if self.ask.doubts.is_empty() {
            return Container::new(text(
                "no doubts yet: click a line, then Ask a doubt",
                FONT_SIZE,
                muted,
                appearance,
            ))
            .with_uniform_padding(12.)
            .finish();
        }
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for doubt in self.ask.doubts.iter().rev() {
            let color = if doubt.resolved { muted } else { fg };
            let check = self.clickable(
                &format!("resolve:{}", doubt.id),
                AskAction::Resolve(doubt.id.clone()),
                text(
                    if doubt.resolved { "☑" } else { "☐" },
                    FONT_SIZE + 1.,
                    fg,
                    appearance,
                ),
            );
            let mut body = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_child(check)
                        .with_child(gap(6.))
                        .with_child(
                            Expanded::new(
                                1.,
                                Clipped::new(mono(doubt.place(), color, appearance)).finish(),
                            )
                            .finish(),
                        )
                        .finish(),
                )
                .with_child(
                    Container::new(
                        Text::new(
                            doubt.question.clone(),
                            appearance.ui_font_family(),
                            FONT_SIZE,
                        )
                        .with_color(color)
                        .finish(),
                    )
                    .with_margin_top(3.)
                    .finish(),
                );
            let answer = if doubt.answer.is_empty() {
                text(self.ask.waiting(doubt), SMALL + 1., muted, appearance)
            } else if self.ask.open_answers.contains(&doubt.id) {
                Text::new(
                    doubt.answer.clone(),
                    appearance.ui_font_family(),
                    SMALL + 1.,
                )
                .with_color(muted)
                .finish()
            } else {
                let first: String = doubt.answer.lines().take(3).collect::<Vec<_>>().join("\n");
                Text::new(first, appearance.ui_font_family(), SMALL + 1.)
                    .with_color(muted)
                    .finish()
            };
            body.add_child(Container::new(answer).with_margin_top(3.).finish());
            let state = if doubt.title.is_empty() {
                self.ask.state(doubt).to_string()
            } else {
                format!("{} · {}", self.ask.state(doubt), doubt.title)
            };
            body.add_child(
                Container::new(text(state, SMALL, muted, appearance))
                    .with_margin_top(3.)
                    .finish(),
            );
            let row = Container::new(body.finish())
                .with_horizontal_padding(12.)
                .with_vertical_padding(8.)
                .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                .finish();
            column.add_child(self.clickable(
                &format!("doubt:{}", doubt.id),
                AskAction::Jump(doubt.id.clone()),
                row,
            ));
        }
        column.finish()
    }

    /// The agent panel: Updates on every doubt, then the sessions to open.
    pub(super) fn render_agent_panel(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        if !self.ask.panel {
            return None;
        }
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let head = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.,
                    Text::new_inline("Agent", appearance.ui_font_family(), FONT_SIZE + 1.)
                        .with_color(fg)
                        .with_style(Properties::default().weight(Weight::Bold))
                        .finish(),
                )
                .finish(),
            )
            .with_child(self.ask_button("close", "⇥", AskAction::Close, app))
            .finish();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(head)
                    .with_horizontal_padding(12.)
                    .with_vertical_padding(8.)
                    .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                    .finish(),
            );
        if !self.ask.doubts.is_empty() {
            column.add_child(self.render_tray(appearance));
        }
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Hoverable::new(self.ask.mouse("new"), |state| {
                    Container::new(
                        Flex::row()
                            .with_main_axis_size(MainAxisSize::Max)
                            .with_child(
                                Expanded::new(
                                    1.,
                                    warpui::elements::Align::new(text(
                                        "new session in the PR checkout",
                                        FONT_SIZE,
                                        fg,
                                        appearance,
                                    ))
                                    .finish(),
                                )
                                .finish(),
                            )
                            .finish(),
                    )
                    .with_vertical_padding(8.)
                    .with_background(theme.surface_1())
                    .with_border(Border::all(1.).with_border_fill(if state.is_hovered() {
                        theme.nonactive_ui_text_color()
                    } else {
                        theme.outline()
                    }))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(|ctx, _, _| {
                    ctx.dispatch_typed_action(ReviewAction::Ask(AskAction::Open(Target::New)))
                })
                .finish(),
            )
            .with_child(
                Container::new(ChildView::new(&self.ask.filter).finish())
                    .with_margin_top(8.)
                    .with_horizontal_padding(10.)
                    .with_vertical_padding(7.)
                    .with_background(theme.background())
                    .with_border(Border::all(1.).with_border_fill(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                    .finish(),
            );
        let filter = self.ask.filter.as_ref(app).buffer_text(app).to_lowercase();
        let visible: Vec<&Session> = self
            .ask
            .sessions
            .iter()
            .filter(|s| {
                filter.is_empty()
                    || format!(
                        "{} {} {}",
                        s.cwd.display(),
                        s.title,
                        s.branch.as_deref().unwrap_or_default()
                    )
                    .to_lowercase()
                    .contains(&filter)
            })
            .collect();
        if self.ask.loading && self.ask.sessions.is_empty() {
            list.add_child(
                Container::new(text("loading sessions…", FONT_SIZE, muted, appearance))
                    .with_vertical_padding(8.)
                    .finish(),
            );
        } else if visible.is_empty() {
            list.add_child(
                Container::new(text("no sessions", FONT_SIZE, muted, appearance))
                    .with_vertical_padding(8.)
                    .finish(),
            );
        }
        for session in visible {
            let mut meta = short_cwd(&session.cwd);
            if let Some(branch) = &session.branch {
                meta.push_str(&format!(" · {branch}"));
            }
            meta.push_str(&format!(
                " · {} · {} KB",
                ago(session.modified),
                session.size / 1024
            ));
            if session.terminal.is_some() {
                meta.push_str(" · open");
            }
            let key = format!(
                "session:{}:{}",
                session.id,
                column_key(&Target::of(session))
            );
            let card = Hoverable::new(self.ask.mouse(&key), |state| {
                Container::new(
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_child(
                            Clipped::new(text(session.title.clone(), FONT_SIZE, fg, appearance))
                                .finish(),
                        )
                        .with_child(
                            Container::new(Clipped::new(mono(meta, muted, appearance)).finish())
                                .with_margin_top(2.)
                                .finish(),
                        )
                        .finish(),
                )
                .with_horizontal_padding(10.)
                .with_vertical_padding(8.)
                .with_background(if state.is_hovered() {
                    theme.background()
                } else {
                    theme.surface_2()
                })
                .with_border(Border::all(1.).with_border_fill(if state.is_hovered() {
                    theme.nonactive_ui_text_color()
                } else {
                    theme.outline()
                }))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                .finish()
            });
            let action = ReviewAction::Ask(AskAction::Open(Target::of(session)));
            list.add_child(
                Container::new(
                    card.with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                        .finish(),
                )
                .with_margin_top(6.)
                .finish(),
            );
        }
        column.add_child(
            Expanded::new(
                1.,
                NewScrollable::vertical(
                    SingleAxisConfig::Clipped {
                        handle: self.ask.panel_scroll.clone(),
                        child: Container::new(list.finish())
                            .with_uniform_padding(10.)
                            .finish(),
                    },
                    theme.nonactive_ui_detail().into(),
                    theme.active_ui_detail().into(),
                    Fill::None,
                )
                .with_vertical_scrollbar(ScrollableAppearance::new(ScrollbarWidth::Auto, false))
                .finish(),
            )
            .finish(),
        );
        Some(
            ConstrainedBox::new(
                Container::new(column.finish())
                    .with_background(theme.surface_2())
                    .with_border(Border::left(1.).with_border_fill(theme.outline()))
                    .finish(),
            )
            .with_width(PANEL_WIDTH)
            .finish(),
        )
    }

    /// Every doubt and where its answer stands; new answers first catch the eye.
    fn render_tray(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let green = theme.ui_green_color();
        let unseen = self.ask.unseen();
        let mut head = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(text("Updates", FONT_SIZE, fg, appearance));
        if unseen > 0 {
            head.add_child(gap(8.));
            head.add_child(badge(format!("{unseen} new"), appearance));
        }
        head.add_child(Expanded::new(1., gap(0.)).finish());
        head.add_child(text(
            if self.ask.tray { "▾" } else { "▸" },
            FONT_SIZE,
            muted,
            appearance,
        ));
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                self.clickable(
                    "tray",
                    AskAction::ToggleTray,
                    Container::new(head.finish())
                        .with_horizontal_padding(12.)
                        .with_vertical_padding(6.)
                        .finish(),
                ),
            );
        if self.ask.tray {
            let mut items = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
            for doubt in self.ask.doubts.iter().rev() {
                let new = !doubt.answer.is_empty() && !doubt.seen;
                let dot = ConstrainedBox::new(
                    Container::new(gap(0.))
                        .with_background(if new { theme.accent() } else { theme.outline() })
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
                        .finish(),
                )
                .with_width(6.)
                .with_height(6.)
                .finish();
                let state = if doubt.title.is_empty() {
                    self.ask.state(doubt).to_string()
                } else {
                    format!("{} · {}", self.ask.state(doubt), doubt.title)
                };
                let answered = !doubt.answer.is_empty() && !doubt.resolved;
                let body = Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_child(mono(
                        doubts::place(
                            &short_path(&doubt.path),
                            doubt.line_start as u32,
                            doubt.line_end as u32,
                        ),
                        if new { fg } else { muted },
                        appearance,
                    ))
                    .with_child(
                        Clipped::new(text(doubt.question.clone(), FONT_SIZE, fg, appearance))
                            .finish(),
                    )
                    .with_child(text(
                        state,
                        SMALL,
                        if answered { green } else { muted },
                        appearance,
                    ))
                    .finish();
                let row = Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_child(Container::new(dot).with_margin_top(5.).finish())
                        .with_child(gap(8.))
                        .with_child(Expanded::new(1., body).finish())
                        .finish(),
                )
                .with_horizontal_padding(12.)
                .with_vertical_padding(5.)
                .finish();
                items.add_child(self.clickable(
                    &format!("tray:{}", doubt.id),
                    AskAction::Jump(doubt.id.clone()),
                    row,
                ));
            }
            column.add_child(
                ConstrainedBox::new(Clipped::new(items.finish()).finish())
                    .with_max_height(240.)
                    .finish(),
            );
        }
        Container::new(column.finish())
            .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
            .finish()
    }
}

fn badge(label: String, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    Container::new(text(
        label,
        SMALL,
        theme.background().into_solid(),
        appearance,
    ))
    .with_horizontal_padding(5.)
    .with_background(theme.accent())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
    .finish()
}

fn column_key(target: &Target) -> String {
    match target {
        Target::Terminal { id, .. } => format!("t{id:?}"),
        Target::Resume { session_id, .. } => format!("r{session_id}"),
        Target::New => "new".to_string(),
    }
}
