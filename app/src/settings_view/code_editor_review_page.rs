//! The "Code" settings page.

use enum_iterator::all;
use warp_core::settings::{Setting as _, ToggleableSetting as _};
use warp_errors::report_if_error;
use warpui::elements::Element;
#[cfg(feature = "local_fs")]
use warpui::elements::{ChildView, Empty};
use warpui::keymap::ContextPredicate;
use warpui::ui_components::components::UiComponent;
use warpui::ui_components::switch::SwitchStateHandle;
use warpui::{
    Action, AppContext, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
};

#[cfg(feature = "local_fs")]
use super::code_editor_toggles::CodeEditorToggle;
use super::features::external_editor::ExternalEditorView;
use super::settings_page::{
    MatchData, PageTitle, PageType, SettingsPageMeta, SettingsPageViewHandle, SettingsWidget,
    render_body_item, render_dropdown_item,
};
use super::{
    LocalOnlyIconState, SettingsAction, SettingsSection, ToggleSettingActionPair, ToggleState,
    flags,
};
use super::language_servers_page::LanguageServersView;
use crate::appearance::Appearance;
use crate::settings::{AppEditorSettings, CodeEditorLineNumberMode, CodeSettings};
use crate::view_components::{Dropdown, DropdownItem};

const PAGE_TITLE: &str = "Code";

pub struct EditorAndCodeReviewPageView {
    page: PageType<Self>,
    #[cfg(feature = "local_fs")]
    external_editor_view: Option<ViewHandle<ExternalEditorView>>,
    code_editor_line_number_mode_dropdown: ViewHandle<Dropdown<EditorAndCodeReviewPageAction>>,
    language_servers: ViewHandle<LanguageServersView>,
}

impl EditorAndCodeReviewPageView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let language_servers = ctx.add_typed_action_view(LanguageServersView::new);
        #[cfg(feature = "local_fs")]
        let external_editor_view = Some(ctx.add_typed_action_view(ExternalEditorView::new));

        let code_editor_line_number_mode_dropdown = ctx.add_typed_action_view(Dropdown::new);
        Self::update_code_editor_line_number_mode_dropdown(
            code_editor_line_number_mode_dropdown.clone(),
            ctx,
        );

        ctx.subscribe_to_model(&AppEditorSettings::handle(ctx), |me, _, _, ctx| {
            Self::update_code_editor_line_number_mode_dropdown(
                me.code_editor_line_number_mode_dropdown.clone(),
                ctx,
            );
            ctx.notify();
        });

        Self {
            page: Self::build_page(ctx),
            #[cfg(feature = "local_fs")]
            external_editor_view,
            code_editor_line_number_mode_dropdown,
            language_servers,
        }
    }

    fn build_page(ctx: &mut ViewContext<Self>) -> PageType<Self> {
        #[cfg(feature = "local_fs")]
        let mut widgets: Vec<Box<dyn SettingsWidget<View = Self>>> =
            vec![Box::new(ExternalEditorCodeWidget)];
        #[cfg(not(feature = "local_fs"))]
        let mut widgets: Vec<Box<dyn SettingsWidget<View = Self>>> = vec![];

        if AppEditorSettings::as_ref(ctx)
            .code_editor_line_number_mode
            .is_supported_on_current_platform()
        {
            widgets.push(Box::new(CodeEditorLineNumberModeWidget::default()));
        }

        widgets.extend([
            Box::new(ProjectExplorerToggleWidget::default()) as Box<dyn SettingsWidget<View = Self>>,
            Box::new(GlobalSearchToggleWidget::default()),
            Box::new(ShowHiddenFilesToggleWidget::default()),
            Box::new(FormatOnSaveToggleWidget::default()),
            Box::new(AutoSaveToggleWidget::default()),
        ]);
        widgets.extend(all::<CodeEditorToggle>().map(|toggle| {
            Box::new(CodeEditorToggleWidget {
                toggle,
                switch_state: Default::default(),
            }) as Box<dyn SettingsWidget<View = Self>>
        }));
        widgets.push(Box::new(LanguageServersEmbedWidget));

        PageType::new_uncategorized(widgets, Some(PageTitle::new(PAGE_TITLE)))
    }

    fn update_code_editor_line_number_mode_dropdown(
        dropdown: ViewHandle<Dropdown<EditorAndCodeReviewPageAction>>,
        ctx: &mut ViewContext<Self>,
    ) {
        dropdown.update(ctx, |dropdown, ctx| {
            let values = [
                CodeEditorLineNumberMode::Absolute,
                CodeEditorLineNumberMode::Relative,
            ];

            let current_value = *AppEditorSettings::as_ref(ctx)
                .code_editor_line_number_mode
                .value();

            let selected_index = values
                .iter()
                .position(|val| *val == current_value)
                .unwrap_or(0);

            dropdown.set_items(
                values
                    .into_iter()
                    .map(|val| {
                        DropdownItem::new(
                            val.dropdown_item_label(),
                            EditorAndCodeReviewPageAction::SetCodeEditorLineNumberMode(val),
                        )
                    })
                    .collect(),
                ctx,
            );
            dropdown.set_selected_by_index(selected_index, ctx);
        });
    }
}

