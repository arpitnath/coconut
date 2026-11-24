use std::path::PathBuf;

use warpui::platform::FilePickerConfiguration;
use warpui::{AppContext, EntityId, SingletonEntity, ViewContext, ViewHandle};

use super::left_panel::LeftPanelAction;
use super::{CodeReviewPaneContext, RightPanelUpdateParams, Workspace};
use crate::code::buffer_location::LocalOrRemotePath;
use crate::code::git_stage::current_branch;
use crate::code::session_names::display_name;
use crate::code::view::CodeView;
use crate::code_review::telemetry_event::CodeReviewPaneEntrypoint;
use crate::menu::{MenuItem, MenuItemFields, SubMenu};
use crate::pane_group::{CodePane, PaneGroup};
use crate::projects::{
    ConfirmDialog, ConfirmDialogEvent, ProjectConfig, ProjectId, ProjectsModel, root_for_path,
};
use crate::reviews::PrRef;
use crate::search::files::search_item::root_label;
use crate::settings::CodeSettings;
use crate::tab::{FileOpenRoute, PlusAction, ViewKeyRoute, ViewKind, route_focus_view};
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::{CLIAgentSessionsModel, CLIAgentSessionsModelEvent};
use crate::view_components::DismissibleToast;
use crate::workspace::WorkspaceAction;
use crate::workspace::tab_group::TabGroupId;
use crate::workspace::toast_stack::ToastStack;

/// An agent session whose cwd an Editor view's tree follows in place of a project root.
pub(super) struct AgentFollow {
    terminal_view_id: EntityId,
    path: PathBuf,
    label: String,
}

impl Workspace {
    /// Activates the group's view of `kind`, creating it when the group has none. Terminal views
    /// prefer the most recently used one; a pull request review's terminal is its Review view.
    pub fn open_view_in_group(
        &mut self,
        group_id: TabGroupId,
        kind: ViewKind,
        ctx: &mut ViewContext<Self>,
    ) {
        if !self.tab_groups.contains_key(&group_id) {
            return;
        }
        let reads_pr = self
            .group_project(group_id, ctx)
            .is_some_and(|(_, config)| config.is_review());
        let kind = match kind {
            ViewKind::Terminal if reads_pr => ViewKind::Review,
            ViewKind::Editor | ViewKind::Terminal | ViewKind::Review => kind,
        };
        if let Some(index) = self.view_index_in_group(group_id, kind) {
            self.activate_tab(index, ctx);
            return;
        }
        match kind {
            ViewKind::Editor => self.add_editor_view(group_id, ctx),
            ViewKind::Terminal => {
                self.new_tab_in_group(group_id, ctx);
                self.close_left_panel_of_active_tab(ctx);
            }
            ViewKind::Review if self.add_pr_review_view(group_id, ctx) => {}
            ViewKind::Review => {
                let root = self.project_root_for_group(group_id, ctx);
                self.add_review_tab(group_id, root, false, ctx);
            }
        }
    }

    /// A terminal tab in `root` with the review panel open on it; `maximized` makes the panel
    /// the whole view.
    fn add_review_tab(
        &mut self,
        group_id: TabGroupId,
        root: Option<PathBuf>,
        maximized: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.next_tab_directory = root.clone();
        self.new_tab_in_group(group_id, ctx);
        self.next_tab_directory = None;
        self.close_left_panel_of_active_tab(ctx);
        let index = self.active_tab_index;
        self.tabs[index].kind = ViewKind::Review;
        let pane_group = self.tabs[index].pane_group.clone();
        if maximized {
            pane_group.update(ctx, |pane_group, _| {
                pane_group.is_right_panel_maximized = true
            });
        }
        if !pane_group.as_ref(ctx).right_panel_open {
            match root {
                Some(root) => self.open_review_panel_at(&pane_group, root, ctx),
                None => self.toggle_right_panel(&pane_group, ctx),
            }
        }
    }

