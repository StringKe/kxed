//! `livecell.*` 配置组的 typed section：默认值、范围与 fail-closed 校验的唯一 owner。

use kxed_core::{ConfigError, ConfigSection};
use std::time::Duration;

mod assets;
mod recovery;

pub use assets::AssetConfig;
pub use recovery::{LivecellSwitchMode, RecoveryConfig};

const LIVECELL_SECTION_NAMESPACE: &str = "livecell";

/// 校验失败必须带上命名空间，运维才知道是哪一段配置写错了。
fn config_error(message: impl Into<String>) -> ConfigError {
    ConfigError::Section {
        namespace: LIVECELL_SECTION_NAMESPACE,
        message: message.into(),
    }
}

const MIN_FORWARD_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_FORWARD_TIMEOUT: Duration = Duration::from_secs(30);
const BROWSER_COMMAND_TIMEOUT: Duration = Duration::from_secs(8);
const MIN_GONE_GRACE: Duration = Duration::from_millis(500);
const MAX_GONE_GRACE: Duration = Duration::from_secs(60);
const MIN_STREAM_WINDOW: usize = 1;
const MAX_STREAM_WINDOW: usize = 32;
const MIN_STREAM_BUDGET_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BUDGET_BYTES: usize = 512 * 1024 * 1024;
const MIN_MAX_IN_FLIGHT: usize = 1;
const MAX_MAX_IN_FLIGHT: usize = 1024;
const MIN_SOURCE_REQUESTS_PER_SECOND: usize = 1;
const MAX_SOURCE_REQUESTS_PER_SECOND: usize = 4096;
const MIN_CHANNEL_CAPACITY: usize = 1;
const MAX_CHANNEL_CAPACITY: usize = 65_536;
const MIN_CONNECTION_IDLE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONNECTION_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const MIN_PENDING_UPLOADS: usize = 1;
const MAX_PENDING_UPLOADS: usize = 4096;
const MIN_STORE_BYTES: usize = 4 * 1024;
const MAX_STORE_BYTES: usize = 4 * 1024 * 1024;

const DEFAULT_STORE_BYTES: usize = 256 * 1024;
const DEFAULT_STREAM_BUDGET_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[non_exhaustive]
pub struct ForwardConfig {
    #[serde(default)]
    pub enabled: LivecellSwitchMode,
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub gone_grace: Duration,
    pub stream_window: usize,
    pub stream_budget_bytes: usize,
    pub max_in_flight: usize,
    pub source_requests_per_second: usize,
    pub max_channels: usize,
    pub max_attachments: usize,
    #[serde(with = "kxed_duration")]
    pub connection_idle_timeout: Duration,
    pub max_pending_uploads: usize,
}

impl Default for ForwardConfig {
    fn default() -> Self {
        Self {
            enabled: LivecellSwitchMode::Auto,
            timeout: Duration::from_secs(5),
            gone_grace: Duration::from_secs(3),
            stream_window: 8,
            stream_budget_bytes: DEFAULT_STREAM_BUDGET_BYTES,
            max_in_flight: 256,
            source_requests_per_second: 32,
            max_channels: 4096,
            max_attachments: 4096,
            connection_idle_timeout: Duration::from_secs(30),
            max_pending_uploads: 256,
        }
    }
}

/// `kxed_livecell_session` cookie 的属性：默认 Secure，与 `session.cookie.secure` 默认值一致，只在明文 HTTP 开发环境关闭。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[non_exhaustive]
pub struct LivecellCookieConfig {
    pub secure: bool,
}