impl Entity for EditorAndCodeReviewPageView {
    type Event = ();
}

impl View for EditorAndCodeReviewPageView {
    fn ui_name() -> &'static str {
        "EditorAndCodeReviewPage"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        self.page.render(self, app)
    }
}

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, PartialEq)]
pub enum EditorAndCodeReviewPageAction {
    ToggleProjectExplorer,
    ToggleGlobalSearch,
    ToggleShowHiddenFiles,
    ToggleFormatOnSave,
    ToggleAutoSave,
    ToggleCodeEditorSetting(CodeEditorToggle),
    SetCodeEditorLineNumberMode(CodeEditorLineNumberMode),
}

impl TypedActionView for EditorAndCodeReviewPageView {
    type Action = EditorAndCodeReviewPageAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            EditorAndCodeReviewPageAction::ToggleProjectExplorer => {
                CodeSettings::handle(ctx).update(ctx, |settings, ctx| {
                    report_if_error!(settings.show_project_explorer.toggle_and_save_value(ctx));
                });
                ctx.notify();
            }
            EditorAndCodeReviewPageAction::ToggleGlobalSearch => {
                CodeSettings::handle(ctx).update(ctx, |settings, ctx| {
                    report_if_error!(settings.show_global_search.toggle_and_save_value(ctx));
                });
                ctx.notify();
            }
            EditorAndCodeReviewPageAction::ToggleShowHiddenFiles => {
                CodeSettings::handle(ctx).update(ctx, |settings, ctx| {
                    report_if_error!(settings.show_hidden_files.toggle_and_save_value(ctx));
                });
                ctx.notify();
            }
            EditorAndCodeReviewPageAction::ToggleFormatOnSave => {
                CodeSettings::handle(ctx).update(ctx, |settings, ctx| {
                    report_if_error!(settings.format_on_save.toggle_and_save_value(ctx));
                });
                ctx.notify();
            }
            EditorAndCodeReviewPageAction::ToggleAutoSave => {
                CodeSettings::handle(ctx).update(ctx, |settings, ctx| {
                    report_if_error!(settings.auto_save.toggle_and_save_value(ctx));
                });
                ctx.notify();
            }
            EditorAndCodeReviewPageAction::ToggleCodeEditorSetting(toggle) => {
                CodeSettings::handle(ctx).update(ctx, |settings, ctx| toggle.toggle(settings, ctx));
                ctx.notify();
            }
            EditorAndCodeReviewPageAction::SetCodeEditorLineNumberMode(mode) => {
                AppEditorSettings::handle(ctx).update(ctx, |editor_settings, ctx| {
                    report_if_error!(
                        editor_settings
                            .code_editor_line_number_mode
                            .set_value(*mode, ctx)
                    );
                    ctx.notify();
                });
            }
        }
    }
}

impl SettingsPageMeta for EditorAndCodeReviewPageView {
    fn section() -> SettingsSection {
        SettingsSection::Code
    }

    fn on_page_selected(&mut self, _: bool, ctx: &mut ViewContext<Self>) {
        self.language_servers
            .update(ctx, |view, ctx| view.refresh_language_servers(ctx));
    }

    fn update_filter(&mut self, query: &str, ctx: &mut ViewContext<Self>) -> MatchData {
        self.page.update_filter(query, ctx)
    }

    fn should_render(&self, _ctx: &AppContext) -> bool {
        true
    }

    fn scroll_to_widget(&mut self, widget_id: &'static str) {
        self.page.scroll_to_widget(widget_id)
    }

    fn clear_highlighted_widget(&mut self) {
        self.page.clear_highlighted_widget();
    }
}