    /// Opens the review of the pull request the group's project reads, checking it out first when
    /// its checkout is gone; false when the project reads none.
    fn add_pr_review_view(&mut self, group_id: TabGroupId, ctx: &mut ViewContext<Self>) -> bool {
        let Some((_, config)) = self.group_project(group_id, ctx) else {
            return false;
        };
        let Some((pr, dir)) = config
            .review
            .as_ref()
            .and_then(|review| review.pr.as_deref())
            .and_then(PrRef::parse)
            .and_then(|pr| Some((pr.clone(), pr.checkout_dir()?)))
        else {
            return false;
        };
        if dir.join(".git").exists() {
            self.add_review_tab(group_id, Some(dir), true, ctx);
            return true;
        }
        let window_id = ctx.window_id();
        // Stays up for the whole first checkout, which clones the repository and can take minutes.
        let progress_id = format!("pr-checkout-{}", pr.project_id().as_str());
        ToastStack::handle(ctx).update(ctx, |stack, ctx| {
            let toast = DismissibleToast::default(format!(
                "Opening {}/{} #{}: cloning the repository, this can take a minute…",
                pr.owner, pr.repo, pr.number
            ))
            .with_object_id(progress_id.clone());
            stack.add_persistent_toast(toast, window_id, ctx);
        });
        let open = crate::reviews::open_for(pr, ctx);
        ctx.spawn(open, move |me, result, ctx| {
            ToastStack::handle(ctx).update(ctx, |stack, ctx| {
                stack.remove_toast_by_identifier(progress_id, window_id, ctx);
            });
            match result {
                Ok(_) => match me.view_index_in_group(group_id, ViewKind::Review) {
                    Some(index) => me.activate_tab(index, ctx),
                    None => me.add_review_tab(group_id, Some(dir), true, ctx),
                },
                Err(err) => ToastStack::handle(ctx).update(ctx, |stack, ctx| {
                    let toast = DismissibleToast::error(format!("{err:#}"));
                    stack.add_ephemeral_toast(toast, window_id, ctx);
                }),
            }
        });
        true
    }

    pub(super) fn is_review_group(&self, group_id: TabGroupId, app: &AppContext) -> bool {
        self.tab_groups
            .get(&group_id)
            .and_then(|group| group.project.as_ref())
            .and_then(|project| ProjectsModel::as_ref(app).get(project))
            .is_some_and(|config| config.is_review())
    }

    /// After a restart, rebuilds each review group as its one Review tab on the checkout, checking
    /// the pull request out again when its checkout was swept; extra tabs saved with the group go.
    pub(super) fn restore_review_groups(&mut self, ctx: &mut ViewContext<Self>) {
        let groups: Vec<(TabGroupId, PrRef, PathBuf)> = self
            .tab_groups
            .keys()
            .filter_map(|group_id| {
                let (_, config) = self.group_project(*group_id, ctx)?;
                let pr = PrRef::parse(config.review.as_ref()?.pr.as_deref()?)?;
                let dir = pr.checkout_dir()?;
                Some((*group_id, pr, dir))
            })
            .collect();
        for (group_id, pr, dir) in groups {
            let old: Vec<EntityId> = self
                .group_views(group_id)
                .into_iter()
                .map(|(index, _)| self.tabs[index].pane_group.id())
                .collect();
            if dir.join(".git").exists() {
                self.replace_review_group_tabs(group_id, dir, &old, ctx);
                continue;
            }
            let open = crate::reviews::open_for(pr, ctx);
            ctx.spawn(open, move |me, result, ctx| match result {
                Ok(_) => me.replace_review_group_tabs(group_id, dir, &old, ctx),
                Err(err) => log::warn!("Failed to check out {}: {err:#}", dir.display()),
            });
        }
    }

