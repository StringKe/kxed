#[derive(Clone, PartialEq, Eq)]
pub struct AccountPrincipal {
    pub subject: String,
    pub security_stamp: String,
}

impl std::fmt::Debug for AccountPrincipal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AccountPrincipal")
            .field("subject", &self.subject)
            .field("security_stamp", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountChallenge {
    pub principal: AccountPrincipal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountLogin {
    Authenticated(AccountPrincipal),
    Challenge(AccountChallenge),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountProfile {
    pub username: String,
    pub display_name: String,
    pub totp_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountTenant {
    pub id: String,
    pub name: String,
}

/// 密钥只在设置页面显示，服务必须在确认验证码前保留为待启用状态。
pub struct TotpEnrollment {
    pub secret: String,
    pub uri: String,
    pub recovery_codes: Vec<String>,
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    InvalidCredentials,
    Denied,
    Conflict,
    RateLimited,
    Unavailable,
}

impl AccountError {
    /// 面向用户的文案在 Fly 内置目录里的 key，宿主按请求的 locale 用 `i18n::builtin()` 取文案；
    /// `Display` 是英文回退。
    pub const fn message_key(&self) -> &'static str {
        match self {
            Self::InvalidCredentials => "fly-account-invalid-credentials",
            Self::Denied => "fly-account-denied",
            Self::Conflict => "fly-account-conflict",
            Self::RateLimited => "fly-account-rate-limited",
            Self::Unavailable => "fly-account-unavailable",
        }
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidCredentials => "Invalid credentials",
            Self::Denied => "Account access denied",
            Self::Conflict => "Account has changed; reload and retry",
            Self::RateLimited => "Too many attempts; try again later",
            Self::Unavailable => "Account service unavailable",
        })
    }
}

impl std::error::Error for AccountError {}

/// Resource service 查成员角色等账户操作直接用 `?`。限流与不可用都是重试可能成功的失败，凭据错误按无权处理。
impl From<AccountError> for crate::ResourceError {
    fn from(error: AccountError) -> Self {
        use crate::ResourceErrorKind as Kind;
        Self::operation(match error {
            AccountError::InvalidCredentials | AccountError::Denied => Kind::Denied,
            AccountError::Conflict => Kind::Conflict,
            AccountError::RateLimited | AccountError::Unavailable => Kind::Failed,
        })
    }
}
