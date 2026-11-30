use super::FcmError;
use jsonwebtoken::EncodingKey;
use kxed_core::{ExposeSecret, SecretString};
use reqwest::Url;
use ring::signature::RsaKeyPair;
use serde::Deserialize;

pub const DEFAULT_FCM_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
pub const DEFAULT_FCM_ENDPOINT_BASE: &str = "https://fcm.googleapis.com";

/// FCM HTTP v1 通道配置，对应 Google Cloud Service Account 凭据与端点地址。
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FcmConfig {
    pub project_id: String,
    pub client_email: String,
    pub private_key_pem: SecretString,
    #[serde(default = "default_token_uri")]
    pub token_uri: String,
    #[serde(default = "default_endpoint_base")]
    pub endpoint_base: String,
}

fn default_token_uri() -> String {
    DEFAULT_FCM_TOKEN_URI.to_owned()
}

fn default_endpoint_base() -> String {
    DEFAULT_FCM_ENDPOINT_BASE.to_owned()
}

#[derive(Deserialize)]
struct ServiceAccountJson {
    project_id: String,
    client_email: String,
    private_key: SecretString,
    #[serde(default)]
    token_uri: Option<String>,
}

impl FcmConfig {
    pub fn new(
        project_id: impl Into<String>,
        client_email: impl Into<String>,
        private_key_pem: impl Into<SecretString>,
    ) -> Self {
        Self {
            project_id: project_id.into(),
            client_email: client_email.into(),
            private_key_pem: private_key_pem.into(),
            token_uri: default_token_uri(),
            endpoint_base: default_endpoint_base(),
        }
    }

    /// 从 Google Cloud 导出的标准 Service Account JSON 文件内容构造配置。
    pub fn from_service_account_json(json: &str) -> Result<Self, FcmError> {
        let parsed: ServiceAccountJson = serde_json::from_str(json).map_err(|error| {
            FcmError::InvalidConfig(format!("invalid service account json: {error}"))
        })?;
        let mut config = Self::new(parsed.project_id, parsed.client_email, parsed.private_key);
        if let Some(uri) = parsed.token_uri.filter(|value| !value.trim().is_empty()) {
            config.token_uri = uri;
        }
        config.validate()?;
        Ok(config)
    }

    #[must_use]
    pub fn with_token_uri(mut self, token_uri: impl Into<String>) -> Self {
        self.token_uri = token_uri.into();
        self
    }

    #[must_use]
    pub fn with_endpoint_base(mut self, endpoint_base: impl Into<String>) -> Self {
        self.endpoint_base = endpoint_base.into();
        self
    }

    /// 校验必填字段、端点 URL 与 RSA 私钥 PEM 格式。
    pub fn validate(&self) -> Result<(), FcmError> {
        let _ = self.parse_key_pair()?;
        Ok(())
    }

    pub(super) fn send_url(&self) -> String {
        let base = self.endpoint_base.trim_end_matches('/');
        format!("{base}/v1/projects/{}/messages:send", self.project_id)
    }

    pub(super) fn parse_key_pair(&self) -> Result<RsaKeyPair, FcmError> {
        validate_project_id(&self.project_id)?;
        let email = self.client_email.trim();
        if email.is_empty() || !email.contains('@') || email.chars().any(char::is_whitespace) {
            return Err(FcmError::InvalidConfig(
                "client_email must be a valid service account email".to_owned(),
            ));
        }
        validate_http_url(&self.token_uri, "token_uri")?;
        validate_http_url(&self.endpoint_base, "endpoint_base")?;

        // 借 jsonwebtoken 的 PEM 解析器统一解包 PKCS#8 与 PKCS#1，直接交由 ring 签名，避免覆盖进程级 CryptoProvider。
        let encoding_key = EncodingKey::from_rsa_pem(
            self.private_key_pem.expose_secret().as_bytes(),
        )
        .map_err(|_| {
            FcmError::InvalidConfig("private_key_pem is not a valid RSA PEM key".to_owned())
        })?;
        RsaKeyPair::from_der(encoding_key.as_bytes())
            .map_err(|error| FcmError::InvalidConfig(format!("invalid RSA private key: {error}")))
    }
}

fn validate_project_id(project_id: &str) -> Result<(), FcmError> {
    let valid = !project_id.is_empty()
        && project_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !valid {
        return Err(FcmError::InvalidConfig(
            "project_id must be non-empty ASCII alphanumeric, '-' or '_'".to_owned(),
        ));
    }
    Ok(())
}

fn validate_http_url(raw: &str, field: &str) -> Result<(), FcmError> {
    let parsed = Url::parse(raw)
        .map_err(|_| FcmError::InvalidConfig(format!("{field} is not a valid URL")))?;
    if !matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none() {
        return Err(FcmError::InvalidConfig(format!(
            "{field} must use https or http with a host"
        )));
    }
    Ok(())
}
