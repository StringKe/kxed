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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    InvalidCredentials,
    Denied,
    Conflict,
    RateLimited,
    Unavailable,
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
