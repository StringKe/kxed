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

/// 两支都带账户当前的安全戳；变体与 auth 的 `AccountLogin` 同形。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountLogin {
    Authenticated(AccountPrincipal),
    /// 账户启用了 TOTP：第二步把它交回 `AccountService::challenge`，验过才签发。
    Challenge(AccountPrincipal),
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
pub struct PendingTotp {
    pub secret: String,
    pub uri: String,
    pub recovery_codes: Vec<String>,
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    InvalidCredentials,
    Denied,
    /// 账户状态已被别处改动，例如待启用的 TOTP 已过期或已被确认。
    Conflict,
    UsernameTaken,
    /// 新密码不合所用 service 的长度要求。登录页文案按参考实现 `MIN_PASSWORD_CHARS` 的 12 个字符写出，
    /// 让用户知道下一步；运维命令的报错另按 service 实际的最短长度写。
    PasswordRejected,
    /// 用户名或显示名为空、过长，或含控制字符、双向控制符与零宽等不显示的字符。
    InvalidName,
    RateLimited,
    Unavailable,
    /// 业务表还有行经外键引用这个账户，删除没有生效；先删掉或改掉引用行。
    Referenced,
    /// 传入的事务开在账户表以外的库上，删除没有执行；在账户表所在的库上开事务，重试不会成功。
    WrongDatabase,
}

impl AccountError {
    /// 面向用户的文案在 Fly 内置目录里的 key，宿主按请求的 locale 用 `i18n::builtin()` 取文案；
    /// `Display` 是英文回退。
    pub const fn message_key(&self) -> &'static str {
        match self {
            Self::InvalidCredentials => "fly-account-invalid-credentials",
            Self::Denied => "fly-account-denied",
            Self::Conflict => "fly-account-conflict",
            Self::UsernameTaken => "fly-account-username-taken",
            Self::PasswordRejected => "fly-account-password-rejected",
            Self::InvalidName => "fly-account-invalid-name",
            Self::RateLimited => "fly-account-rate-limited",
            Self::Unavailable => "fly-account-unavailable",
            Self::Referenced => "fly-account-referenced",
            Self::WrongDatabase => "fly-account-wrong-database",
        }
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidCredentials => "Invalid credentials",
            Self::Denied => "Account access denied",
            Self::Conflict => "Account has changed; reload and retry",
            Self::UsernameTaken => "Username is already taken",
            Self::PasswordRejected => {
                "The new password must have at least 12 characters; choose a longer one"
            }
            Self::InvalidName => {
                "Name is empty, too long or contains control or invisible characters"
            }
            Self::RateLimited => "Too many attempts; try again later",
            Self::Unavailable => "Account service unavailable",
            Self::Referenced => "Other records still reference this account; delete them first",
            Self::WrongDatabase => {
                "The operation could not be completed because of a system configuration problem; contact your administrator"
            }
        })
    }
}

impl std::error::Error for AccountError {}

/// Resource service 查成员角色等账户操作直接用 `?`。限流与不可用都是重试可能成功的失败，凭据错误按无权处理，
/// 不合规的密码与名字改了输入才会成功。
impl From<AccountError> for crate::ResourceError {
    fn from(error: AccountError) -> Self {
        use crate::ResourceErrorKind as Kind;
        Self::operation(match error {
            AccountError::InvalidCredentials | AccountError::Denied => Kind::Denied,
            AccountError::Conflict | AccountError::UsernameTaken | AccountError::Referenced => {
                Kind::Conflict
            }
            AccountError::PasswordRejected | AccountError::InvalidName => Kind::Invalid,
            AccountError::RateLimited | AccountError::Unavailable | AccountError::WrongDatabase => {
                Kind::Failed
            }
        })
    }
}
