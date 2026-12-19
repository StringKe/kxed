use super::AwsSigV4Error;
use kxed_core::{ExposeSecret, SecretString};
use std::fmt;

/// AWS 访问凭据：密钥与会话令牌由 `SecretString` 保护，`Debug` 不回显明文。
#[derive(Clone)]
pub struct AwsCredentials {
    access_key_id: String,
    secret_access_key: SecretString,
    session_token: Option<SecretString>,
}

impl AwsCredentials {
    pub fn new(access_key_id: impl Into<String>, secret_access_key: impl Into<String>) -> Self {
        Self {
            access_key_id: access_key_id.into(),
            secret_access_key: SecretString::from(secret_access_key.into()),
            session_token: None,
        }
    }

    pub fn with_session_token(mut self, token: impl Into<String>) -> Self {
        self.session_token = Some(SecretString::from(token.into()));
        self
    }

    /// 读取 `AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY` 与可选的 `AWS_SESSION_TOKEN`。
    pub fn from_env() -> Result<Self, AwsSigV4Error> {
        let read = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let key_id = read("AWS_ACCESS_KEY_ID")
            .ok_or_else(|| AwsSigV4Error::Credentials("AWS_ACCESS_KEY_ID is not set".into()))?;
        let secret = read("AWS_SECRET_ACCESS_KEY")
            .ok_or_else(|| AwsSigV4Error::Credentials("AWS_SECRET_ACCESS_KEY is not set".into()))?;
        let credentials = Self::new(key_id, secret);
        Ok(match read("AWS_SESSION_TOKEN") {
            Some(token) => credentials.with_session_token(token),
            None => credentials,
        })
    }

    pub fn access_key_id(&self) -> &str {
        &self.access_key_id
    }

    pub(super) fn secret_access_key(&self) -> &str {
        self.secret_access_key.expose_secret()
    }

    pub(super) fn session_token(&self) -> Option<&str> {
        self.session_token.as_ref().map(|t| t.expose_secret())
    }
}

impl fmt::Debug for AwsCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AwsCredentials")
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}
