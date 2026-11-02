use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ai::project_context::model::{ProjectContextModel, ProjectContextModelEvent};
use ai::workspace::WorkspaceMetadata;
use lsp::ServerId;
use lsp::{LspManagerModel, LspManagerModelEvent, LspServerModel, LspState};
use pathfinder_color::ColorU;
use warp_core::ui::theme::AnsiColorIdentifier;
use warp_util::path::user_friendly_path;
use warpui::elements::{
    Container, CornerRadius, CrossAxisAlignment, Element, Expanded, Fill, Flex, MainAxisAlignment,
    MainAxisSize, MouseStateHandle, ParentElement, Radius, Shrinkable,
};
use warpui::fonts::Weight;
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonVariant;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::ui_components::switch::SwitchStateHandle;
use warpui::{
    AppContext, Entity, ModelHandle, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle, WindowId,
};

use super::SettingsSection;
use super::settings_page::{
    MatchData, PageType, SettingsPageMeta, SettingsPageViewHandle, SettingsWidget,
};
use crate::appearance::Appearance;
use crate::code::lsp_workspace::{
    EnablementState, LspRepoStatus, PersistedWorkspace, PersistedWorkspaceEvent,
};
use crate::ui_components::avatar::{Avatar, AvatarContent, StatusElementTypes};
use crate::ui_components::buttons::icon_button;
use crate::ui_components::icons::Icon;
use crate::view_components::DismissibleToast;
use crate::workspace::ToastStack;
use crate::workspaces::update_manager::TeamUpdateManager;
#[cfg(feature = "local_fs")]
use crate::{server::server_api::ServerApiProvider, terminal::local_shell::LocalShellState};

const MAIN_SECTION_MARGIN: f32 = 12.;
const SUB_SECTION_MARGIN: f32 = 8.;

const LSP_STATUS_INDICATOR_SIZE: f32 = 8.;
const PAGE_TITLE: &str = "Language Servers";
const LANGUAGE_SERVERS_DESCRIPTION: &str = "Built-in servers and the manifests in ~/.coconut/lsp. A manifest with the id of a built-in replaces it. Enable a server per project under its folder below.";

#[derive(Clone, Default)]
struct LspServerRowMouseStates {
    restart: MouseStateHandle,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    view_logs: MouseStateHandle,
    toggle: SwitchStateHandle,
    install: MouseStateHandle,
}

#[derive(Clone, Default)]
struct ServerRowMouseStates {
    restart: MouseStateHandle,
    reinstall: MouseStateHandle,
    disable: MouseStateHandle,
}

/// What is known about how a registry server is installed.
#[derive(Clone, Debug, PartialEq)]
enum ServerInstallStatus {
    Checking,
    Installing,
    Known {
        state: lsp::InstallState,
        version: Option<String>,
    },
}

/// How notable a running instance's state is; the most notable one labels the row.
fn running_rank(state: &LspState) -> u8 {
    match state {
        LspState::Failed { .. } => 3,
        LspState::Starting => 2,
        LspState::Available { .. } => 1,
        LspState::Stopping { .. } | LspState::Stopped { .. } => 0,
    }
}

/// Every running instance of `id`, across project roots.
fn server_instances(id: ServerId, app: &AppContext) -> Vec<ModelHandle<LspServerModel>> {
    let lsp_manager = LspManagerModel::as_ref(app);
    lsp_manager
        .workspace_roots()
        .filter_map(|root| lsp_manager.servers_for_workspace(root))
        .flatten()
        .filter(|server| server.as_ref(app).server_type() == id)
        .cloned()
        .collect()
}

#[derive(Clone)]
struct InitializedFoldersMouseStates {
    lsp_rows: Vec<LspServerRowMouseStates>,
    open_project_rules: Vec<MouseStateHandle>,
}

pub struct CodeIndexingPageView {
    page: PageType<Self>,
    window_id: WindowId,
    /// Mouse states for LSP server row buttons. Each workspace/folder can have 0 to multiple
    /// LSP servers, so the count doesn't match 1:1 with workspaces. The states are flattened into a single Vec, indexed by iterating through workspaces
    /// and their enabled servers in order.
    lsp_row_mouse_states: Vec<LspServerRowMouseStates>,
    open_project_rules_mouse_states: Vec<MouseStateHandle>,
    /// Tracks installation status for suggested LSP servers so the UI can decide
    /// whether to show "Available for download" vs "Installed" and whether the
    /// "+" button should trigger install or just enable.
    suggested_server_statuses: HashMap<(PathBuf, ServerId), LspRepoStatus>,
    /// Mouse states for the registry rows, in registry order.
    server_row_mouse_states: Vec<ServerRowMouseStates>,
    server_statuses: HashMap<ServerId, ServerInstallStatus>,
}

