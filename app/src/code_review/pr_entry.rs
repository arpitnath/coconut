//! Who a pull request comment goes to: nobody (a note), one Claude session running here (an ask),
//! or every session (the Instruct batch).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use chrono::Utc;
use warp_editor::editor::NavigationKey;
use warpui::elements::{
    Border, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Empty,
    Expanded, Flex, Hoverable, MainAxisSize, MouseStateHandle, ParentElement, Radius, Text,
};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{
    AppContext, Element, Entity, EntityId, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::appearance::Appearance;
use crate::editor::{EditorOptions, EditorView, Event as EditorEvent, TextOptions};
use crate::reviews::PrRef;
use crate::reviews::doubts::{self, Live, Relation, Session};
use crate::terminal::cli_agent_sessions::{CLIAgentSessionStatus, CLIAgentSessionsModel};
use crate::terminal::{CLIAgent, TerminalView};
use crate::ui_components::icon_with_status::{IconWithStatusVariant, render_icon_with_status};

const SMALL: f32 = 11.;

#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Nobody,
    Session {
        terminal: EntityId,
        session_id: Option<String>,
        title: String,
    },
    All,
}

impl Pick {
    pub fn label(&self) -> String {
        match self {
            Pick::Nobody => "nobody".to_string(),
            Pick::Session { title, .. } => title.clone(),
            Pick::All => "all sessions (Instruct)".to_string(),
        }
    }

    fn of(session: &Session) -> Option<Self> {
        Some(Pick::Session {
            terminal: session.terminal?,
            session_id: (!session.id.is_empty()).then(|| session.id.clone()),
            title: session.title.clone(),
        })
    }
}

