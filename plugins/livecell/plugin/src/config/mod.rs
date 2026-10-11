//! `livecell.*` 配置组的 typed section：默认值、范围与 fail-closed 校验的唯一 owner。

use kxed_core::{ConfigError, ConfigSection};
use std::time::Duration;

mod assets;
mod i18n;
mod proxy;
mod recovery;

pub use assets::AssetSettings;
pub use i18n::I18nSettings;
pub use proxy::TrustedProxyMode;
pub use recovery::{RecoverySettings, SwitchMode};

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
const MIN_MAX_INFLIGHT: usize = 1;
const MAX_MAX_INFLIGHT: usize = 1024;
const MIN_SOURCE_RPS: usize = 1;
const MAX_SOURCE_RPS: usize = 4096;
const MIN_CHANNEL_CAPACITY: usize = 1;
const MAX_CHANNEL_CAPACITY: usize = 65_536;
const MIN_CONNECTION_TTL: Duration = Duration::from_secs(5);
const MAX_CONNECTION_TTL: Duration = Duration::from_secs(300);
const MIN_PENDING_UPLOADS: usize = 1;
const MAX_PENDING_UPLOADS: usize = 4096;
const MIN_STORE_BYTES: usize = 4 * 1024;
const MAX_STORE_BYTES: usize = 4 * 1024 * 1024;

const DEFAULT_STORE_BYTES: usize = 256 * 1024;
const DEFAULT_STREAM_BUDGET_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct ForwardSettings {
    #[serde(default)]
    pub enabled: SwitchMode,
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
    #[serde(with = "humantime_serde")]
    pub gone_grace: Duration,
    pub stream_window: usize,
    pub stream_budget_bytes: usize,
    pub max_inflight: usize,
    pub source_rps: usize,
    pub max_channels: usize,
    pub max_attachments: usize,
    #[serde(with = "humantime_serde")]
    pub connection_ttl: Duration,
    pub max_pending_uploads: usize,
    #[serde(default)]
    pub trusted_proxy: TrustedProxyMode,
}

impl Default for ForwardSettings {
    fn default() -> Self {
        Self {
            enabled: SwitchMode::Auto,
            timeout: Duration::from_secs(5),
            gone_grace: Duration::from_secs(3),
            stream_window: 8,
            stream_budget_bytes: DEFAULT_STREAM_BUDGET_BYTES,
            max_inflight: 256,
            source_rps: 32,
            max_channels: 4096,
            max_attachments: 4096,
            connection_ttl: Duration::from_secs(30),
            max_pending_uploads: 256,
            trusted_proxy: TrustedProxyMode::Inherit,
        }
    }
}

/// `kxed_livecell_session` cookie 的属性：默认 Secure，与 `session.cookie.secure` 的默认一致；
/// 只在明文 HTTP 开发环境关闭。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct SessionCookieSettings {
    pub secure: bool,
}

impl Default for SessionCookieSettings {
    fn default() -> Self {
        Self { secure: true }
    }
}

#[derive(Debug, serde::Deserialize)]
pub struct LivecellSection {
    #[serde(default)]
    recovery: RecoverySettings,
    #[serde(default)]
    forward: ForwardSettings,
    #[serde(default)]
    assets: AssetSettings,
    #[serde(default)]
    session_cookie: SessionCookieSettings,
    #[serde(default)]
    i18n: I18nSettings,
    /// Livecell 路由（页面、端点与 Fly 账户页）自带的 CSP；全站 CSP 不覆盖它。
    #[serde(default = "required_csp")]
    content_security_policy: String,
    /// `livecell.uploads` 归 `ObjectStoreUploadSettings` 校验，这里只接住整棵子树；
    /// 未编译 `upload-object-store` 时没有这个字段，写了这组键就启动失败。
    #[cfg(feature = "upload-object-store")]
    #[serde(default, rename = "uploads")]
    _uploads: serde_json::Value,
}

fn required_csp() -> String {
    kxed_livecell::REQUIRED_CSP.to_string()
}

impl Default for LivecellSection {
    fn default() -> Self {
        Self {
            recovery: RecoverySettings::default(),
            forward: ForwardSettings::default(),
            assets: AssetSettings::default(),
            session_cookie: SessionCookieSettings::default(),
            i18n: I18nSettings::default(),
            content_security_policy: required_csp(),
            #[cfg(feature = "upload-object-store")]
            _uploads: serde_json::Value::Null,
        }
    }
}

impl LivecellSection {
    pub fn i18n(&self) -> &I18nSettings {
        &self.i18n
    }

    pub fn content_security_policy(&self) -> &str {
        &self.content_security_policy
    }

    pub fn session_cookie(&self) -> SessionCookieSettings {
        self.session_cookie
    }

    pub fn recovery(&self) -> RecoverySettings {
        self.recovery
    }

    pub fn forward(&self) -> ForwardSettings {
        self.forward
    }

    pub fn assets(&self) -> &AssetSettings {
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

#[cfg(all(feature = "fly", not(feature = "fly-database")))]
kxed_core::config_section!(
    LivecellSection,
    plugins = [crate::LivecellPlugin, crate::FlyAccountPlugin]
);
#[cfg(feature = "fly-database")]
kxed_core::config_section!(
    LivecellSection,
    plugins = [
        crate::LivecellPlugin,
        crate::FlyAccountPlugin,
        crate::FlyDatabaseAccountPlugin
    ]
);
#[cfg(not(feature = "fly"))]
kxed_core::config_section!(LivecellSection, plugins = [crate::LivecellPlugin]);

impl ConfigSection for LivecellSection {
    const NAMESPACE: &'static str = LIVECELL_SECTION_NAMESPACE;

    fn defaults() -> serde_json::Value {
        serde_json::json!({
            "recovery": {
                "mode": "auto",
                "max_store_bytes": DEFAULT_STORE_BYTES
            },
            "forward": {
                "enabled": "auto",
                "timeout": "5s",
                "gone_grace": "3s",
                "stream_window": 8,
                "stream_budget_bytes": DEFAULT_STREAM_BUDGET_BYTES,
                "max_inflight": 256,
                "source_rps": 32,
                "max_channels": 4096,
                "max_attachments": 4096,
                "connection_ttl": "30s",
                "max_pending_uploads": 256,
                "trusted_proxy": TrustedProxyMode::DEFAULT
            },
            "assets": {
                "local_dir": "",
                "publish_dir": "",
                "base_url": ""
            },
            "session_cookie": {
                "secure": true
            },
            "i18n": I18nSettings::defaults(),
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
            "forward.max_inflight",
            self.forward.max_inflight,
            MIN_MAX_INFLIGHT,
            MAX_MAX_INFLIGHT,
        )?;
        self.validate_range_usize(
            "forward.source_rps",
            self.forward.source_rps,
            MIN_SOURCE_RPS,
            MAX_SOURCE_RPS,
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
            "forward.connection_ttl",
            self.forward.connection_ttl,
            MIN_CONNECTION_TTL,
            MAX_CONNECTION_TTL,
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
        self.i18n.validate()?;
        self.assets.validate()
    }
}

#[cfg(test)]
mod tests;