impl CodeIndexingPageView {
    pub fn new(ctx: &mut ViewContext<CodeIndexingPageView>) -> Self {
        // Calculate total LSP server count across all workspaces (enabled + disabled + suggested)
        let lsp_server_count = PersistedWorkspace::as_ref(ctx).total_lsp_server_count(true);

        // Subscribe to LSP manager events for real-time status updates
        ctx.subscribe_to_model(
            &LspManagerModel::handle(ctx),
            |me, _, event, ctx| match event {
                LspManagerModelEvent::ServerStarted(_)
                | LspManagerModelEvent::ServerStopped(_)
                | LspManagerModelEvent::ServerRemoved { .. } => {
                    // Recalculate LSP server count and resize mouse states if needed
                    let new_count = PersistedWorkspace::as_ref(ctx).total_lsp_server_count(true);
                    if me.lsp_row_mouse_states.len() != new_count {
                        me.lsp_row_mouse_states
                            .resize_with(new_count, Default::default);
                    }

                    me.resize_workspace_mouse_states(ctx);

                    ctx.notify();
                }
            },
        );

        // Subscribe to PersistedWorkspaceEvent to handle suggested server detection
        // and installation status updates. We don't scan for suggested servers
        // here — PersistedWorkspace::new() already kicks off detection at startup
        // and emits AvailableServersDetected for each workspace, which the
        // subscription below handles.
        let persisted = PersistedWorkspace::handle(ctx);

        ctx.subscribe_to_model(&persisted, move |me, _model, event, ctx| match event {
            PersistedWorkspaceEvent::AvailableServersDetected {
                workspace_path,
                servers,
            } => {
                // New suggested servers detected — kick off install detection
                // and resize mouse states.
                for &server_type in servers {
                    #[cfg(feature = "local_fs")]
                    let status = PersistedWorkspace::handle(ctx).update(ctx, |model, ctx| {
                        model.detect_lsp_workspace_status(workspace_path.clone(), server_type, ctx)
                    });
                    #[cfg(not(feature = "local_fs"))]
                    let status = LspRepoStatus::CheckingForInstallation;
                    me.suggested_server_statuses
                        .insert((workspace_path.clone(), server_type), status);
                }
                let new_count = PersistedWorkspace::as_ref(ctx).total_lsp_server_count(true);
                if me.lsp_row_mouse_states.len() != new_count {
                    me.lsp_row_mouse_states
                        .resize_with(new_count, Default::default);
                }
                me.resize_workspace_mouse_states(ctx);
                ctx.notify();
            }
            PersistedWorkspaceEvent::InstallStatusUpdate {
                server_type,
                status,
            } => {
                let new_status = LspRepoStatus::from_installation_status(status, *server_type);
                for ((_, st), repo_status) in &mut me.suggested_server_statuses {
                    if *st == *server_type {
                        *repo_status = new_status.clone();
                    }
                }
                ctx.notify();
            }
            PersistedWorkspaceEvent::InstallationSucceeded
            | PersistedWorkspaceEvent::InstallationFailed
            | PersistedWorkspaceEvent::WorkspaceAdded { .. } => {
                ctx.notify();
            }
        });

        // Re-render when project rules are added or removed so the
        // "Open project rules" button visibility stays up to date.
        ctx.subscribe_to_model(&ProjectContextModel::handle(ctx), |_me, _, event, ctx| {
            if matches!(event, ProjectContextModelEvent::KnownRulesChanged(_)) {
                ctx.notify();
            }
        });

        let workspace_count = PersistedWorkspace::as_ref(ctx).workspaces().count();

        Self {
            page: Self::build_page(),
            window_id: ctx.window_id(),
            lsp_row_mouse_states: (0..lsp_server_count).map(|_| Default::default()).collect(),
            open_project_rules_mouse_states: (0..workspace_count)
                .map(|_| Default::default())
                .collect(),
            suggested_server_statuses: HashMap::new(),
            server_row_mouse_states: Vec::new(),
            server_statuses: HashMap::new(),
        }
    }

    /// Reloads the registry and re-checks how each server is installed.
    fn refresh_language_servers(&mut self, ctx: &mut ViewContext<Self>) {
        lsp::reload_registry();
        let ids = ServerId::all();
        self.server_row_mouse_states
            .resize_with(ids.len(), Default::default);
        #[cfg(feature = "local_fs")]
        {
            for id in &ids {
                self.server_statuses
                    .entry(*id)
                    .or_insert(ServerInstallStatus::Checking);
            }
            let path_future = LocalShellState::handle(ctx).update(ctx, |shell_state, ctx| {
                shell_state.get_interactive_path_env_var(ctx)
            });
            let http_client = ServerApiProvider::as_ref(ctx).get_http_client();
            ctx.spawn(
                async move {
                    let executor = lsp::CommandBuilder::new(path_future.await);
                    let mut statuses = Vec::new();
                    for id in ids {
                        let candidate =
                            lsp::ManifestCandidate::new(id.manifest(), http_client.clone());
                        let state = candidate.install_state(&executor).await;
                        let version = match state {
                            lsp::InstallState::NotInstalled => None,
                            lsp::InstallState::DataDir | lsp::InstallState::Path => {
                                candidate.installed_version(&executor).await
                            }
                        };
                        statuses.push((id, ServerInstallStatus::Known { state, version }));
                    }
                    statuses
                },
                |me, statuses, ctx| {
                    for (id, status) in statuses {
                        if me.server_statuses.get(&id) != Some(&ServerInstallStatus::Installing) {
                            me.server_statuses.insert(id, status);
                        }
                    }
                    ctx.notify();
                },
            );
        }
        ctx.notify();
    }

    /// Deletes the data-dir install of `id` and installs the latest version.
    #[cfg(feature = "local_fs")]
    fn reinstall_language_server(&mut self, id: ServerId, ctx: &mut ViewContext<Self>) {
        if self.server_statuses.get(&id) == Some(&ServerInstallStatus::Installing) {
            return;
        }
        self.server_statuses
            .insert(id, ServerInstallStatus::Installing);
        let path_future = LocalShellState::handle(ctx).update(ctx, |shell_state, ctx| {
            shell_state.get_interactive_path_env_var(ctx)
        });
        let http_client = ServerApiProvider::as_ref(ctx).get_http_client();
        let window_id = self.window_id;
        ctx.spawn(
            async move {
                use lsp::LanguageServerCandidate as _;
                let executor = lsp::CommandBuilder::new(path_future.await);
                let candidate = lsp::ManifestCandidate::new(id.manifest(), http_client);
                candidate.remove_installation().await?;
                let metadata = candidate.fetch_latest_server_metadata().await?;
                candidate.install(metadata, &executor).await
            },
            move |me, result, ctx| {
                let toast = match result {
                    Ok(()) => DismissibleToast::success(format!("{id} installed.")),
                    Err(e) => DismissibleToast::error(format!("Failed to install {id}: {e:#}")),
                };
                ToastStack::handle(ctx).update(ctx, |toast_stack, ctx| {
                    toast_stack.add_ephemeral_toast(toast, window_id, ctx);
                });
                me.server_statuses.remove(&id);
                me.refresh_language_servers(ctx);
            },
        );
        ctx.notify();
    }

