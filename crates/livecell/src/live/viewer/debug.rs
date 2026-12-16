//! `Viewer` 的 Debug 输出：会话令牌只留脱敏标记，授权句柄只记有无，日志里不会带出凭据。

use super::Viewer;

impl std::fmt::Debug for Viewer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Viewer")
            .field("guard", &self.guard)
            .field("subject", &self.subject)
            .field("tenant", &self.tenant)
            .field(
                "auth_session",
                &self.auth_session.as_ref().map(|_| "[REDACTED]"),
            )
            .field("impersonator", &self.impersonator)
            .field("principal", &self.principal)
            .field("roles", &self.roles)
            .field("app_roles", &self.app_roles)
            .field("groups", &self.groups)
            .field("has_authorizer", &self.authorizer.is_some())
            .finish()
    }
}