/// Claude Code sessions in the terminals of every window.
pub(crate) fn live_sessions(app: &AppContext) -> Vec<Live> {
    let model = CLIAgentSessionsModel::as_ref(app);
    app.window_ids()
        .flat_map(|window| {
            app.views_of_type::<TerminalView>(window)
                .unwrap_or_default()
                .into_iter()
                .map(move |view| (window, view))
        })
        .filter_map(|(window, view)| {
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
                window,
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

fn age(session: &Session) -> String {
    let Some(at) = session.modified else {
        return String::new();
    };
    let minutes = (Utc::now() - at).num_minutes().max(0);
    match minutes {
        0 => "now".to_string(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EntryTargetAction {
    Toggle,
    Choose(usize),
    Clear,
}

pub enum EntryTargetEvent {
    Closed,
}

pub struct EntryTarget {
    pr: PrRef,
    /// The comment editor whose box this row sits in.
    owner: Option<EntityId>,
    anchor: u32,
    /// 1-indexed, inclusive.
    range: (u32, u32),
    pick: Pick,
    sessions: Vec<Session>,
    open: bool,
    query: ViewHandle<EditorView>,
    highlighted: usize,
    mice: RefCell<HashMap<String, MouseStateHandle>>,
}

impl EntryTarget {
    pub fn new(pr: PrRef, ctx: &mut ViewContext<Self>) -> Self {
        let query = ctx.add_typed_action_view(|ctx| {
            let appearance = Appearance::as_ref(ctx);
            let mut editor = EditorView::new(
                EditorOptions {
                    text: TextOptions::ui_text(Some(appearance.ui_font_size()), appearance),
                    ..Default::default()
                },
                ctx,
            );
            editor.set_placeholder_text("session name or folder", ctx);
            editor
        });
        ctx.subscribe_to_view(&query, |me, _, event, ctx| match event {
            EditorEvent::Edited(_) => {
                me.highlighted = 0;
                ctx.notify();
            }
            EditorEvent::Enter => me.choose(me.highlighted, ctx),
            EditorEvent::Escape => me.close(ctx),
            EditorEvent::Navigate(NavigationKey::Up) => {
                me.highlighted = me.highlighted.saturating_sub(1);
                ctx.notify();
            }
            EditorEvent::Navigate(NavigationKey::Down) => {
                let last = me.options(ctx).len().saturating_sub(1);
                me.highlighted = (me.highlighted + 1).min(last);
                ctx.notify();
            }
            _ => {}
        });
        Self {
            pr,
            owner: None,
            anchor: 0,
            range: (0, 0),
            pick: Pick::Nobody,
            sessions: Vec::new(),
            open: false,
            query,
            highlighted: 0,
            mice: Default::default(),
        }
    }

    pub fn owner(&self) -> Option<EntityId> {
        self.owner
    }

    pub fn pick(&self) -> &Pick {
        &self.pick
    }

    pub fn range(&self) -> (u32, u32) {
        self.range
    }

    /// A fresh box on `line` (1-indexed) of `owner`'s file.
    pub fn attach(&mut self, owner: EntityId, line: u32, ctx: &mut ViewContext<Self>) {
        self.owner = Some(owner);
        self.anchor = line;
        self.range = (line, line);
        self.pick = Pick::Nobody;
        self.open = false;
        ctx.notify();
    }

    pub fn extend(&mut self, line: u32, ctx: &mut ViewContext<Self>) {
        self.range = (self.anchor.min(line), self.anchor.max(line));
        ctx.notify();
    }

    pub fn detach(&mut self, ctx: &mut ViewContext<Self>) {
        self.owner = None;
        self.open = false;
        ctx.notify();
    }

    pub fn open(&mut self, ctx: &mut ViewContext<Self>) {
        let checkout = self.pr.checkout_dir().unwrap_or_default();
        let live = live_sessions(ctx);
        let elsewhere: HashSet<EntityId> = live
            .iter()
            .filter(|live| live.window != ctx.window_id())
            .map(|live| live.terminal)
            .collect();
        let mut sessions = doubts::sessions(live, Vec::new(), &checkout, &self.pr);
        for session in &mut sessions {
            if session.terminal.is_some_and(|id| elsewhere.contains(&id)) {
                session.title.push_str(" · other window");
            }
        }
        sessions.sort_by_key(|session| session.relation != Relation::ThisPr);
        self.sessions = sessions;
        self.open = true;
        self.highlighted = 0;
        self.query.update(ctx, |query, ctx| {
            query.clear_buffer_and_reset_undo_stack(ctx)
        });
        ctx.focus(&self.query);
        ctx.notify();
    }

    fn close(&mut self, ctx: &mut ViewContext<Self>) {
        self.open = false;
        ctx.emit(EntryTargetEvent::Closed);
        ctx.notify();
    }

    fn choose(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        if let Some((pick, _)) = self.options(ctx).into_iter().nth(index) {
            self.pick = pick;
        }
        self.close(ctx);
    }

    /// The sessions matching the filter, this PR's checkout first, then every session.
    fn options(&self, app: &AppContext) -> Vec<(Pick, Option<&Session>)> {
        let query = self
            .query
            .as_ref(app)
            .buffer_text(app)
            .trim()
            .to_lowercase();
        let matches = |text: &str| text.to_lowercase().contains(&query);
        let mut options: Vec<(Pick, Option<&Session>)> = self
            .sessions
            .iter()
            .filter(|s| matches(&s.title) || matches(&s.cwd.to_string_lossy()))
            .filter_map(|s| Some((Pick::of(s)?, Some(s))))
            .collect();
        if matches(&Pick::All.label()) {
            options.push((Pick::All, None));
        }
        options
    }

    fn mouse(&self, key: &str) -> MouseStateHandle {
        self.mice
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    fn button(
        &self,
        key: &str,
        child: Box<dyn Element>,
        action: EntryTargetAction,
        highlighted: bool,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let hover = appearance.theme().surface_2();
        Hoverable::new(self.mouse(key), move |state| {
            let mut container = Container::new(child)
                .with_horizontal_padding(6.)
                .with_vertical_padding(3.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if highlighted || state.is_hovered() {
                container = container.with_background(hover);
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
    }

    fn render_options(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let size = appearance.ui_font_size();
        let home = dirs::home_dir().map(|home| home.to_string_lossy().into_owned());
        let label = |content: String, color| {
            Text::new(content, appearance.ui_font_family(), size)
                .with_color(color)
                .soft_wrap(false)
                .with_clip(ClipConfig::end())
                .finish()
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(ChildView::new(&self.query).finish())
                    .with_uniform_padding(4.)
                    .with_margin_bottom(4.)
                    .with_border(Border::all(1.).with_border_fill(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .finish(),
            );
        let mut group = None;
        let options = self.options(app);
        if options.is_empty() {
            column.add_child(label(
                "no Claude session is running".to_string(),
                muted,
            ));
        }
        for (index, (pick, session)) in options.into_iter().enumerate() {
            let heading = match session {
                Some(s) if s.relation == Relation::ThisPr => "This PR's checkout",
                Some(_) => "Other sessions here",
                None => "Everyone",
            };
            if group != Some(heading) {
                group = Some(heading);
                column.add_child(
                    Container::new(label(heading.to_string(), muted))
                        .with_margin_top(4.)
                        .finish(),
                );
            }
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.);
            let body = match session {
                Some(s) => {
                    row.add_child(
                        ConstrainedBox::new(render_icon_with_status(
                            IconWithStatusVariant::CLIAgent {
                                agent: CLIAgent::Claude,
                                status: None,
                                is_ambient: false,
                            },
                            16.,
                            0.,
                            theme,
                            theme.background(),
                        ))
                        .with_width(16.)
                        .with_height(16.)
                        .finish(),
                    );
                    row.add_child(label(s.title.clone(), fg));
                    let dir = s.cwd.to_string_lossy();
                    let dir = warp_util::path::user_friendly_path(&dir, home.as_deref());
                    format!("{dir} · {}", age(s))
                }
                None => {
                    row.add_child(label(pick.label(), fg));
                    "the Instruct batch".to_string()
                }
            };
            row.add_child(Expanded::new(1., label(body, muted)).finish());
            column.add_child(self.button(
                &format!("option:{index}"),
                row.finish(),
                EntryTargetAction::Choose(index),
                index == self.highlighted,
                appearance,
            ));
        }
        Container::new(
            ConstrainedBox::new(column.finish())
                .with_max_height(240.)
                .finish(),
        )
        .with_margin_top(4.)
        .with_uniform_padding(6.)
        .with_background(theme.surface_1())
        .with_border(Border::all(1.).with_border_fill(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish()
    }
}

impl Entity for EntryTarget {
    type Event = EntryTargetEvent;
}

impl View for EntryTarget {
    fn ui_name() -> &'static str {
        "PrEntryTarget"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let fg = theme.active_ui_text_color().into_solid();
        let muted = theme.nonactive_ui_text_color().into_solid();
        let text = |content: String, size: f32, color| {
            Text::new(content, appearance.ui_font_family(), size)
                .with_color(color)
                .soft_wrap(false)
                .finish()
        };
        let size = appearance.ui_font_size();
        let chip = match &self.pick {
            Pick::Nobody => format!("{} ▾", self.pick.label()),
            Pick::Session { .. } | Pick::All => format!("@{} ▾", self.pick.label()),
        };
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.)
            .with_child(text("to".to_string(), size, muted))
            .with_child(self.button(
                "chip",
                text(chip, size, fg),
                EntryTargetAction::Toggle,
                self.pick != Pick::Nobody,
                appearance,
            ));
        if self.pick != Pick::Nobody {
            row.add_child(self.button(
                "clear",
                text("×".to_string(), size, muted),
                EntryTargetAction::Clear,
                false,
                appearance,
            ));
        }
        let (start, end) = self.range;
        let lines = if start == end {
            format!("L{start}")
        } else {
            format!("L{start}–L{end}")
        };
        row.add_child(Expanded::new(1., Empty::new().finish()).finish());
        row.add_child(text(lines, SMALL + 1., muted));
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(row.finish());
        if self.open {
            column.add_child(self.render_options(appearance, app));
        }
        Container::new(column.finish())
            .with_padding_top(6.)
            .with_horizontal_padding(12.)
            .finish()
    }
}

impl TypedActionView for EntryTarget {
    type Action = EntryTargetAction;

    fn handle_action(&mut self, action: &EntryTargetAction, ctx: &mut ViewContext<Self>) {
        match action {
            EntryTargetAction::Toggle if self.open => self.close(ctx),
            EntryTargetAction::Toggle => self.open(ctx),
            EntryTargetAction::Choose(index) => self.choose(*index, ctx),
            EntryTargetAction::Clear => {
                self.pick = Pick::Nobody;
                ctx.notify();
            }
        }
    }
}