    fn build_page() -> PageType<Self> {
        let widget = CodeIndexingPageWidget {
            inner: CodePageWidget,
        };
        PageType::new_monolith(widget, Some(PAGE_TITLE), true)
    }

    /// Resize `open_project_rules_mouse_states` to match the current workspace count.
    fn resize_workspace_mouse_states(&mut self, ctx: &AppContext) {
        let workspace_count = PersistedWorkspace::as_ref(ctx).workspaces().count();
        if self.open_project_rules_mouse_states.len() != workspace_count {
            self.open_project_rules_mouse_states
                .resize_with(workspace_count, Default::default);
        }
    }

}

impl Entity for CodeIndexingPageView {
    type Event = CodeIndexingPageEvent;
}

impl View for CodeIndexingPageView {
    fn ui_name() -> &'static str {
        "CodeIndexingPage"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        self.page.render(self, app)
    }
}

#[derive(Debug, Clone)]
pub enum CodeIndexingPageEvent {
    SignupAnonymousUser,
    OpenLspLogs { log_path: PathBuf },
    OpenProjectRules { rule_paths: Vec<PathBuf> },
}

// Define the code page actions.
#[derive(Debug, Clone)]
pub enum CodeIndexingPageAction {
    SignupAnonymousUser,
    /// Toggle an LSP server on/off for a workspace.
    ToggleLspServer {
        workspace_path: PathBuf,
        server_type: ServerId,
        currently_enabled: bool,
    },
    RestartLspServer {
        server: ModelHandle<LspServerModel>,
    },
    OpenLspLogs {
        log_path: PathBuf,
    },
    OpenProjectRules {
        rule_paths: Vec<PathBuf>,
    },
    /// Install (if needed) and enable a suggested LSP server.
    InstallAndEnableLspServer {
        workspace_path: PathBuf,
        server_type: ServerId,
    },
    /// Enable a suggested LSP server that is already installed.
    EnableSuggestedLspServer {
        workspace_path: PathBuf,
        server_type: ServerId,
    },
    /// Restart every running instance of a server.
    RestartLanguageServer(ServerId),
    /// Stop a server and disable it for every project it runs in.
    DisableLanguageServer(ServerId),
    /// Delete the data-dir install of a server and install it again.
    ReinstallLanguageServer(ServerId),
}

impl TypedActionView for CodeIndexingPageView {
    type Action = CodeIndexingPageAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            CodeIndexingPageAction::SignupAnonymousUser => {
                ctx.emit(CodeIndexingPageEvent::SignupAnonymousUser);
            }
            CodeIndexingPageAction::ToggleLspServer {
                workspace_path,
                server_type,
                currently_enabled,
            } => {
                if *currently_enabled {
                    // Toggling OFF: stop and disable
                    LspManagerModel::handle(ctx).update(ctx, |manager, ctx| {
                        manager.remove_server(workspace_path, *server_type, ctx);
                    });
                    PersistedWorkspace::handle(ctx).update(ctx, |workspace, _| {
                        workspace.disable_lsp_server_for_path(workspace_path, *server_type);
                    });
                } else {
                    // Toggling ON: enable and spawn
                    let workspace_path = workspace_path.clone();
                    PersistedWorkspace::handle(ctx).update(ctx, |workspace, _ctx| {
                        workspace.enable_lsp_server_for_path(&workspace_path, *server_type);
                        #[cfg(feature = "local_fs")]
                        workspace.execute_lsp_task(
                            crate::code::lsp_workspace::LspTask::Spawn {
                                file_path: workspace_path,
                            },
                            _ctx,
                        );
                    });
                }
                ctx.notify();
            }
            CodeIndexingPageAction::RestartLspServer { server } => {
                server.update(ctx, |server, ctx| {
                    server.restart(ctx);
                });
            }
            CodeIndexingPageAction::OpenLspLogs { log_path } => {
                ctx.emit(CodeIndexingPageEvent::OpenLspLogs {
                    log_path: log_path.clone(),
                });
            }
            CodeIndexingPageAction::OpenProjectRules { rule_paths } => {
                ctx.emit(CodeIndexingPageEvent::OpenProjectRules {
                    rule_paths: rule_paths.clone(),
                });
            }
            CodeIndexingPageAction::InstallAndEnableLspServer {
                workspace_path,
                server_type,
            } => {
                #[cfg(feature = "local_fs")]
                {
                    let workspace_path = workspace_path.clone();
                    let server_type = *server_type;
                    PersistedWorkspace::handle(ctx).update(ctx, |workspace, _ctx| {
                        workspace.execute_lsp_task(
                            crate::code::lsp_workspace::LspTask::Install {
                                file_path: workspace_path.clone(),
                                repo_root: workspace_path,
                                server_type,
                            },
                            _ctx,
                        );
                    });
                }
                #[cfg(not(feature = "local_fs"))]
                let _ = workspace_path;
                ctx.notify();
            }
            CodeIndexingPageAction::RestartLanguageServer(id) => {
                for server in server_instances(*id, ctx) {
                    server.update(ctx, |server, ctx| server.restart(ctx));
                }
            }
            CodeIndexingPageAction::DisableLanguageServer(id) => {
                let roots: Vec<PathBuf> = server_instances(*id, ctx)
                    .iter()
                    .map(|server| server.as_ref(ctx).initial_workspace().to_path_buf())
                    .collect();
                for root in roots {
                    LspManagerModel::handle(ctx).update(ctx, |manager, ctx| {
                        manager.remove_server(&root, *id, ctx);
                    });
                    PersistedWorkspace::handle(ctx).update(ctx, |workspace, _| {
                        workspace.disable_lsp_server_for_path(&root, *id);
                    });
                }
                ctx.notify();
            }
            CodeIndexingPageAction::ReinstallLanguageServer(id) => {
                #[cfg(feature = "local_fs")]
                self.reinstall_language_server(*id, ctx);
                #[cfg(not(feature = "local_fs"))]
                let _ = id;
            }
            CodeIndexingPageAction::EnableSuggestedLspServer {
                workspace_path,
                server_type,
            } => {
                let workspace_path = workspace_path.clone();
                let server_type = *server_type;
                PersistedWorkspace::handle(ctx).update(ctx, |workspace, _ctx| {
                    workspace.enable_lsp_server_for_path(&workspace_path, server_type);
                    #[cfg(feature = "local_fs")]
                    workspace.execute_lsp_task(
                        crate::code::lsp_workspace::LspTask::Spawn {
                            file_path: workspace_path,
                        },
                        _ctx,
                    );
                });
                ctx.notify();
            }
        }
    }
}

