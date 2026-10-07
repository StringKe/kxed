//! `livecell.forward.trusted_proxy` 与 `fly.accounts.trusted_proxy` 的来源判定。默认跟随
//! `security.trusted_proxy.policy`，三处对同一个入口代理只需配置一次。

use kxed_core::plugin::AppState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustedProxyMode {
    /// 跟随 SecurityPlugin 的策略；本进程没有注册 Security 时只认连接对端，残留的 `security` 段不算。
    #[default]
    Inherit,
    Peer,
    ForwardedHeaders,
}

impl TrustedProxyMode {
    pub(crate) const DEFAULT: &'static str = "inherit";

    /// 解析成是否采信 forwarded header。`security` 是 Security 策略是否采信，`None` 表示没有装载。
    pub fn trusts_forwarded(self, security: Option<bool>) -> bool {
        match self {
            Self::Inherit => security.unwrap_or(false),
            Self::Peer => false,
            Self::ForwardedHeaders => true,
        }
    }

    /// start 期解析一次，只读 SecurityPlugin 发布到 AppState 的策略；调用方 plugin
    /// 必须声明 `after::<SecurityPlugin>()`，否则 Security 后启动时会被当成未注册。
    pub(crate) fn resolve(self, state: &AppState) -> bool {
        self.trusts_forwarded(security_trusts_forwarded(state))
    }

    /// `inherit` 落到连接对端且无人显式选择：没有注册 SecurityPlugin，或它的 `trusted_proxy.policy`
    /// 未设置。显式的 `peer` 表示部署者确认客户端直连，不算未声明。
    pub(crate) fn undeclared(self, state: &AppState) -> bool {
        self == Self::Inherit && !security_declares_proxy(state)
    }
}

#[cfg(feature = "security")]
fn security_declares_proxy(state: &AppState) -> bool {
    crate::hardening::security_policy(state).is_some_and(|config| {
        config.trusted_proxy.policy != kxed_plugin_security::TrustedProxyPolicy::Unset
    })
}

#[cfg(not(feature = "security"))]
fn security_declares_proxy(_state: &AppState) -> bool {
    false
}

#[cfg(feature = "security")]
fn security_trusts_forwarded(state: &AppState) -> Option<bool> {
    crate::hardening::security_policy(state).map(|config| {
        config.trusted_proxy.policy == kxed_plugin_security::TrustedProxyPolicy::ForwardedHeaders
    })
}

#[cfg(not(feature = "security"))]
fn security_trusts_forwarded(_state: &AppState) -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::TrustedProxyMode;
    use kxed_core::plugin::AppState;

    #[test]
    fn inherit_trusts_only_the_peer_without_a_registered_security_plugin() {
        let state = AppState::default();
        assert!(!TrustedProxyMode::Inherit.resolve(&state));
        assert!(!TrustedProxyMode::Peer.resolve(&state));
        assert!(TrustedProxyMode::ForwardedHeaders.resolve(&state));
    }
}
