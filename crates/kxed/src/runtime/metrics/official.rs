use super::super::types::Runtime;

impl Runtime {
    /// 启用对应 facade feature 时 family 始终输出；plugin 未注册时用 idle 文本占位。
    pub(super) fn render_official_plugin_metrics(&self, output: &mut String) {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        self.render_security_metrics(output);
        self.render_session_metrics(output);
        self.render_auth_metrics(output);
        self.render_authz_metrics(output);
        self.render_cache_metrics(output);
        self.render_i18n_metrics(output);
    }

    #[cfg(not(feature = "i18n"))]
    fn render_i18n_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "i18n")]
    fn render_i18n_metrics(&self, output: &mut String) {
        use crate::plugins::i18n::{render_metrics, I18n};
        output.push_str(&render_metrics(self.plugin_state.get::<I18n>().as_deref()));
    }

    #[cfg(not(feature = "cache"))]
    fn render_cache_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "cache")]
    fn render_cache_metrics(&self, output: &mut String) {
        use crate::plugins::cache::CacheScope;
        output.push_str(
            &self
                .plugin_state
                .get::<CacheScope>()
                .map_or_else(CacheScope::idle_metrics, |scope| scope.render_metrics()),
        );
    }

    #[cfg(not(feature = "auth"))]
    fn render_auth_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "auth")]
    fn render_auth_metrics(&self, output: &mut String) {
        use crate::plugins::auth::AuthMetrics;
        output.push_str(
            &self
                .plugin_state
                .get::<AuthMetrics>()
                .map_or_else(AuthMetrics::idle_metrics, |metrics| {
                    metrics.render_metrics()
                }),
        );
    }

    #[cfg(not(feature = "security"))]
    fn render_security_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "security")]
    fn render_security_metrics(&self, output: &mut String) {
        use crate::plugins::security::SecurityMetrics;
        output.push_str(
            &self
                .plugin_state
                .get::<SecurityMetrics>()
                .map_or_else(SecurityMetrics::idle_metrics, |metrics| {
                    metrics.render_metrics()
                }),
        );
    }

    #[cfg(not(feature = "session"))]
    fn render_session_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "session")]
    fn render_session_metrics(&self, output: &mut String) {
        use crate::plugins::session::{SessionMetrics, SessionStoreScope};
        output.push_str(
            &self
                .plugin_state
                .get::<SessionMetrics>()
                .map_or_else(SessionMetrics::idle_metrics, |metrics| {
                    metrics.render_metrics()
                }),
        );
        output.push_str(
            &self
                .plugin_state
                .get::<SessionStoreScope>()
                .map_or_else(SessionStoreScope::idle_metrics, |scope| {
                    scope.render_metrics()
                }),
        );
    }

    #[cfg(not(feature = "authz"))]
    fn render_authz_metrics(&self, _output: &mut String) {}

    #[cfg(feature = "authz")]
    fn render_authz_metrics(&self, output: &mut String) {
        use crate::plugins::authz::AuthorizationMetrics;
        output.push_str(
            &self
                .plugin_state
                .get::<AuthorizationMetrics>()
                .map_or_else(AuthorizationMetrics::idle_metrics, |metrics| {
                    metrics.render_metrics()
                }),
        );
    }
}
