use crate::TrustedProxyMode;
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct FlyAccountConfig {
    pub challenge_seconds: u64,
    pub max_form_bytes: usize,
    pub max_credential_bytes: usize,
    /// 登录限流的来源判定。只有入口代理改写 X-Forwarded-For 时才开 `forwarded_headers`，
    /// 否则客户端能自报来源绕开按来源计数。
    pub trusted_proxy: TrustedProxyMode,
}

impl ConfigSection for FlyAccountConfig {
    const NAMESPACE: &'static str = "fly.accounts";

    fn defaults() -> Value {
        json!({
            "challenge_seconds": 300,
            "max_form_bytes": 16384,
            "max_credential_bytes": 1024,
            "trusted_proxy": "disabled"
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if !(30..=900).contains(&self.challenge_seconds) {
            return Err(invalid("challenge_seconds must be between 30 and 900"));
        }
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

fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: FlyAccountConfig::NAMESPACE,
        message: message.to_string(),
    }
}
