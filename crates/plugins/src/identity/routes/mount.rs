//! OAuth 与 Passkey 端点的挂载条件，以及匿名放行清单。两者共用同一组条件，没有挂载的端点不会被匿名放行。

use super::http::join_prefix;
use super::{IdentityRoutes, RouteSlot};
use kxed_core::http::Method;

impl IdentityRoutes {
    /// 返回允许匿名访问的公开认证路径清单（不包含 `/me`、`/sessions`、`/api-keys` 等需鉴权端点）。
    pub fn public_anonymous_paths(&self) -> Vec<(Method, String)> {
        let policy = self.handle.policy();
        let sess = self.handle.session_policy_for_realm(&self.realm_id);
        let join = |tail: &str| join_prefix(&self.prefix, tail);
        let mut paths = vec![
            (Method::POST, join("/register")),
            (Method::POST, join("/login")),
            (Method::POST, join("/mfa/verify")),
            (Method::POST, join("/required-action/complete")),
            (Method::POST, join("/session/exchange")),
            (Method::POST, join("/password/reset")),
        ];
        if sess.guest.enabled {
            paths.push((Method::POST, join("/guest")));
        }
        if self.mounts_passkey(RouteSlot::PasskeyLogin) {
            paths.push((Method::POST, join("/passkey/login")));
        }
        if policy.credentials.otp.enabled {
            paths.push((Method::POST, join("/otp/send")));
            paths.push((Method::POST, join("/otp/verify")));
        }
        paths
    }

    /// 返回允许匿名访问的 OAuth 公开前缀（仅覆盖 `/oauth` 入口，不放开其他受保护路由）。没有挂载 OAuth 时为 `None`。
    pub fn public_oauth_prefix(&self) -> Option<String> {
        self.mounts_oauth()
            .then(|| join_prefix(&self.prefix, "/oauth"))
    }

    /// 默认回调靠验证器确认身份；没有验证器时，只有应用覆写了回调才挂载。
    pub(super) fn mounts_oauth(&self) -> bool {
        self.handle.policy().credentials.oauth.enabled
            && (self.handle.oauth_verifier.is_some()
                || self.overrides.contains_key(&RouteSlot::OAuthCallback))
    }

    /// 没有验证器时，只挂载应用覆写了的那一个 Passkey 端点。
    pub(super) fn mounts_passkey(&self, slot: RouteSlot) -> bool {
        self.handle.policy().credentials.passkey.enabled
            && (self.handle.passkey_verifier.is_some() || self.overrides.contains_key(&slot))
    }

    /// 配置里明确用到、却因为缺验证器而没有挂载的登录方式。
    /// 两个开关默认就是开的，单凭开关分不出应用要不要用，所以只看提供商规则与 Realm 的 `passkey` 配置。
    pub(super) fn unmounted_for_lack_of_verifier(&self) -> Vec<&'static str> {
        let policy = self.handle.policy();
        let realm = policy.realm_config(&self.realm_id);
        let uses_provider = policy
            .identity_rules
            .iter()
            .chain(&realm.identity_rules)
            .any(|(name, rule)| {
                rule.enabled
                    && (matches!(name.as_str(), "google" | "apple" | "facebook")
                        || name.starts_with("oidc"))
            });
        let mut missing = Vec::new();
        if policy.credentials.oauth.enabled && uses_provider && !self.mounts_oauth() {
            missing.push("oauth");
        }
        if policy.credentials.passkey.enabled
            && realm.passkey.is_some()
            && !self.mounts_passkey(RouteSlot::PasskeyLogin)
        {
            missing.push("passkey");
        }
        missing
    }
}