struct CodePageWidget;

impl CodePageWidget {
    /// Renders the "Initialized folders" section.
    fn render_initialized_folders(
        &self,
        mouse_states: InitializedFoldersMouseStates,
        suggested_server_statuses: &HashMap<(PathBuf, ServerId), LspRepoStatus>,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let ui_builder = appearance.ui_builder();
        let theme = appearance.theme();

        let InitializedFoldersMouseStates {
            lsp_rows: lsp_row_mouse_states,
            open_project_rules: open_project_rules_mouse_states,
        } = mouse_states;

        let mut content = Flex::column();

        content.add_child(
            Container::new(
                ui_builder
                    .span("Initialized folders")
                    .with_style(UiComponentStyles {
                        font_size: Some(16.0),
                        font_weight: Some(Weight::Semibold),
                        font_color: Some(theme.active_ui_text_color().into()),
                        ..Default::default()
                    })
                    .build()
                    .finish(),
            )
            .with_margin_top(8.)
            .with_margin_bottom(12.)
            .finish(),
        );

        let workspaces: Vec<WorkspaceMetadata> =
            PersistedWorkspace::as_ref(app).workspaces().collect();

        let lsp_manager = LspManagerModel::as_ref(app);
        let persisted_workspace = PersistedWorkspace::as_ref(app);

        let mut lsp_mouse_index = 0;
        let mut rendered_folder = false;

        for (workspace_idx, workspace) in workspaces.iter().enumerate() {
            let workspace_path = &workspace.path;

            // Get all LSP servers (enabled + disabled + suggested) for this workspace
            let all_servers: Vec<(ServerId, EnablementState)> = persisted_workspace
                .all_lsp_servers(workspace_path, true)
                .map(|iter| iter.collect())
                .unwrap_or_default();

            if all_servers.is_empty() {
                continue;
            }

            rendered_folder = true;

            // Get LSP server mouse states
            let lsp_mouse_states: Vec<LspServerRowMouseStates> = all_servers
                .iter()
                .map(|_| {
                    let state = lsp_row_mouse_states
                        .get(lsp_mouse_index)
                        .cloned()
                        .unwrap_or_default();

                    lsp_mouse_index += 1;

                    state
                })
                .collect();

            let open_rules_mouse = open_project_rules_mouse_states
                .get(workspace_idx)
                .cloned()
                .unwrap_or_default();

            content.add_child(self.render_workspace_row(
                workspace_path,
                &all_servers,
                lsp_manager,
                lsp_mouse_states,
                open_rules_mouse,
                suggested_server_statuses,
                appearance,
                app,
            ));
        }

        if !rendered_folder {
            content.add_child(
                Container::new(
                    appearance
                        .ui_builder()
                        .paragraph("No folders have been initialized yet.")
                        .build()
                        .finish(),
                )
                .with_margin_bottom(MAIN_SECTION_MARGIN)
                .finish(),
            );
        }

        content.finish()
    }

