use crate::mail::MailError;
use crate::mail::address::validate_header_text;
use kxed_core::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::fmt;

/// SMTP 配置段使用的认证机制。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailAuthMechanism {
    /// 用户名与密码认证（SMTP 默认 PLAIN/LOGIN）。
    #[default]
    Password,
    /// SASL XOAUTH2 Bearer 令牌认证。
    #[serde(rename = "xoauth2")]
    Xoauth2,
}

/// SMTP、IMAP 与 POP3 共享的账号认证凭据。敏感字段均由 `SecretString` 托管，且 `Debug` 脱敏。
#[derive(Clone, Default)]
pub enum MailAuth {
    /// 不启用认证（仅用于内网免密中继或本机测试）。
    #[default]
    None,
    /// 用户名 + 密码认证（SMTP PLAIN/LOGIN、IMAP LOGIN、POP3 USER/PASS）。
    Password {
        username: String,
        password: SecretString,
    },
    /// SASL XOAUTH2 Bearer 令牌认证（Gmail、Outlook、企业邮箱等）。
    OAuth2 {
        username: String,
        access_token: SecretString,
    },
}

impl MailAuth {
    /// 构造无认证凭据。
    pub fn none() -> Self {
        Self::None
    }

    /// 构造用户名 + 密码认证凭据。
    pub fn password(username: impl Into<String>, password: impl Into<SecretString>) -> Self {
        Self::Password {
            username: username.into(),
            password: password.into(),
        }
    }

    /// 构造 SASL XOAUTH2 认证凭据。
    pub fn oauth2(username: impl Into<String>, access_token: impl Into<SecretString>) -> Self {
        Self::OAuth2 {
            username: username.into(),
            access_token: access_token.into(),
        }
    }

    /// 未配置任何认证凭据时返回 `true`。
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// 返回认证用户名（如有）。
    pub fn username(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Password { username, .. } | Self::OAuth2 { username, .. } => {
                Some(username.as_str())
            }
        }
    }

    /// 校验用户名与密钥的非空性与注入防护；错误文案绝不回显密码或访问令牌。
    pub fn validate(&self) -> Result<(), MailError> {
        match self {
            Self::None => Ok(()),
            Self::Password { username, password } => {
                validate_username(username)?;
                validate_secret("password", password.expose_secret(), false)
            }
            Self::OAuth2 {
                username,
                access_token,
            } => {
                validate_username(username)?;
                validate_secret("oauth2_access_token", access_token.expose_secret(), true)
            }
        }
    }

    /// 生成 SASL XOAUTH2 原始初始响应字节：`user=<user>\x01auth=Bearer <token>\x01\x01`。
    pub fn xoauth2_sasl_bytes(&self) -> Option<Vec<u8>> {
        let Self::OAuth2 {
            username,
            access_token,
        } = self
        else {
            return None;
        };
        let token = access_token.expose_secret();
        let mut out = Vec::with_capacity(username.len() + token.len() + 20);
        out.extend_from_slice(b"user=");
        out.extend_from_slice(username.as_bytes());
        out.push(0x01);
        out.extend_from_slice(b"auth=Bearer ");
        out.extend_from_slice(token.as_bytes());
        out.extend_from_slice(&[0x01, 0x01]);
        Some(out)
    }
}

impl fmt::Debug for MailAuth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => formatter.write_str("MailAuth::None"),
            Self::Password { username, .. } => formatter
                .debug_struct("MailAuth::Password")
                .field("username", username)
                .field("password", &"[REDACTED]")
                .finish(),
            Self::OAuth2 { username, .. } => formatter
                .debug_struct("MailAuth::OAuth2")
                .field("username", username)
                .field("access_token", &"[REDACTED]")
                .finish(),
        }
    }
}

fn validate_username(username: &str) -> Result<(), MailError> {
    if username.is_empty() {
        return Err(MailError::invalid_request("username must not be empty"));
    }
    validate_header_text("username", username)
}

pub(crate) fn validate_secret(
    field: &str,
    secret: &str,
    forbid_soh: bool,
) -> Result<(), MailError> {
    if secret.is_empty() {
        return Err(MailError::invalid_request(format!(
            "{field} must not be empty"
        )));
    }
    let bad = secret
        .bytes()
        .any(|byte| byte == b'\r' || byte == b'\n' || byte == 0 || (forbid_soh && byte == 0x01));
    if bad {
        let suffix = if forbid_soh {
            "CR, LF, NUL, or SOH (0x01)"
        } else {
            "CR, LF, or NUL"
        };
        return Err(MailError::invalid_request(format!(
            "{field} must not contain {suffix}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_password_and_oauth2_token() {
        let pass = MailAuth::password("alice@example.com", SecretString::from("s3cr3t-pass"));
        let pass_dbg = format!("{pass:?}");
        assert!(pass_dbg.contains("alice@example.com"));
        assert!(pass_dbg.contains("[REDACTED]"));
        assert!(!pass_dbg.contains("s3cr3t-pass"));

        let oauth = MailAuth::oauth2("bob@example.com", SecretString::from("ya29.secret-token"));
        let oauth_dbg = format!("{oauth:?}");
        assert!(oauth_dbg.contains("bob@example.com"));
        assert!(oauth_dbg.contains("[REDACTED]"));
        assert!(!oauth_dbg.contains("ya29.secret-token"));
    }

    #[test]
    fn validates_credentials_without_leaking_secrets() {
        assert!(MailAuth::none().validate().is_ok());
        assert!(
            MailAuth::password("user", SecretString::from("pass"))
                .validate()
                .is_ok()
        );
        assert!(
            MailAuth::oauth2("user@example.com", SecretString::from("tok-123"))
                .validate()
                .is_ok()
        );

        let bad_pass = MailAuth::password("user", SecretString::from("leak-me\r\nQUIT"))
            .validate()
            .unwrap_err();
        assert!(!bad_pass.to_string().contains("leak-me"));

        let bad_tok = MailAuth::oauth2("user", SecretString::from("leak-tok\x01evil"))
            .validate()
            .unwrap_err();
        assert!(!bad_tok.to_string().contains("leak-tok"));

        assert!(
            MailAuth::password("", SecretString::from("pass"))
                .validate()
                .is_err()
        );
        assert!(
            MailAuth::oauth2("user", SecretString::from(""))
                .validate()
                .is_err()
        );
    }

    #[test]
    fn formats_xoauth2_sasl_initial_response() {
        assert_eq!(MailAuth::none().xoauth2_sasl_bytes(), None);
        assert_eq!(
            MailAuth::password("u", SecretString::from("p")).xoauth2_sasl_bytes(),
            None
        );
        let auth = MailAuth::oauth2("ada@example.com", SecretString::from("tok_abc"));
        assert_eq!(
            auth.xoauth2_sasl_bytes().unwrap(),
            b"user=ada@example.com\x01auth=Bearer tok_abc\x01\x01"
        );
    }
}