impl From<ViewHandle<EditorAndCodeReviewPageView>> for SettingsPageViewHandle {
    fn from(view_handle: ViewHandle<EditorAndCodeReviewPageView>) -> Self {
        SettingsPageViewHandle::EditorAndCodeReview(view_handle)
    }
}

pub fn init_actions_from_parent_view<T: Action + Clone>(
    app: &mut AppContext,
    context: &ContextPredicate,
    builder: fn(SettingsAction) -> T,
) {
    let code_editor_toggles = all::<CodeEditorToggle>().map(|toggle| {
        ToggleSettingActionPair::new(
            toggle.name(),
            builder(SettingsAction::EditorAndCodeReview(
                EditorAndCodeReviewPageAction::ToggleCodeEditorSetting(toggle),
            )),
            context,
            toggle.context_flag(),
        )
    });
    ToggleSettingActionPair::add_toggle_setting_action_pairs_as_bindings(
        vec![
            ToggleSettingActionPair::new(
                "project explorer",
                builder(SettingsAction::EditorAndCodeReview(
                    EditorAndCodeReviewPageAction::ToggleProjectExplorer,
                )),
                context,
                flags::SHOW_PROJECT_EXPLORER,
            ),
            ToggleSettingActionPair::new(
                "global file search",
                builder(SettingsAction::EditorAndCodeReview(
                    EditorAndCodeReviewPageAction::ToggleGlobalSearch,
                )),
                context,
                flags::SHOW_GLOBAL_SEARCH,
            ),
            ToggleSettingActionPair::new(
                "show hidden files in project explorer",
                builder(SettingsAction::EditorAndCodeReview(
                    EditorAndCodeReviewPageAction::ToggleShowHiddenFiles,
                )),
                context,
                flags::SHOW_HIDDEN_FILES,
            ),
        ]
        .into_iter()
        .chain(code_editor_toggles)
        .collect(),
        app,
    );
}

struct LanguageServersEmbedWidget;

impl SettingsWidget for LanguageServersEmbedWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "language server language servers lsp formatter linter restart restart server reinstall install installed not installed available for download disable for this project view logs logs error initialized folders repository folder project"
    }

    fn render(
        &self,
        view: &Self::View,
        _appearance: &Appearance,
        _app: &AppContext,
    ) -> Box<dyn Element> {
        warpui::elements::ChildView::new(&view.language_servers).finish()
    }
}

/// A switch for one of the code editor's reading or saving settings.
struct CodeEditorToggleWidget {
    toggle: CodeEditorToggle,
    switch_state: SwitchStateHandle,
}

impl SettingsWidget for CodeEditorToggleWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        self.toggle.search_terms()
    }

    fn render(
        &self,
        _view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let toggle = self.toggle;
        render_body_item::<EditorAndCodeReviewPageAction>(
            toggle.label().into(),
            None,
            LocalOnlyIconState::Hidden,
            ToggleState::Enabled,
            appearance,
            appearance
                .ui_builder()
                .switch(self.switch_state.clone())
                .check(toggle.is_on(CodeSettings::as_ref(app)))
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(
                        EditorAndCodeReviewPageAction::ToggleCodeEditorSetting(toggle),
                    );
                })
                .finish(),
            Some(toggle.description().into()),
        )
    }
}

#[cfg(feature = "local_fs")]
struct ExternalEditorCodeWidget;

#[cfg(feature = "local_fs")]
impl SettingsWidget for ExternalEditorCodeWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "code editor open files markdown AI conversations layout pane tab"
    }

    fn render(
        &self,
        view: &Self::View,
        _appearance: &Appearance,
        _app: &AppContext,
    ) -> Box<dyn Element> {
        if let Some(editor_view) = &view.external_editor_view {
            ChildView::new(editor_view).finish()
        } else {
            Empty::new().finish()
        }
    }
}

#[derive(Default)]
struct ProjectExplorerToggleWidget {
    switch_state: SwitchStateHandle,
}

impl SettingsWidget for ProjectExplorerToggleWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "project explorer file tree left panel tools"
    }

    fn render(
        &self,
        _view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let code_settings = CodeSettings::as_ref(app);

        render_body_item::<EditorAndCodeReviewPageAction>(
            "Project explorer".into(),
            None,
            LocalOnlyIconState::Hidden,
            ToggleState::Enabled,
            appearance,
            appearance
                .ui_builder()
                .switch(self.switch_state.clone())
                .check(*code_settings.show_project_explorer)
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(EditorAndCodeReviewPageAction::ToggleProjectExplorer);
                })
                .finish(),
            Some(
                "Adds an IDE-style project explorer / file tree to the left side tools panel."
                    .into(),
            ),
        )
    }
}