    /// The registry's servers: languages, origin, install state, version, Restart and Reinstall.
    fn render_language_servers(
        &self,
        view: &CodeIndexingPageView,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let ui_builder = appearance.ui_builder();
        let theme = appearance.theme();
        let home_dir = dirs::home_dir().and_then(|home| home.to_str().map(str::to_owned));
        let mut content = Flex::column().with_spacing(SUB_SECTION_MARGIN);

        content.add_child(
            ui_builder
                .span("Language servers")
                .with_style(UiComponentStyles {
                    font_size: Some(16.0),
                    font_weight: Some(Weight::Semibold),
                    font_color: Some(theme.active_ui_text_color().into()),
                    ..Default::default()
                })
                .build()
                .finish(),
        );
        content.add_child(
            ui_builder
                .paragraph(LANGUAGE_SERVERS_DESCRIPTION)
                .with_style(UiComponentStyles {
                    font_color: Some(theme.disabled_ui_text_color().into()),
                    ..Default::default()
                })
                .build()
                .finish(),
        );

        let manifests = lsp::registry().servers().to_vec();
        for (idx, manifest) in manifests.into_iter().enumerate() {
            let id = ServerId::new(&manifest.id);
            let mouse_states = view
                .server_row_mouse_states
                .get(idx)
                .cloned()
                .unwrap_or_default();
            let running = server_instances(id, app)
                .iter()
                .map(|server| {
                    let server = server.as_ref(app);
                    (running_rank(server.state()), server.status_text())
                })
                .max_by_key(|(rank, _)| *rank);
            let install_label = match view.server_statuses.get(&id) {
                None | Some(ServerInstallStatus::Checking) => "Checking...".to_string(),
                Some(ServerInstallStatus::Installing) => "Installing...".to_string(),
                Some(ServerInstallStatus::Known { state, version }) => {
                    let state = match state {
                        lsp::InstallState::NotInstalled => "Not installed",
                        lsp::InstallState::DataDir => "Installed in data dir",
                        lsp::InstallState::Path => "On PATH",
                    };
                    match version {
                        Some(version) => format!("{state} · {version}"),
                        None => state.to_string(),
                    }
                }
            };
            let status_line = match &running {
                Some((_, label)) => format!("{label} · {install_label}"),
                None => install_label,
            };
            let origin = match &manifest.origin {
                lsp::Origin::BuiltIn => "built-in".to_string(),
                lsp::Origin::User(path) => {
                    user_friendly_path(path.to_string_lossy().as_ref(), home_dir.as_deref())
                        .to_string()
                }
            };
            let failed = matches!(running, Some((3, _)));

            let mut text = Flex::column().with_spacing(4.);
            text.add_child(
                ui_builder
                    .span(manifest.name.clone())
                    .with_style(UiComponentStyles {
                        font_size: Some(12.0),
                        font_weight: Some(Weight::Semibold),
                        font_color: Some(theme.active_ui_text_color().into()),
                        ..Default::default()
                    })
                    .build()
                    .finish(),
            );
            for (line, highlight) in [
                (format!("{} · {}", id.language_name(), origin), false),
                (status_line, failed),
            ] {
                let color = if highlight {
                    AnsiColorIdentifier::Red
                        .to_ansi_color(&theme.terminal_colors().normal)
                        .into()
                } else {
                    theme.disabled_ui_text_color().into()
                };
                text.add_child(
                    ui_builder
                        .label(line)
                        .with_style(UiComponentStyles {
                            font_color: Some(color),
                            font_size: Some(12.),
                            ..Default::default()
                        })
                        .build()
                        .finish(),
                );
            }

            let mut buttons = Flex::row()
                .with_spacing(8.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center);
            if running.is_some() {
                buttons.add_child(
                    ui_builder
                        .button(ButtonVariant::Secondary, mouse_states.disable)
                        .with_style(UiComponentStyles {
                            font_size: Some(12.),
                            ..Default::default()
                        })
                        .with_text_label("Disable for this project".to_owned())
                        .build()
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| {
                            ctx.dispatch_typed_action(
                                CodeIndexingPageAction::DisableLanguageServer(id),
                            );
                        })
                        .finish(),
                );
                buttons.add_child(
                    ui_builder
                        .button(ButtonVariant::Secondary, mouse_states.restart)
                        .with_style(UiComponentStyles {
                            font_size: Some(12.),
                            ..Default::default()
                        })
                        .with_text_label("Restart".to_owned())
                        .build()
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| {
                            ctx.dispatch_typed_action(
                                CodeIndexingPageAction::RestartLanguageServer(id),
                            );
                        })
                        .finish(),
                );
            }
            let installable = !matches!(manifest.install, lsp::Install::PathOnly { .. });
            let installing =
                view.server_statuses.get(&id) == Some(&ServerInstallStatus::Installing);
            if installable && !installing {
                let label = match view.server_statuses.get(&id) {
                    Some(ServerInstallStatus::Known {
                        state: lsp::InstallState::NotInstalled,
                        ..
                    }) => "Install",
                    _ => "Reinstall",
                };
                buttons.add_child(
                    ui_builder
                        .button(ButtonVariant::Secondary, mouse_states.reinstall)
                        .with_style(UiComponentStyles {
                            font_size: Some(12.),
                            ..Default::default()
                        })
                        .with_text_label(label.to_owned())
                        .build()
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| {
                            ctx.dispatch_typed_action(
                                CodeIndexingPageAction::ReinstallLanguageServer(id),
                            );
                        })
                        .finish(),
                );
            }

            content.add_child(
                Container::new(
                    Flex::row()
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_child(Shrinkable::new(1., text.finish()).finish())
                        .with_child(buttons.finish())
                        .finish(),
                )
                .with_uniform_padding(12.)
                .with_background(theme.surface_2())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish(),
            );
        }

        Container::new(content.finish())
            .with_margin_top(8.)
            .with_margin_bottom(MAIN_SECTION_MARGIN)
            .finish()
    }

    /// Renders a single workspace row with its indexing status and LSP servers.
    #[allow(clippy::too_many_arguments)]
    fn render_workspace_row(
        &self,
        workspace_path: &Path,
        all_servers: &[(ServerId, EnablementState)],
        lsp_manager: &LspManagerModel,
        lsp_mouse_states: Vec<LspServerRowMouseStates>,
        open_rules_mouse: MouseStateHandle,
        suggested_server_statuses: &HashMap<(PathBuf, ServerId), LspRepoStatus>,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let ui_builder = appearance.ui_builder();
        let theme = appearance.theme();

        let mut workspace_content = Flex::column().with_spacing(MAIN_SECTION_MARGIN);

        // Workspace path header with "Open project rules" button
        let home_dir =
            dirs::home_dir().and_then(|home_dir| home_dir.to_str().map(|s| s.to_owned()));
        let user_friendly = user_friendly_path(
            workspace_path.to_string_lossy().as_ref(),
            home_dir.as_deref(),
        )
        .to_string();

        // Query ProjectContextModel for rules under this workspace
        let workspace_rule_paths =
            ProjectContextModel::as_ref(app).rules_for_workspace(workspace_path);

        // Only show "Open project rules" button if rules exist for this workspace
        let open_rules_button: Option<Box<dyn Element>> = if !workspace_rule_paths.is_empty() {
            let open_rules_button = ui_builder
                .button(ButtonVariant::Secondary, open_rules_mouse)
                .with_style(UiComponentStyles {
                    font_size: Some(12.),
                    padding: Some(Coords {
                        top: 4.,
                        bottom: 4.,
                        left: 8.,
                        right: 8.,
                    }),
                    ..Default::default()
                })
                .with_hovered_styles(UiComponentStyles {
                    background: Some(theme.surface_3().into()),
                    ..Default::default()
                })
                .with_text_and_icon_label(
                    warpui::ui_components::button::TextAndIcon::new(
                        warpui::ui_components::button::TextAndIconAlignment::IconFirst,
                        "Open project rules",
                        warpui::elements::Icon::new(
                            "bundled/svg/file-code-02.svg",
                            theme.foreground(),
                        ),
                        warpui::elements::MainAxisSize::Min,
                        warpui::elements::MainAxisAlignment::Center,
                        pathfinder_geometry::vector::vec2f(14., 14.),
                    )
                    .with_inner_padding(4.),
                )
                .build()
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(CodeIndexingPageAction::OpenProjectRules {
                        rule_paths: workspace_rule_paths.clone(),
                    });
                })
                .finish();
            Some(open_rules_button)
        } else {
            None
        };

        workspace_content.add_child(self.render_workspace_header(
            user_friendly,
            open_rules_button,
            appearance,
        ));

        // LSP Servers section (if any servers known)
        if !all_servers.is_empty() {
            workspace_content.add_child(self.render_lsp_servers_subsection(
                workspace_path,
                all_servers,
                lsp_manager,
                lsp_mouse_states,
                suggested_server_statuses,
                appearance,
                app,
            ));
        }

        self.render_workspace_row_container(workspace_content.finish(), appearance)
    }

    fn render_workspace_header(
        &self,
        label: String,
        action_button: Option<Box<dyn Element>>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let path_label = Shrinkable::new(
            1.,
            appearance
                .ui_builder()
                .span(label)
                .with_style(UiComponentStyles {
                    font_family_id: Some(appearance.monospace_font_family()),
                    font_size: Some(appearance.ui_font_size()),
                    font_weight: Some(Weight::Bold),
                    font_color: Some(theme.active_ui_text_color().into()),
                    ..Default::default()
                })
                .build()
                .finish(),
        )
        .finish();

        let mut header_row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        header_row.add_child(Expanded::new(1., path_label).finish());
        if let Some(action_button) = action_button {
            header_row.add_child(action_button);
        }
        header_row.finish()
    }

    fn render_workspace_row_container(
        &self,
        workspace_content: Box<dyn Element>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        Container::new(workspace_content)
            .with_uniform_padding(MAIN_SECTION_MARGIN)
            .with_background(theme.surface_1())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .with_margin_bottom(MAIN_SECTION_MARGIN)
            .finish()
    }

    /// Renders the LSP servers subsection within a workspace row.
    #[allow(clippy::too_many_arguments)]
    fn render_lsp_servers_subsection(
        &self,
        workspace_path: &Path,
        all_servers: &[(ServerId, EnablementState)],
        lsp_manager: &LspManagerModel,
        lsp_mouse_states: Vec<LspServerRowMouseStates>,
        suggested_server_statuses: &HashMap<(PathBuf, ServerId), LspRepoStatus>,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let ui_builder = appearance.ui_builder();
        let theme = appearance.theme();

        let mut content = Flex::column().with_spacing(SUB_SECTION_MARGIN);

        // "LSP SERVERS" label
        content.add_child(
            ui_builder
                .span("LSP SERVERS")
                .with_style(UiComponentStyles {
                    font_size: Some(11.0),
                    font_weight: Some(Weight::Semibold),
                    font_color: Some(theme.disabled_ui_text_color().into()),
                    ..Default::default()
                })
                .build()
                .finish(),
        );

        // Get the actual server models for this workspace
        let server_models = lsp_manager.servers_for_workspace(workspace_path);

        for (idx, (server_type, enablement_state)) in all_servers.iter().enumerate() {
            let mouse_states = lsp_mouse_states.get(idx).cloned().unwrap_or_default();

            if *enablement_state == EnablementState::Suggested {
                // Render the "available for download" suggested server row.
                let repo_status = suggested_server_statuses
                    .get(&(workspace_path.to_path_buf(), *server_type))
                    .cloned();
                content.add_child(self.render_suggested_lsp_server_row(
                    workspace_path,
                    *server_type,
                    repo_status,
                    mouse_states,
                    appearance,
                ));
            } else {
                let is_enabled = *enablement_state == EnablementState::Yes;

                // Find the corresponding server model (only exists if enabled and running)
                let server_model = server_models.and_then(|servers| {
                    servers
                        .iter()
                        .find(|s| s.as_ref(app).server_type() == *server_type)
                });

                content.add_child(self.render_lsp_server_row(
                    workspace_path,
                    *server_type,
                    server_model,
                    is_enabled,
                    mouse_states,
                    appearance,
                    app,
                ));
            }
        }

        content.finish()
    }

    /// Renders a suggested LSP server row with "+" install/enable button.
    fn render_suggested_lsp_server_row(
        &self,
        workspace_path: &Path,
        server_type: ServerId,
        repo_status: Option<LspRepoStatus>,
        mouse_states: LspServerRowMouseStates,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let ui_builder = appearance.ui_builder();

        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);

        // Left side: language initial badge + name/description column
        let mut left_content = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);

        // Language initial badge (no status dot for suggested servers)
        let badge_size = 36.0;
        let avatar = Avatar::new(
            AvatarContent::DisplayName(server_type.as_str().to_string()),
            UiComponentStyles {
                width: Some(badge_size),
                height: Some(badge_size),
                border_radius: Some(CornerRadius::with_all(Radius::Percentage(50.))),
                font_family_id: Some(appearance.ui_font_family()),
                font_weight: Some(Weight::Bold),
                background: Some(theme.surface_3().into()),
                font_size: Some(16.),
                font_color: Some(theme.active_ui_text_color().into()),
                ..Default::default()
            },
        );

        left_content.add_child(
            Container::new(avatar.build().finish())
                .with_margin_right(8.)
                .finish(),
        );

        // Name + description
        let mut name_desc_column = Flex::column().with_spacing(4.);

        name_desc_column.add_child(
            ui_builder
                .span(server_type.as_str())
                .with_style(UiComponentStyles {
                    font_size: Some(12.0),
                    font_color: Some(theme.active_ui_text_color().into()),
                    ..Default::default()
                })
                .build()
                .finish(),
        );

        let (description, is_installing) = match &repo_status {
            Some(LspRepoStatus::DisabledAndInstalled { .. }) => ("Installed", false),
            Some(LspRepoStatus::Installing { .. }) => ("Installing...", true),
            Some(LspRepoStatus::CheckingForInstallation) => ("Checking...", true),
            _ => ("Available for download", false),
        };

        name_desc_column.add_child(
            ui_builder
                .label(description)
                .with_style(UiComponentStyles {
                    font_color: Some(theme.disabled_ui_text_color().into()),
                    font_size: Some(12.),
                    ..Default::default()
                })
                .build()
                .finish(),
        );

        left_content.add_child(name_desc_column.finish());
        row.add_child(left_content.finish());

        // Right side: "+" button to install/enable
        if !is_installing {
            let workspace_path_clone = workspace_path.to_path_buf();
            let needs_install = matches!(
                &repo_status,
                None | Some(LspRepoStatus::DisabledAndNotInstalled { .. })
            );
            let install_button = icon_button(appearance, Icon::Plus, false, mouse_states.install)
                .with_style(UiComponentStyles {
                    border_width: Some(1.),
                    border_color: Some(theme.surface_3().into()),
                    ..Default::default()
                })
                .build()
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    if needs_install {
                        ctx.dispatch_typed_action(
                            CodeIndexingPageAction::InstallAndEnableLspServer {
                                workspace_path: workspace_path_clone.clone(),
                                server_type,
                            },
                        );
                    } else {
                        ctx.dispatch_typed_action(
                            CodeIndexingPageAction::EnableSuggestedLspServer {
                                workspace_path: workspace_path_clone.clone(),
                                server_type,
                            },
                        );
                    }
                })
                .finish();

            row.add_child(install_button);
        }

        Container::new(row.finish())
            .with_uniform_padding(12.)
            .with_background(theme.surface_2())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .finish()
    }

    /// Renders a single LSP server row with language initial icon, status, and toggle.
    #[allow(clippy::too_many_arguments)]
    fn render_lsp_server_row(
        &self,
        workspace_path: &Path,
        server_type: ServerId,
        server_model: Option<&warpui::ModelHandle<LspServerModel>>,
        is_enabled: bool,
        mouse_states: LspServerRowMouseStates,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let ui_builder = appearance.ui_builder();

        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);

        // Left side: language initial badge + name/status column
        let mut left_content = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);

        // Language initial badge with status dot overlay (using Avatar component)
        let (status_color, status_text) = self.get_lsp_status_info(server_model, app, theme);
        let is_failed = server_model
            .is_some_and(|model| matches!(model.as_ref(app).state(), LspState::Failed { .. }));

        // Language initial badge with status dot overlay (using Avatar component)
        let badge_size = 36.0;
        let mut avatar = Avatar::new(
            AvatarContent::DisplayName(server_type.as_str().to_string()),
            UiComponentStyles {
                width: Some(badge_size),
                height: Some(badge_size),
                border_radius: Some(CornerRadius::with_all(Radius::Percentage(50.))),
                font_family_id: Some(appearance.ui_font_family()),
                font_weight: Some(Weight::Bold),
                background: Some(theme.surface_3().into()),
                font_size: Some(16.),
                font_color: Some(theme.active_ui_text_color().into()),
                ..Default::default()
            },
        );

        avatar = avatar.with_status_element_with_offset(
            StatusElementTypes::Circle,
            UiComponentStyles {
                width: Some(LSP_STATUS_INDICATOR_SIZE),
                height: Some(LSP_STATUS_INDICATOR_SIZE),
                border_radius: Some(CornerRadius::with_all(Radius::Percentage(50.))),
                background: Some(Fill::Solid(status_color)),
                ..Default::default()
            },
            -5.,
            5.,
        );

        left_content.add_child(
            Container::new(avatar.build().finish())
                .with_margin_right(8.)
                .finish(),
        );

        // Name + status on separate lines
        let mut name_status_column = Flex::column().with_spacing(4.);

        // Server name
        name_status_column.add_child(
            ui_builder
                .span(server_type.as_str())
                .with_style(UiComponentStyles {
                    font_size: Some(12.0),
                    font_color: Some(theme.active_ui_text_color().into()),
                    ..Default::default()
                })
                .build()
                .finish(),
        );

        // Status text
        let status_text_color = if is_failed {
            Some(status_color)
        } else {
            Some(theme.disabled_ui_text_color().into())
        };

        name_status_column.add_child(
            ui_builder
                .label(status_text)
                .with_style(UiComponentStyles {
                    font_color: status_text_color,
                    font_size: Some(12.),
                    ..Default::default()
                })
                .build()
                .finish(),
        );

        left_content.add_child(name_status_column.finish());
        row.add_child(left_content.finish());

        // Right side: restart/logs buttons (if failed) + toggle switch (always)
        let mut right_content = Flex::row()
            .with_spacing(8.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);

        if is_failed && let Some(server_handle) = server_model.cloned() {
            let server_for_action = server_handle.clone();
            let restart_button = ui_builder
                .button(ButtonVariant::Secondary, mouse_states.restart)
                .with_style(UiComponentStyles {
                    font_size: Some(12.),
                    ..Default::default()
                })
                .with_hovered_styles(UiComponentStyles {
                    background: Some(theme.surface_3().into()),
                    ..Default::default()
                })
                .with_text_label("Restart server".to_owned())
                .build()
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(CodeIndexingPageAction::RestartLspServer {
                        server: server_for_action.clone(),
                    });
                })
                .finish();

            right_content.add_child(restart_button);
        }

        // Show "View logs" when the server has been started (Available, Starting/Busy, or Failed)
        #[cfg(not(target_family = "wasm"))]
        {
            let has_logs = server_model.is_some_and(|model| {
                matches!(
                    model.as_ref(app).state(),
                    LspState::Available { .. } | LspState::Starting | LspState::Failed { .. }
                )
            });
            if has_logs {
                let log_path = crate::code::lsp_logs::log_file_path(server_type, workspace_path);
                let view_logs_button = ui_builder
                    .button(ButtonVariant::Accent, mouse_states.view_logs)
                    .with_style(UiComponentStyles {
                        font_size: Some(12.),
                        ..Default::default()
                    })
                    .with_text_label("View logs".to_owned())
                    .build()
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(CodeIndexingPageAction::OpenLspLogs {
                            log_path: log_path.clone(),
                        });
                    })
                    .finish();

                right_content.add_child(view_logs_button);
            }
        }

        // Toggle switch (always shown)
        let workspace_path_clone = workspace_path.to_path_buf();
        let server_type_clone = server_type;
        right_content.add_child(
            ui_builder
                .switch(mouse_states.toggle)
                .check(is_enabled)
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(CodeIndexingPageAction::ToggleLspServer {
                        workspace_path: workspace_path_clone.clone(),
                        server_type: server_type_clone,
                        currently_enabled: is_enabled,
                    });
                })
                .finish(),
        );

        row.add_child(right_content.finish());

        Container::new(row.finish())
            .with_uniform_padding(12.)
            .with_background(theme.surface_2())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .finish()
    }

    /// Gets the status color and text for an LSP server.
    fn get_lsp_status_info(
        &self,
        server_model: Option<&warpui::ModelHandle<LspServerModel>>,
        app: &AppContext,
        theme: &warp_core::ui::theme::WarpTheme,
    ) -> (ColorU, &'static str) {
        match server_model {
            Some(model) => {
                let server = model.as_ref(app);
                match server.state() {
                    LspState::Available { .. } if !server.has_pending_tasks() => (
                        AnsiColorIdentifier::Green
                            .to_ansi_color(&theme.terminal_colors().normal)
                            .into(),
                        "Available",
                    ),
                    LspState::Starting | LspState::Available { .. } => (
                        AnsiColorIdentifier::Yellow
                            .to_ansi_color(&theme.terminal_colors().normal)
                            .into(),
                        "Busy",
                    ),
                    LspState::Failed { .. } => (
                        AnsiColorIdentifier::Red
                            .to_ansi_color(&theme.terminal_colors().normal)
                            .into(),
                        "Failed",
                    ),
                    LspState::Stopped { .. } | LspState::Stopping { .. } => {
                        (theme.disabled_ui_text_color().into_solid(), "Stopped")
                    }
                }
            }
            None => (theme.disabled_ui_text_color().into_solid(), "Not running"),
        }
    }
}

