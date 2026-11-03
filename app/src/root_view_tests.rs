use session_sharing_protocol::common::SessionId;
use warpui::platform::WindowStyle;
use warpui::{App, ViewHandle};

use super::{
    AuthOnboardingState, AuthOnboardingTarget, NewWorkspaceSource, RootView, WorkspaceArgs,
};
use crate::GlobalResourceHandles;

fn pending_workspace_args(app: &mut App) -> Box<WorkspaceArgs> {
    Box::new(WorkspaceArgs {
        global_resource_handles: GlobalResourceHandles::mock(app),
        workspace_setting: NewWorkspaceSource::Empty {
            previous_active_window: None,
            shell: None,
        },
    })
}

fn root_view_for_join_test(app: &mut App) -> ViewHandle<RootView> {
    crate::workspace::view::tests::initialize_app(app);
    let global_resource_handles = GlobalResourceHandles::mock(app);
    let (_, root_view) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
        RootView::new(
            global_resource_handles,
            NewWorkspaceSource::Empty {
                previous_active_window: None,
                shell: None,
            },
            ctx,
        )
    });
    root_view
}

fn act_join_shared_session(app: &mut App, root_view: &ViewHandle<RootView>, session_id: SessionId) {
    let handled = root_view.update(app, |root_view, ctx| {
        root_view.join_shared_session_in_existing_window(&session_id, ctx)
    });
    assert!(handled, "expected the link to be handled");
}

fn is_retargeted(args: &WorkspaceArgs, session_id: SessionId) -> bool {
    matches!(
        args.workspace_setting,
        NewWorkspaceSource::SharedSessionAsViewer { session_id: id } if id == session_id
    )
}

#[test]
fn join_shared_session_in_existing_window_retargets_pending_auth_workspace() {
    App::test((), |mut app| async move {
        let root_view = root_view_for_join_test(&mut app);
        let session_id = SessionId::new();

        let args = pending_workspace_args(&mut app);
        root_view.update(&mut app, |root_view, _| {
            root_view.auth_onboarding_state = AuthOnboardingState::Auth(args);
        });

        act_join_shared_session(&mut app, &root_view, session_id);
        app.read(|ctx| {
            let AuthOnboardingState::Auth(args) = &root_view.as_ref(ctx).auth_onboarding_state
            else {
                panic!("expected to remain in Auth");
            };
            assert!(is_retargeted(args, session_id));
        });
    });
}

#[test]
fn join_shared_session_in_existing_window_retargets_pending_sso_link_workspace() {
    App::test((), |mut app| async move {
        let root_view = root_view_for_join_test(&mut app);
        let session_id = SessionId::new();

        let target = AuthOnboardingTarget::Workspace(pending_workspace_args(&mut app));
        root_view.update(&mut app, |root_view, _| {
            root_view.auth_onboarding_state = AuthOnboardingState::NeedsSsoLink(target);
        });

        act_join_shared_session(&mut app, &root_view, session_id);
        app.read(|ctx| {
            let AuthOnboardingState::NeedsSsoLink(AuthOnboardingTarget::Workspace(args)) =
                &root_view.as_ref(ctx).auth_onboarding_state
            else {
                panic!("expected to remain in NeedsSsoLink with a pending workspace");
            };
            assert!(is_retargeted(args, session_id));
        });
    });
}