    /// Adds the group's Review tab, closes the tabs in `old` and keeps the tab that was active.
    fn replace_review_group_tabs(
        &mut self,
        group_id: TabGroupId,
        dir: PathBuf,
        old: &[EntityId],
        ctx: &mut ViewContext<Self>,
    ) {
        if !self.tab_groups.contains_key(&group_id) {
            return;
        }
        let active = self
            .tabs
            .get(self.active_tab_index)
            .map(|tab| tab.pane_group.id())
            .filter(|id| !old.contains(id));
        self.add_review_tab(group_id, Some(dir), true, ctx);
        let stale: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| old.contains(&tab.pane_group.id()))
            .map(|(index, _)| index)
            .collect();
        self.close_tabs(stale.into_iter(), true, false, ctx);
        if let Some(index) =
            active.and_then(|id| self.tabs.iter().position(|tab| tab.pane_group.id() == id))
        {
            self.activate_tab_internal(index, ctx);
        }
    }

    /// Opens the review panel on the repo at `root`, without waiting for the shell to report it.
    pub(super) fn open_review_panel_at(
        &mut self,
        pane_group: &ViewHandle<PaneGroup>,
        root: PathBuf,
        ctx: &mut ViewContext<Self>,
    ) {
        let repo_path = LocalOrRemotePath::Local(root);
        let diff_state_model = self.working_directories_model.update(ctx, |model, ctx| {
            model.get_or_create_diff_state_model(repo_path.clone(), None, ctx)
        });
        let Some(diff_state_model) = diff_state_model else {
            self.toggle_right_panel(pane_group, ctx);
            return;
        };
        let context = CodeReviewPaneContext {
            repo_path: Some(repo_path),
            diff_state_model,
        };
        self.update_right_panel_open_state(
            RightPanelUpdateParams {
                pane_group,
                target_open_state: true,
                entrypoint: Some(CodeReviewPaneEntrypoint::RightPanel),
                cli_agent: None,
                review_pane_context: Some(&context),
            },
            ctx,
        );
    }

    /// A new Terminal or Review view starts without the file tree, whatever the previous tab showed.
    fn close_left_panel_of_active_tab(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab_index) else {
            return;
        };
        let pane_group = tab.pane_group.clone();
        pane_group.update(ctx, |pane_group, ctx| {
            pane_group.set_left_panel_open(false, ctx)
        });
        ctx.notify();
    }

    fn group_views(&self, group_id: TabGroupId) -> Vec<(usize, ViewKind)> {
        self.tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.group_id == Some(group_id))
            .map(|(index, tab)| (index, tab.kind))
            .collect()
    }

    pub(super) fn view_index_in_group(
        &self,
        group_id: TabGroupId,
        kind: ViewKind,
    ) -> Option<usize> {
        let candidates: Vec<usize> = self
            .group_views(group_id)
            .into_iter()
            .filter(|(_, view_kind)| *view_kind == kind)
            .map(|(index, _)| index)
            .collect();
        self.tab_mru_order
            .iter()
            .find_map(|pane_group_id| {
                candidates
                    .iter()
                    .copied()
                    .find(|index| self.tabs[*index].pane_group.id() == *pane_group_id)
            })
            .or_else(|| candidates.first().copied())
    }

    /// The primary root of the project the group is bound to.
    /// The primary root of the project the pane group's tab belongs to, if any.
    pub(super) fn project_root_for_pane_group(
        &self,
        pane_group: &ViewHandle<PaneGroup>,
        ctx: &ViewContext<Self>,
    ) -> Option<PathBuf> {
        let group_id = self
            .tabs
            .iter()
            .find(|tab| tab.pane_group.id() == pane_group.id())?
            .group_id?;
        self.project_root_for_group(group_id, ctx)
    }

    fn project_root_for_group(
        &self,
        group_id: TabGroupId,
        ctx: &ViewContext<Self>,
    ) -> Option<PathBuf> {
        self.group_project(group_id, ctx)
            .and_then(|(_, config)| Some(config.primary_root()?.to_path_buf()))
    }

    /// Every root of the project the group is bound to, primary first.
    pub(super) fn project_roots_for_group(
        &self,
        group_id: TabGroupId,
        ctx: &ViewContext<Self>,
    ) -> Option<Vec<PathBuf>> {
        self.group_project(group_id, ctx)
            .map(|(_, config)| config.canonical_roots().to_vec())
            .filter(|roots| !roots.is_empty())
    }

    fn editor_roots_for_group(
        &self,
        group_id: TabGroupId,
        ctx: &ViewContext<Self>,
    ) -> Vec<PathBuf> {
        if let Some(roots) = self.project_roots_for_group(group_id, ctx) {
            return roots;
        }
        let active = self
            .tabs
            .get(self.active_tab_index)
            .filter(|tab| tab.group_id == Some(group_id));
        active
            .into_iter()
            .chain(
                self.tabs
                    .iter()
                    .filter(|tab| tab.group_id == Some(group_id)),
            )
            .find_map(|tab| tab.pane_group.as_ref(ctx).active_session_path(ctx))
            .or_else(dirs::home_dir)
            .into_iter()
            .collect()
    }

    fn add_editor_view(&mut self, group_id: TabGroupId, ctx: &mut ViewContext<Self>) {
        let roots = self.editor_roots_for_group(group_id, ctx);
        let default_directory = roots.first().cloned();
        let code_view =
            ctx.add_typed_action_view(|ctx| CodeView::new_empty(default_directory, ctx));
        let pane = CodePane::from_view(code_view, ctx);
        let index = self.index_after_group(group_id).unwrap_or(self.tabs.len());
        self.add_tab_from_existing_pane(Box::new(pane), index, Some(group_id), ctx);
        self.apply_view_kind(self.active_tab_index, ViewKind::Editor, roots, ctx);
        self.open_left_panel_view(&LeftPanelAction::ProjectExplorer, ctx);
    }

    /// Sets a tab's kind and the matching pane group lock, refreshing the file tree roots. An
    /// Editor view without roots falls back to the home directory.
    pub(super) fn apply_view_kind(
        &mut self,
        index: usize,
        kind: ViewKind,
        roots: Vec<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        tab.kind = kind;
        let editor_roots = match kind {
            ViewKind::Editor if roots.is_empty() => dirs::home_dir().into_iter().collect(),
            ViewKind::Editor => roots,
            ViewKind::Terminal | ViewKind::Review => Vec::new(),
        };
        let pane_group = tab.pane_group.clone();
        pane_group.update(ctx, |pane_group, _| pane_group.editor_roots = editor_roots);
        if index == self.active_tab_index {
            let working_directories_model = self.working_directories_model.clone();
            self.left_panel_view.update(ctx, |left_panel, ctx| {
                left_panel.set_active_pane_group(pane_group, &working_directories_model, ctx);
            });
        }
    }

    pub(super) fn active_file_open_route(&self) -> FileOpenRoute {
        self.tabs
            .get(self.active_tab_index)
            .map_or(FileOpenRoute::Default, |tab| {
                tab.kind.file_open_route(tab.group_id.is_some())
            })
    }

    /// Activates the Editor view a file open should land in. Returns true when the active tab is
    /// then an Editor view.
    pub(super) fn prepare_editor_view_for_file_open(
        &mut self,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        match self.active_file_open_route() {
            FileOpenRoute::Default => false,
            FileOpenRoute::ThisTab => true,
            FileOpenRoute::GroupEditor => {
                let Some(group_id) = self.tabs[self.active_tab_index].group_id else {
                    return false;
                };
                self.open_view_in_group(group_id, ViewKind::Editor, ctx);
                self.tabs[self.active_tab_index].kind == ViewKind::Editor
            }
        }
    }

    /// Runs the new-tab action for the active tab's kind. Returns false when Warp's default
    /// new-tab behaviour applies.
    pub(super) fn handle_plus_for_active_view(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let Some(tab) = self.tabs.get(self.active_tab_index) else {
            return false;
        };
        match tab.kind.plus_action() {
            PlusAction::NewTab => false,
            PlusAction::NewEditorTab => {
                let code_view = tab
                    .pane_group
                    .as_ref(ctx)
                    .code_panes(ctx)
                    .next()
                    .map(|(_, view)| view);
                if let Some(code_view) = code_view {
                    code_view.update(ctx, |code_view, ctx| {
                        code_view.open_or_focus_existing(None, None, ctx);
                    });
                }
                true
            }
        }
    }

    pub(super) fn toggle_editor_terminal(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab_index) else {
            return;
        };
        let Some(group_id) = tab.group_id else {
            return;
        };
        let target = match tab.kind {
            ViewKind::Editor => ViewKind::Terminal,
            ViewKind::Terminal | ViewKind::Review => ViewKind::Editor,
        };
        self.open_view_in_group(group_id, target, ctx);
    }

    pub(super) fn focus_view(&mut self, n: usize, ctx: &mut ViewContext<Self>) {
        let members = self
            .tabs
            .get(self.active_tab_index)
            .and_then(|tab| tab.group_id)
            .map(|group_id| self.group_views(group_id));
        match route_focus_view(n, members.as_deref()) {
            ViewKeyRoute::Tab(index) => self.activate_tab(index, ctx),
            ViewKeyRoute::TabNumber(n) => self.activate_tab(n.saturating_sub(1), ctx),
            ViewKeyRoute::None => {}
        }
    }

    pub(super) fn toggle_scratch_drawer(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab_index) else {
            return;
        };
        if tab.kind != ViewKind::Editor {
            return;
        }
        let project = tab
            .group_id
            .and_then(|group_id| self.group_project(group_id, ctx));
        let directory = project
            .as_ref()
            .and_then(|(_, config)| Some(config.primary_root()?.to_path_buf()));
        let env_vars = project
            .map(|(slug, config)| config.terminal_env(&slug))
            .unwrap_or_default();
        tab.pane_group.clone().update(ctx, |pane_group, ctx| {
            pane_group.toggle_scratch_drawer(directory, env_vars, ctx);
        });
    }

    /// Re-roots every Editor view of the project's groups at the project's current roots, with
    /// the root holding a followed agent worktree swapped for that worktree.
    pub(super) fn refresh_project_editor_roots(
        &mut self,
        id: &ProjectId,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(mut roots) = ProjectsModel::as_ref(ctx)
            .get(id)
            .map(|config| config.canonical_roots().to_vec())
            .filter(|roots| !roots.is_empty())
        else {
            return;
        };
        let follow = self.agent_follow.get(id);
        if let Some(follow) = follow
            && let Some(index) = root_for_path(&roots, &follow.path)
        {
            roots[index] = follow.path.clone();
        }
        let label = follow.map(|follow| follow.label.clone());
        let indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| {
                tab.kind == ViewKind::Editor
                    && tab
                        .group_id
                        .and_then(|group_id| self.tab_groups.get(&group_id))
                        .is_some_and(|group| group.project.as_ref() == Some(id))
            })
            .map(|(index, _)| index)
            .collect();
        for index in indices {
            let pane_group = self.tabs[index].pane_group.clone();
            let group = pane_group.as_ref(ctx);
            if group.editor_roots == roots && group.editor_follow_label == label {
                continue;
            }
            pane_group.update(ctx, |group, _| group.editor_follow_label = label.clone());
            self.apply_view_kind(index, ViewKind::Editor, roots.clone(), ctx);
        }
    }

    /// Follows a Claude session into a worktree or folder below one of its project's roots, and
    /// back when it leaves or ends.
    pub(super) fn update_agent_follow(
        &mut self,
        event: &CLIAgentSessionsModelEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        let terminal_view_id = event.terminal_view_id();
        let target = match event {
            CLIAgentSessionsModelEvent::Ended { .. } => {
                self.agent_follow_dismissed.remove(&terminal_view_id);
                None
            }
            CLIAgentSessionsModelEvent::Started { .. }
            | CLIAgentSessionsModelEvent::StatusChanged { .. }
            | CLIAgentSessionsModelEvent::SessionUpdated { .. } => {
                self.agent_follow_target(terminal_view_id, ctx)
            }
        };
        let current = self
            .agent_follow
            .iter()
            .find(|(_, follow)| follow.terminal_view_id == terminal_view_id)
            .map(|(id, follow)| (id.clone(), follow.path.clone()));
        let wanted = target
            .as_ref()
            .map(|(id, path, _)| (id.clone(), path.clone()));
        if current == wanted {
            return;
        }
        if let Some((id, _)) = current {
            self.agent_follow.remove(&id);
            self.refresh_project_editor_roots(&id, ctx);
        }
        let Some((id, path, name)) = target else {
            return;
        };
        self.agent_follow.insert(
            id.clone(),
            AgentFollow {
                terminal_view_id,
                path: path.clone(),
                label: format!("following {name}"),
            },
        );
        self.refresh_project_editor_roots(&id, ctx);
        ctx.spawn(
            async move {
                let branch = current_branch(&path).await.ok();
                (path, branch)
            },
            move |me, (path, branch), ctx| {
                let Some(branch) = branch else {
                    return;
                };
                let Some(follow) = me
                    .agent_follow
                    .get_mut(&id)
                    .filter(|follow| follow.path == path)
                else {
                    return;
                };
                follow.label = format!("following {name} · {branch}");
                me.refresh_project_editor_roots(&id, ctx);
            },
        );
    }

    /// The open project whose roots strictly contain the session's cwd, with that cwd and the
    /// session's display name.
    fn agent_follow_target(
        &self,
        terminal_view_id: EntityId,
        ctx: &ViewContext<Self>,
    ) -> Option<(ProjectId, PathBuf, String)> {
        if !*CodeSettings::as_ref(ctx).follow_agent_worktree
            || self.agent_follow_dismissed.contains(&terminal_view_id)
        {
            return None;
        }
        let session = CLIAgentSessionsModel::as_ref(ctx).session(terminal_view_id)?;
        if session.agent != CLIAgent::Claude || session.is_remote() {
            return None;
        }
        let cwd = dunce::canonicalize(session.session_context.cwd.as_deref()?).ok()?;
        let projects = ProjectsModel::as_ref(ctx);
        let id = self
            .tab_groups
            .values()
            .filter_map(|group| group.project.as_ref())
            .find(|id| {
                projects.get(id).is_some_and(|config| {
                    config
                        .canonical_roots()
                        .iter()
                        .any(|root| cwd != *root && cwd.starts_with(root))
                })
            })?
            .clone();
        let name = match &session.session_context.session_id {
            Some(session_id) => display_name(session_id, session.agent.command_prefix()),
            None => session.agent.display_name().to_owned(),
        };
        Some((id, cwd, name))
    }

    pub(super) fn stop_following_agent_worktree(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(id) = self
            .tabs
            .get(self.active_tab_index)
            .and_then(|tab| self.tab_groups.get(&tab.group_id?)?.project.clone())
        else {
            return;
        };
        let Some(follow) = self.agent_follow.remove(&id) else {
            return;
        };
        self.agent_follow_dismissed.insert(follow.terminal_view_id);
        self.refresh_project_editor_roots(&id, ctx);
    }

    pub(super) fn stop_all_agent_follows(&mut self, ctx: &mut ViewContext<Self>) {
        let ids: Vec<ProjectId> = self.agent_follow.drain().map(|(id, _)| id).collect();
        for id in ids {
            self.refresh_project_editor_roots(&id, ctx);
        }
    }

    /// Roots of the project the active tab's group is bound to, primary first; empty outside a
    /// project.
    pub fn active_project_roots(&self, app: &AppContext) -> Vec<PathBuf> {
        self.tabs
            .get(self.active_tab_index)
            .and_then(|tab| self.tab_groups.get(&tab.group_id?)?.project.as_ref())
            .and_then(|project| ProjectsModel::as_ref(app).get(project))
            .map(|config| config.canonical_roots().to_vec())
            .unwrap_or_default()
    }

    /// `path` in the canonical form of the active Editor view root containing it, so the file
    /// tree reveals it under that root; unchanged outside every root.
    pub(super) fn path_under_editor_root(&self, path: PathBuf, ctx: &ViewContext<Self>) -> PathBuf {
        let Some(tab) = self.tabs.get(self.active_tab_index) else {
            return path;
        };
        let roots = &tab.pane_group.as_ref(ctx).editor_roots;
        if root_for_path(roots, &path).is_none() {
            return path;
        }
        dunce::canonicalize(&path).unwrap_or(path)
    }

    /// "Add root…", "Remove root ▸" and "Make primary ▸" for a project group's header menu.
    pub(super) fn project_root_menu_items(
        &self,
        group_id: TabGroupId,
        ctx: &ViewContext<Self>,
    ) -> Vec<MenuItem<WorkspaceAction>> {
        let Some(id) = self
            .tab_groups
            .get(&group_id)
            .and_then(|group| group.project.clone())
        else {
            return Vec::new();
        };
        let Some(config) = ProjectsModel::as_ref(ctx).get(&id) else {
            return Vec::new();
        };
        let mut items = vec![
            MenuItemFields::new("Add root…")
                .with_on_select_action(WorkspaceAction::AddProjectRoot(id.clone()))
                .into_item(),
        ];
        let others = config.roots.iter().skip(1);
        if config.roots.len() > 1 {
            let submenu = |label: &str, action: fn(ProjectId, PathBuf) -> WorkspaceAction| {
                MenuItem::Submenu {
                    fields: MenuItemFields::new(label),
                    menu: SubMenu::new(
                        others
                            .clone()
                            .map(|root| {
                                MenuItemFields::new(root_label(root))
                                    .with_on_select_action(action(id.clone(), root.clone()))
                                    .into_item()
                            })
                            .collect(),
                    ),
                }
            };
            items.push(submenu("Remove root", WorkspaceAction::RemoveProjectRoot));
            items.push(submenu(
                "Make primary",
                WorkspaceAction::MakeProjectRootPrimary,
            ));
        }
        items
    }

    pub(super) fn build_remove_project_root_dialog(
        ctx: &mut ViewContext<Self>,
    ) -> ViewHandle<ConfirmDialog> {
        let dialog = ctx.add_typed_action_view(|ctx| ConfirmDialog::new("Remove", ctx));
        ctx.subscribe_to_view(&dialog, |me, _, event, ctx| {
            me.current_workspace_state
                .is_remove_project_root_dialog_open = false;
            let pending = me.pending_root_removal.take();
            match (event, pending) {
                (ConfirmDialogEvent::Confirm, Some((id, root))) => {
                    Self::update_project_config(&id, |config| config.remove_root(&root), ctx)
                }
                (ConfirmDialogEvent::Confirm, None) | (ConfirmDialogEvent::Cancel, _) => {}
            }
            ctx.notify();
        });
        dialog
    }

    /// Opens the folder picker and appends the picked folder to the project's roots.
    pub(super) fn add_project_root(&mut self, id: ProjectId, ctx: &mut ViewContext<Self>) {
        ctx.open_file_picker(
            move |result, ctx| {
                let Some(path) = result.ok().and_then(|paths| paths.into_iter().next()) else {
                    return;
                };
                let path = PathBuf::from(path);
                Self::update_project_config(&id, |config| config.add_root(path), ctx);
            },
            FilePickerConfiguration::new().folders_only(),
        );
    }

    /// Asks before removing `root` from the project; the repository itself is untouched.
    pub(super) fn confirm_remove_project_root(
        &mut self,
        id: ProjectId,
        root: PathBuf,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(project) = ProjectsModel::as_ref(ctx).get(&id).map(|c| c.name.clone()) else {
            return;
        };
        let name = root_label(&root);
        self.remove_project_root_dialog.update(ctx, |dialog, _| {
            dialog.set_text(
                format!("Remove {name} from {project}?"),
                "The folder leaves the project; the repository is untouched.".into(),
            )
        });
        self.pending_root_removal = Some((id, root));
        self.current_workspace_state
            .is_remove_project_root_dialog_open = true;
        ctx.focus(&self.remove_project_root_dialog);
        ctx.notify();
    }

    /// Saves a change to the project's config through the model, so open groups and the watcher
    /// pick it up.
    pub(super) fn update_project_config(
        id: &ProjectId,
        change: impl FnOnce(&mut ProjectConfig) -> bool,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Err(err) = ProjectsModel::handle(ctx)
            .update(ctx, |model, ctx| model.update_config(id, change, ctx))
        {
            log::warn!("Failed to save project {}: {err:#}", id.as_str());
        }
    }

    /// The slug and config of the project the group is bound to.
    fn group_project(
        &self,
        group_id: TabGroupId,
        ctx: &ViewContext<Self>,
    ) -> Option<(String, ProjectConfig)> {
        let project = self.tab_groups.get(&group_id)?.project.as_ref()?;
        let config = ProjectsModel::as_ref(ctx).get(project)?.clone();
        Some((project.as_str().to_string(), config))
    }
}