struct CodeIndexingPageWidget {
    inner: CodePageWidget,
}

impl SettingsWidget for CodeIndexingPageWidget {
    type View = CodeIndexingPageView;

    fn search_terms(&self) -> &str {
        "code repository folder project lsp language server"
    }

    fn render(
        &self,
        view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let mut content = Flex::column();

        content.add_child(self.inner.render_language_servers(view, appearance, app));

        let mouse_states = InitializedFoldersMouseStates {
            lsp_rows: view.lsp_row_mouse_states.clone(),
            open_project_rules: view.open_project_rules_mouse_states.clone(),
        };
        content.add_child(self.inner.render_initialized_folders(
            mouse_states,
            &view.suggested_server_statuses,
            appearance,
            app,
        ));

        content.finish()
    }
}

impl SettingsPageMeta for CodeIndexingPageView {
    fn section() -> SettingsSection {
        SettingsSection::CodeIndexing
    }

    fn update_filter(&mut self, query: &str, ctx: &mut ViewContext<Self>) -> MatchData {
        self.page.update_filter(query, ctx)
    }

    fn should_render(&self, _ctx: &AppContext) -> bool {
        true
    }

    fn on_page_selected(&mut self, _: bool, ctx: &mut ViewContext<Self>) {
        self.refresh_language_servers(ctx);
        // We want to immediately see if the user is part of a workspace rather than wait for the next poll.
        std::mem::drop(
            TeamUpdateManager::handle(ctx)
                .update(ctx, |manager, ctx| manager.refresh_workspace_metadata(ctx)),
        );
    }

    fn scroll_to_widget(&mut self, widget_id: &'static str) {
        self.page.scroll_to_widget(widget_id)
    }

    fn clear_highlighted_widget(&mut self) {
        self.page.clear_highlighted_widget();
    }
}

impl From<ViewHandle<CodeIndexingPageView>> for SettingsPageViewHandle {
    fn from(view_handle: ViewHandle<CodeIndexingPageView>) -> Self {
        SettingsPageViewHandle::CodeIndexing(view_handle)
    }
}
