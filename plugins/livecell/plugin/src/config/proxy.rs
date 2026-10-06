//! `livecell.forward.trusted_proxy` 与 `fly.accounts.trusted_proxy` 的来源判定。默认跟随
//! `security.trusted_proxy.policy`，三处对同一个入口代理只需配置一次。

use kxed_core::plugin::{AppState, PluginResult};
use kxed_core::ConfigRepository;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustedProxyMode {
    /// 跟随 SecurityPlugin 的策略；本进程没有装载 Security 时只认连接对端。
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

    /// start 期解析一次：先读 SecurityPlugin 发布的策略，再读显式写下的 `security` 段，
    /// 与 plugin 的启动顺序无关。
    pub(crate) fn resolve(
        self,
        state: &AppState,
        repository: &ConfigRepository,
    ) -> PluginResult<bool> {
        if self != Self::Inherit {
            return Ok(self.trusts_forwarded(None));
        }
        Ok(self.trusts_forwarded(security_trusts_forwarded(state, repository)?))
    }
}

#[cfg(feature = "security")]
fn security_trusts_forwarded(
    state: &AppState,
    repository: &ConfigRepository,
) -> PluginResult<Option<bool>> {
    let policy = crate::hardening::security_policy(state, repository)?;
    Ok(policy.map(|config| {
        config.trusted_proxy.policy == kxed_plugin_security::TrustedProxyPolicy::ForwardedHeaders
    }))
}

#[cfg(not(feature = "security"))]
fn security_trusts_forwarded(
    _state: &AppState,
    _repository: &ConfigRepository,
) -> PluginResult<Option<bool>> {
    Ok(None)
}