#[derive(Default)]
struct GlobalSearchToggleWidget {
    switch_state: SwitchStateHandle,
}

impl SettingsWidget for GlobalSearchToggleWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "global search file search left panel tools"
    }

    fn render(
        &self,
        _view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let code_settings = CodeSettings::as_ref(app);

        render_body_item::<EditorAndCodeReviewPageAction>(
            "Global file search".into(),
            None,
            LocalOnlyIconState::Hidden,
            ToggleState::Enabled,
            appearance,
            appearance
                .ui_builder()
                .switch(self.switch_state.clone())
                .check(*code_settings.show_global_search)
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(EditorAndCodeReviewPageAction::ToggleGlobalSearch);
                })
                .finish(),
            Some("Adds global file search to the left side tools panel.".into()),
        )
    }
}

#[derive(Default)]
struct ShowHiddenFilesToggleWidget {
    switch_state: SwitchStateHandle,
}

impl SettingsWidget for ShowHiddenFilesToggleWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "show hidden files dotfiles project explorer file tree"
    }

    fn render(
        &self,
        _view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let code_settings = CodeSettings::as_ref(app);

        render_body_item::<EditorAndCodeReviewPageAction>(
            "Show hidden files in project explorer".into(),
            None,
            LocalOnlyIconState::Hidden,
            ToggleState::Enabled,
            appearance,
            appearance
                .ui_builder()
                .switch(self.switch_state.clone())
                .check(*code_settings.show_hidden_files)
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(EditorAndCodeReviewPageAction::ToggleShowHiddenFiles);
                })
                .finish(),
            Some(
                "Show dotfiles and hidden files (starting with .) in the project explorer.".into(),
            ),
        )
    }
}

#[derive(Default)]
struct FormatOnSaveToggleWidget {
    switch_state: SwitchStateHandle,
}

impl SettingsWidget for FormatOnSaveToggleWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "format on save lsp language server formatting reformat editor"
    }

    fn render(
        &self,
        _view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let code_settings = CodeSettings::as_ref(app);

        render_body_item::<EditorAndCodeReviewPageAction>(
            "Format on save (requires an active language server)".into(),
            None,
            LocalOnlyIconState::Hidden,
            ToggleState::Enabled,
            appearance,
            appearance
                .ui_builder()
                .switch(self.switch_state.clone())
                .check(*code_settings.format_on_save)
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(EditorAndCodeReviewPageAction::ToggleFormatOnSave);
                })
                .finish(),
            Some(
                "Only applies when a language server is active for the file. Automatically formats the file with the language server on save; other LSP features (hover, go-to-definition, references, diagnostics) are unaffected."
                    .into(),
            ),
        )
    }
}

#[derive(Default)]
struct AutoSaveToggleWidget {
    switch_state: SwitchStateHandle,
}

impl SettingsWidget for AutoSaveToggleWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "auto save autosave automatically save editor files on type focus"
    }

    fn render(
        &self,
        _view: &Self::View,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let code_settings = CodeSettings::as_ref(app);

        render_body_item::<EditorAndCodeReviewPageAction>(
            "Auto save".into(),
            None,
            LocalOnlyIconState::Hidden,
            ToggleState::Enabled,
            appearance,
            appearance
                .ui_builder()
                .switch(self.switch_state.clone())
                .check(*code_settings.auto_save)
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(EditorAndCodeReviewPageAction::ToggleAutoSave);
                })
                .finish(),
            Some(
                "Automatically saves changes in the Coconut text editor as you type and when the editor loses focus."
                    .into(),
            ),
        )
    }
}

#[derive(Default)]
struct CodeEditorLineNumberModeWidget {}

impl SettingsWidget for CodeEditorLineNumberModeWidget {
    type View = EditorAndCodeReviewPageView;

    fn search_terms(&self) -> &str {
        "line number numbers relative line vim gutter code editor"
    }

    fn render(
        &self,
        view: &Self::View,
        appearance: &Appearance,
        _app: &AppContext,
    ) -> Box<dyn Element> {
        render_dropdown_item(
            appearance,
            "Code editor line numbers:",
            None,
            None,
            LocalOnlyIconState::Hidden,
            None,
            &view.code_editor_line_number_mode_dropdown,
        )
    }
}