impl Default for LivecellCookieConfig {
    fn default() -> Self {
        Self { secure: true }
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct LivecellConfig {
    #[serde(default)]
    recovery: RecoveryConfig,
    #[serde(default)]
    forward: ForwardConfig,
    #[serde(default)]
    assets: AssetConfig,
    #[serde(default)]
    session_cookie: LivecellCookieConfig,
    /// 用户主动命令（站内导航、事件、表单）的默认传输通道；默认 `"http"`。
    #[serde(default)]
    command_transport: kxed_livecell::CommandTransport,
    /// 服务端实时推送的默认传输通道；默认 `"sse"`，可按需切为 `"websocket"` / `"webtransport"` / `"none"`。
    #[serde(default)]
    push_transport: kxed_livecell::PushTransport,
    /// Livecell 路由（页面、端点与 Fly 账户页）自带的 CSP；全站 CSP 不覆盖它。
    #[serde(default = "required_csp")]
    content_security_policy: String,
    /// `livecell.uploads` 归 `ObjectStoreUploadConfig` 校验，这里只接住整棵子树；未编译 `object-store` 时没有这个字段，写了这组键就启动失败。
    #[cfg(feature = "livecell-object-store")]
    #[serde(default, rename = "uploads")]
    _uploads: serde_json::Value,
}

fn required_csp() -> String {
    kxed_livecell::REQUIRED_CSP.to_string()
}

impl Default for LivecellConfig {
    fn default() -> Self {
        Self {
            recovery: RecoveryConfig::default(),
            forward: ForwardConfig::default(),
            assets: AssetConfig::default(),
            session_cookie: LivecellCookieConfig::default(),
            command_transport: kxed_livecell::CommandTransport::default(),
            push_transport: kxed_livecell::PushTransport::default(),
            content_security_policy: required_csp(),
            #[cfg(feature = "livecell-object-store")]
            _uploads: serde_json::Value::Null,
        }
    }
}

impl LivecellConfig {
    pub fn content_security_policy(&self) -> &str {
        &self.content_security_policy
    }

    pub fn session_cookie(&self) -> LivecellCookieConfig {
        self.session_cookie
    }

    pub fn command_transport(&self) -> kxed_livecell::CommandTransport {
        self.command_transport
    }

    pub fn push_transport(&self) -> kxed_livecell::PushTransport {
        self.push_transport
    }

    pub fn recovery(&self) -> RecoveryConfig {
        self.recovery
    }

    pub fn forward(&self) -> ForwardConfig {
        self.forward
    }

    pub fn assets(&self) -> &AssetConfig {
        &self.assets
    }

    fn validate_range_duration(
        &self,
        field: &str,
        value: Duration,
        min: Duration,
        max: Duration,
    ) -> Result<(), ConfigError> {
        if value < min || value > max {
            return Err(config_error(format!(
                "{field} must be between {min:?} and {max:?}"
            )));
        }
        Ok(())
    }

    fn validate_range_usize(
        &self,
        field: &str,
        value: usize,
        min: usize,
        max: usize,
    ) -> Result<(), ConfigError> {
        if value < min || value > max {
            return Err(config_error(format!("{field} must be in {min}..={max}")));
        }
        Ok(())
    }
}

#[cfg(all(feature = "livecell-fly", not(feature = "livecell-fly-seaorm")))]
kxed_core::config_section!(
    LivecellConfig,
    owners = [
        crate::livecell::LivecellPlugin,
        crate::livecell::FlyAccountPlugin
    ]
);
#[cfg(feature = "livecell-fly-seaorm")]
kxed_core::config_section!(
    LivecellConfig,
    owners = [
        crate::livecell::LivecellPlugin,
        crate::livecell::FlyAccountPlugin,
        crate::livecell::FlyDatabaseAccountPlugin
    ]
);
#[cfg(not(feature = "livecell-fly"))]
kxed_core::config_section!(LivecellConfig, owners = [crate::livecell::LivecellPlugin]);

impl ConfigSection for LivecellConfig {
    const NAMESPACE: &'static str = LIVECELL_SECTION_NAMESPACE;

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "recovery": {
                "enabled": "auto",
                "max_store_bytes": DEFAULT_STORE_BYTES
            },
            "forward": {
                "enabled": "auto",
                "timeout": "5s",
                "gone_grace": "3s",
                "stream_window": 8,
                "stream_budget_bytes": DEFAULT_STREAM_BUDGET_BYTES,
                "max_in_flight": 256,
                "source_requests_per_second": 32,
                "max_channels": 4096,
                "max_attachments": 4096,
                "connection_idle_timeout": "30s",
                "max_pending_uploads": 256
            },
            "assets": {
                "local_dir": "",
                "publish_dir": "",
                "base_url": ""
            },
            "session_cookie": {
                "secure": true
            },
            "command_transport": "http",
            "push_transport": "sse",
            "content_security_policy": kxed_livecell::REQUIRED_CSP
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.validate_range_usize(
            "recovery.max_store_bytes",
            self.recovery.max_store_bytes,
            MIN_STORE_BYTES,
            MAX_STORE_BYTES,
        )?;
        self.validate_range_duration(
            "forward.timeout",
            self.forward.timeout,
            MIN_FORWARD_TIMEOUT,
            MAX_FORWARD_TIMEOUT,
        )?;
        if self.forward.timeout >= BROWSER_COMMAND_TIMEOUT {
            return Err(config_error(format!(
                "forward.timeout must stay below the browser command timeout {BROWSER_COMMAND_TIMEOUT:?}"
            )));
        }
        self.validate_range_duration(
            "forward.gone_grace",
            self.forward.gone_grace,
            MIN_GONE_GRACE,
            MAX_GONE_GRACE,
        )?;
        self.validate_range_usize(
            "forward.stream_window",
            self.forward.stream_window,
            MIN_STREAM_WINDOW,
            MAX_STREAM_WINDOW,
        )?;
        self.validate_range_usize(
            "forward.stream_budget_bytes",
            self.forward.stream_budget_bytes,
            MIN_STREAM_BUDGET_BYTES,
            MAX_STREAM_BUDGET_BYTES,
        )?;
        self.validate_range_usize(
            "forward.max_in_flight",
            self.forward.max_in_flight,
            MIN_MAX_IN_FLIGHT,
            MAX_MAX_IN_FLIGHT,
        )?;
        self.validate_range_usize(
            "forward.source_requests_per_second",
            self.forward.source_requests_per_second,
            MIN_SOURCE_REQUESTS_PER_SECOND,
            MAX_SOURCE_REQUESTS_PER_SECOND,
        )?;
        self.validate_range_usize(
            "forward.max_channels",
            self.forward.max_channels,
            MIN_CHANNEL_CAPACITY,
            MAX_CHANNEL_CAPACITY,
        )?;
        self.validate_range_usize(
            "forward.max_attachments",
            self.forward.max_attachments,
            MIN_CHANNEL_CAPACITY,
            MAX_CHANNEL_CAPACITY,
        )?;
        self.validate_range_duration(
            "forward.connection_idle_timeout",
            self.forward.connection_idle_timeout,
            MIN_CONNECTION_IDLE_TIMEOUT,
            MAX_CONNECTION_IDLE_TIMEOUT,
        )?;
        self.validate_range_usize(
            "forward.max_pending_uploads",
            self.forward.max_pending_uploads,
            MIN_PENDING_UPLOADS,
            MAX_PENDING_UPLOADS,
        )?;
        if axum::http::HeaderValue::from_str(&self.content_security_policy).is_err()
            || self.content_security_policy.trim().is_empty()
        {
            return Err(config_error(
                "content_security_policy must be a non-empty header value",
            ));
        }
        self.assets.validate()
    }
}

#[cfg(test)]
mod tests;
