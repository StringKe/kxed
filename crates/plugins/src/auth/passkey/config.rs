use url::Url;
use uuid::Uuid;
use webauthn_rs::{Webauthn, WebauthnBuilder};

/// 从业务 `subject` 确定性派生 WebAuthn `user.id`（UUIDv5）所用命名空间，
/// 避免额外占表存 UUID 列，同时保证同一账户在 1Password / iCloud 钥匙串中的 `user.id` 稳定一致。
const KXED_PASSKEY_USER_NAMESPACE: Uuid = Uuid::from_bytes([
    0x6b, 0x78, 0x65, 0x64, 0x2d, 0x70, 0x61, 0x73, 0x73, 0x6b, 0x65, 0x79, 0x2d, 0x76, 0x31, 0x00,
]);

/// Passkey（WebAuthn / FIDO2）Relying Party 配置。
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PasskeyConfig {
    /// Relying Party ID（有效域名，如 `"example.com"` 或 `"localhost"`）。
    pub rp_id: String,
    /// Relying Party 展示名称（如 `"Acme Console"`）。
    pub rp_name: String,
    /// 主 Origin（如 `"https://example.com"` 或 `"http://localhost:8080"`）。
    pub rp_origin: String,
    /// 额外允许的 Origin 列表（多域名/子域/本地调试场景）。
    pub allowed_origins: Vec<String>,
}

/// [`PasskeyConfig`] 校验与 `Webauthn` 构造错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasskeyConfigError {
    #[error("passkey rp_id must not be empty")]
    EmptyRpId,
    #[error("passkey rp_name must not be empty")]
    EmptyRpName,
    #[error("invalid passkey origin `{origin}`: {reason}")]
    InvalidOrigin { origin: String, reason: String },
    #[error("failed to build WebAuthn relying party: {0}")]
    Webauthn(String),
}

impl PasskeyConfig {
    /// 构造基础 Passkey 配置（`rp_name` 默认取 `rp_id`）。
    pub fn new(rp_id: impl Into<String>, rp_origin: impl Into<String>) -> Self {
        let rp_id = rp_id.into();
        let rp_name = rp_id.clone();
        Self {
            rp_id,
            rp_name,
            rp_origin: rp_origin.into(),
            allowed_origins: Vec::new(),
        }
    }

    /// 设置 Relying Party 展示名称。
    #[must_use]
    pub fn with_rp_name(mut self, rp_name: impl Into<String>) -> Self {
        self.rp_name = rp_name.into();
        self
    }

    /// 追加允许的额外 Origin。
    #[must_use]
    pub fn with_allowed_origin(mut self, origin: impl Into<String>) -> Self {
        self.allowed_origins.push(origin.into());
        self
    }

    /// 校验配置并构造 `webauthn_rs::Webauthn` 实例。
    pub fn build_webauthn(&self) -> Result<Webauthn, PasskeyConfigError> {
        let rp_id = self.rp_id.trim();
        if rp_id.is_empty() || rp_id.chars().any(char::is_control) {
            return Err(PasskeyConfigError::EmptyRpId);
        }
        let rp_name = self.rp_name.trim();
        if rp_name.is_empty() || rp_name.chars().any(char::is_control) {
            return Err(PasskeyConfigError::EmptyRpName);
        }
        let primary_origin = parse_origin(&self.rp_origin)?;
        let mut builder = WebauthnBuilder::new(rp_id, &primary_origin)
            .map_err(|err| PasskeyConfigError::Webauthn(err.to_string()))?
            .rp_name(rp_name);
        for raw in &self.allowed_origins {
            let extra = parse_origin(raw)?;
            builder = builder.append_allowed_origin(&extra);
        }
        builder
            .build()
            .map_err(|err| PasskeyConfigError::Webauthn(err.to_string()))
    }
}

/// 按业务 `subject` 确定性派生 WebAuthn `user.id`。
pub fn user_uuid_for_subject(subject: &str) -> Uuid {
    Uuid::new_v5(&KXED_PASSKEY_USER_NAMESPACE, subject.as_bytes())
}

fn parse_origin(raw: &str) -> Result<Url, PasskeyConfigError> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|err| PasskeyConfigError::InvalidOrigin {
        origin: raw.to_owned(),
        reason: err.to_string(),
    })?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(PasskeyConfigError::InvalidOrigin {
            origin: raw.to_owned(),
            reason: "origin must use http or https scheme with a valid host".to_owned(),
        });
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_webauthn_for_valid_config() {
        let cfg = PasskeyConfig::new("localhost", "http://localhost:8080")
            .with_rp_name("kxed local")
            .with_allowed_origin("http://localhost:3000");
        assert!(cfg.build_webauthn().is_ok());
    }

    #[test]
    fn rejects_invalid_rp_origin() {
        let cfg = PasskeyConfig::new("example.com", "not-a-url");
        assert!(cfg.build_webauthn().is_err());

        let mismatch = PasskeyConfig::new("example.com", "https://other.test");
        assert!(mismatch.build_webauthn().is_err());
    }

    #[test]
    fn derives_stable_uuid_per_subject() {
        let a = user_uuid_for_subject("42");
        let b = user_uuid_for_subject("42");
        let c = user_uuid_for_subject("43");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
