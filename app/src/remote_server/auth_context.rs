use remote_server::auth::RemoteServerAuthContext;
use warpui::r#async::BoxFuture;

/// Identity key shared by every remote-server connection; there is no login, so all
/// connections from this app belong to the same local identity.
const LOCAL_IDENTITY_KEY: &str = "local";

/// Builds the auth-free context used by remote-server connections: no token, no user.
pub fn local_auth_context(crash_reporting_enabled: bool) -> RemoteServerAuthContext {
    RemoteServerAuthContext::new(
        || -> BoxFuture<'static, Option<String>> { Box::pin(async { None }) },
        || LOCAL_IDENTITY_KEY.to_owned(),
        String::new(),
        String::new(),
        crash_reporting_enabled,
    )
}
