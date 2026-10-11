use crate::TrustedProxyMode;
use kxed_core::plugin::{PluginResult, ProcessLocalProbe};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Deserialize)]
pub struct FlyAccountConfig {
    /// 密码通过后等待第二因素的有效期。
    #[serde(with = "humantime_serde")]
    pub challenge_ttl: Duration,
    pub max_form_bytes: usize,
    pub max_credential_bytes: usize,
    /// 登录限流的来源判定，默认 `inherit` 跟随 `security.trusted_proxy.policy`。只有入口代理改写
    /// X-Forwarded-For 时才采信它，否则客户端能自报来源绕开按来源计数。
    pub trusted_proxy: TrustedProxyMode,
}

#[cfg(not(feature = "fly-database"))]
kxed_core::config_section!(FlyAccountConfig, plugins = [crate::FlyAccountPlugin]);
#[cfg(feature = "fly-database")]
kxed_core::config_section!(
    FlyAccountConfig,
    plugins = [crate::FlyAccountPlugin, crate::FlyDatabaseAccountPlugin]
);

impl ConfigSection for FlyAccountConfig {
    const NAMESPACE: &'static str = "fly.accounts";

    fn defaults() -> Value {
        json!({
            "challenge_ttl": "5m",
            "max_form_bytes": 16384,
            "max_credential_bytes": 1024,
            "trusted_proxy": TrustedProxyMode::DEFAULT
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "challenge_ttl",
            self.challenge_ttl,
            Duration::from_secs(30),
            Duration::from_secs(900),
        )?;
        if !(1024..=65536).contains(&self.max_form_bytes) {
            return Err(invalid("max_form_bytes must be between 1024 and 65536"));
        }
        if !(64..=4096).contains(&self.max_credential_bytes)
            || self.max_credential_bytes > self.max_form_bytes / 10
        {
            return Err(invalid("max_credential_bytes must be between 64 and 4096 and fit three URL-encoded credentials in max_form_bytes"));
        }
        Ok(())
    }
}

/// Fly 账户总是走 session 认证，AuthPlugin 的 cookie 约束对任何 FlyAccountPlugin 都成立；
/// 只按类型声明时预检据此判定，报文与 AuthPlugin 启动时的相同。
pub(crate) fn check_session_cookie(probe: &ProcessLocalProbe) -> PluginResult {
    let session = probe.config::<kxed_plugin_session::SessionConfig>()?;
    if !session.cookie.http_only || session.cookie.path != "/" {
        return Err("authentication requires an HTTP-only session cookie with path=/".into());
    }
    Ok(())
}

fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: FlyAccountConfig::NAMESPACE,
        message: message.to_string(),
    }
}
