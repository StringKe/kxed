use kxed_core::ConfigError;
use serde::Deserialize;
use std::time::Duration;

pub const DEFAULT_REVOCATION_CACHE_TTL_SECS: u64 = 15;
pub const DEFAULT_REVOCATION_TIMEOUT_MS: u64 = 1_500;
const MAX_REVOCATION_CACHE_TTL_SECS: u64 = 3_600;
const MIN_REVOCATION_TIMEOUT_MS: u64 = 50;
const MAX_REVOCATION_TIMEOUT_MS: u64 = 30_000;

/// 无状态 SSO 吊销校验模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SsoRevocationMode {
    /// 检测到 `MeshPlugin` 时自动启用 Hub RPC/推送与 Spoke 校验；无 `MeshPlugin` 时保持兼容并记告警。
    #[default]
    Auto,
    /// 强制要求 `MeshPlugin` 就绪，缺失时启动失败（fail-closed）。
    Mesh,
    /// 显式关闭（仅用于无 Mesh 的单机测试）。
    Off,
}

/// Hub 不可达或 RPC 超时（且本地 active 缓存已过期）时的降级策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SsoUnavailablePolicy {
    /// 默认拒绝（fail-closed）：15s 缓存可吸收 Hub 秒级滚动重启，超过 TTL 失联则安全拒绝。
    #[default]
    FailClosed,
    /// 放行（fail-open）：仅在明确允许失联期间延后吊销生效时选用。
    FailOpen,
}

/// 无状态 SSO 跨应用退出与吊销校验配置，挂载在 `[fly.accounts.sso.revocation]`。
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default)]
#[non_exhaustive]
pub struct FlySsoRevocationConfig {
    pub mode: SsoRevocationMode,
    /// Hub 在 Mesh 中的 peer 名称；省略时优先复用 `[auth.sync].hub_peer`，再回退 `"hub"`。
    pub hub_peer: Option<String>,
    /// Active 判定缓存秒数（默认 15s），也是 Push 丢失时的最坏生效延迟上界。
    pub cache_ttl_secs: u64,
    /// 单次 Mesh RPC 超时毫秒数（默认 1500ms）。
    pub timeout_ms: u64,
    /// Hub 不可达且缓存过期时的策略（默认 `fail_closed`）。
    pub on_hub_unavailable: SsoUnavailablePolicy,
}

impl Default for FlySsoRevocationConfig {
    fn default() -> Self {
        Self {
            mode: SsoRevocationMode::Auto,
            hub_peer: None,
            cache_ttl_secs: DEFAULT_REVOCATION_CACHE_TTL_SECS,
            timeout_ms: DEFAULT_REVOCATION_TIMEOUT_MS,
            on_hub_unavailable: SsoUnavailablePolicy::FailClosed,
        }
    }
}

impl FlySsoRevocationConfig {
    pub fn with_mode(mut self, mode: SsoRevocationMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn with_hub_peer(mut self, peer: impl Into<String>) -> Self {
        self.hub_peer = Some(peer.into());
        self
    }

    pub fn with_cache_ttl(mut self, ttl: Duration) -> Self {
        self.cache_ttl_secs = ttl.as_secs();
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout_ms = timeout.as_millis().min(u128::from(u64::MAX)) as u64;
        self
    }

    pub fn with_on_hub_unavailable(mut self, policy: SsoUnavailablePolicy) -> Self {
        self.on_hub_unavailable = policy;
        self
    }

    pub fn cache_ttl(&self) -> Duration {
        Duration::from_secs(self.cache_ttl_secs)
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(peer) = self.hub_peer.as_deref() {
            if peer.trim().is_empty() || peer.chars().any(char::is_control) {
                return Err(ConfigError::section(
                    "fly.accounts",
                    "sso.revocation.hub_peer must be a non-empty peer slug",
                ));
            }
        }
        if self.cache_ttl_secs > MAX_REVOCATION_CACHE_TTL_SECS {
            return Err(ConfigError::section(
                "fly.accounts",
                format!("sso.revocation.cache_ttl_secs must be <= {MAX_REVOCATION_CACHE_TTL_SECS}"),
            ));
        }
        if !(MIN_REVOCATION_TIMEOUT_MS..=MAX_REVOCATION_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(ConfigError::section(
                "fly.accounts",
                format!(
                    "sso.revocation.timeout_ms must be between {MIN_REVOCATION_TIMEOUT_MS} and {MAX_REVOCATION_TIMEOUT_MS}"
                ),
            ));
        }
        Ok(())
    }
}
