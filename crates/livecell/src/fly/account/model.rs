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

/// 账户当前合规状态：是否需要首次改密、是否已绑定 TOTP。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccountCompliance {
    pub must_change_password: bool,
    pub totp_enabled: bool,
}

/// 单个已绑定的登录标识（如 `username`、`email`、`phone`、`employee_no`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountIdentifier {
    pub kind: String,
    pub value: String,
}

impl AccountIdentifier {
    pub fn new(kind: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            value: value.into(),
        }
    }
}

/// 登录页主标识输入项配置：允许业务自定义标签、占位提示、HTML `type` 与 `autocomplete`。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginFieldConfig {
    pub label: crate::sdui::Text,
    pub placeholder: Option<crate::sdui::Text>,
    pub input_type: String,
    pub autocomplete: String,
}

impl Default for LoginFieldConfig {
    fn default() -> Self {
        Self {
            label: crate::sdui::Text::msg("fly-account-username"),
            placeholder: None,
            input_type: "text".to_owned(),
            autocomplete: "username webauthn".to_owned(),
        }
    }
}

impl LoginFieldConfig {
    pub fn new(label: impl Into<crate::sdui::Text>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<crate::sdui::Text>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn with_input_type(mut self, input_type: impl Into<String>) -> Self {
        self.input_type = input_type.into();
        self
    }

    pub fn with_autocomplete(mut self, autocomplete: impl Into<String>) -> Self {
        self.autocomplete = autocomplete.into();
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountProfile {
    pub identifier: String,
    pub identifiers: Vec<AccountIdentifier>,
    pub display_name: String,
    pub totp_enabled: bool,
}

impl AccountProfile {
    /// 语义中性构造入口，用于用户名、邮箱、手机号、工号或外部主体标识等任意登录体系。
    pub fn with_identifier(
        identifier: impl Into<String>,
        display_name: impl Into<String>,
        totp_enabled: bool,
    ) -> Self {
        Self {
            identifier: identifier.into(),
            identifiers: Vec::new(),
            display_name: display_name.into(),
            totp_enabled,
        }
    }

    /// 附加该账户绑定的多个登录标识（如用户名、邮箱、手机号、工号），个人资料页将清晰展示。
    pub fn with_identifiers(
        mut self,
        identifiers: impl IntoIterator<Item = AccountIdentifier>,
    ) -> Self {
        self.identifiers = identifiers.into_iter().collect();
        self
    }

    /// 账户主展示登录标识，兼容用户名、邮箱、手机号或工号。
    pub fn identifier(&self) -> &str {
        &self.identifier
    }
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

/// 变体只写语义；账户页、`FlyAdmin` 与 `fly` 命令、Resource 页三个出口的状态码见 plugins/livecell/fly/docs/FLY.md 的「AccountError 的出口」表。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    /// 用户名不存在、密码或两步验证码不符、账户已停用，四者同一结论，不透露账户是否存在、是否停用。
    InvalidCredentials,
    /// 请求要求已登录，会话却已不成立：已退出或到期、认证记录已撤销、账户已删除或停用、安全戳已更换。
    /// 只由宿主账户页产生，service 实现不返回它；凭据错误另是 `InvalidCredentials`。
    SignedOut,
    /// 待完成的两步验证挑战已不成立：过期、session 里没有、签发后账户被删除、停用或换了安全戳，要重新输入密码。
    /// 只由宿主账户页产生，service 实现不返回它；与 auth JSON 两步登录的 401 `invalid_login_challenge` 同一结论。
    ChallengeInvalid,
    /// 当前登录状态不能执行这个账户操作，例如会话不属于账户 guard。service 的 `challenge` 遇到安全戳已更换也返回它，宿主账户页把这种情形呈现为 `ChallengeInvalid`。
    Denied,
    /// 按 id 操作的账户不存在；登录者的账户行在会话校验之后、service 调用之前被删除时也是它。
    NotFound,
    /// 账户存在，但不是这个租户的成员。
    NotMember,
    /// 改角色或移出会让租户失去最后一个管理员，什么都没改；见 `ManagerGuard`。
    LastManager,
    /// 账户页表单的 CSRF 令牌缺失或已失效，刷新页面重新提交即可；只由宿主账户页产生，service 实现不返回它。
    CsrfRejected,
    /// 账户状态已被别处改动，例如待启用的 TOTP 已过期或已被确认。
    Conflict,
    UsernameTaken,
    /// 新密码不合所用 service 的长度要求。账户页文案按参考实现 `MIN_PASSWORD_CHARS` 的 12 个字符写出，让用户知道下一步；
    /// 注册页另用不带「新」字的文案，运维命令的报错另按 service 实际的最短长度写。
    PasswordRejected,
    /// 用户名或显示名为空、过长，或含控制字符、双向控制符与零宽等不显示的字符。
    InvalidName,
    RateLimited,
    Unavailable,
    /// 业务表还有行经外键引用这个账户，删除没有生效；先删掉或改掉引用行。
    Referenced,
    /// 传入的事务开在账户表以外的库上，删除没有执行；在账户表所在的库上开事务，重试不会成功。
    WrongDatabase,
    /// 受保护的种子超管或最后一个有效运维账户禁止被停用或删除。
    ProtectedAccount,
}

impl AccountError {
    /// 面向用户的文案在 Fly 内置目录里的 key，宿主按请求的 locale 用 `i18n::builtin()` 取文案；
    /// `Display` 是英文回退。
    pub const fn message_key(&self) -> &'static str {
        match self {
            Self::InvalidCredentials => "fly-account-invalid-credentials",
            Self::SignedOut => "fly-account-signed-out",
            Self::ChallengeInvalid => "fly-account-challenge-invalid",
            Self::Denied => "fly-account-denied",
            Self::NotFound => "fly-account-not-found",
            Self::NotMember => "fly-account-not-member",
            Self::LastManager => "fly-account-last-manager",
            Self::CsrfRejected => "fly-account-csrf-rejected",
            Self::Conflict => "fly-account-conflict",
            Self::UsernameTaken => "fly-account-username-taken",
            Self::PasswordRejected => "fly-account-password-rejected",
            Self::InvalidName => "fly-account-invalid-name",
            Self::RateLimited => "fly-account-rate-limited",
            Self::Unavailable => "fly-account-unavailable",
            Self::Referenced => "fly-account-referenced",
            Self::WrongDatabase => "fly-account-wrong-database",
            Self::ProtectedAccount => "fly-account-protected",
        }
    }
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidCredentials => "Invalid credentials",
            Self::SignedOut => {
                "Your sign-in has ended; the account may have been deleted or disabled, or signed out elsewhere. Sign in again"
            }
            Self::ChallengeInvalid => {
                "The sign-in verification has expired or the account has changed; sign in again"
            }
            Self::Denied => "Your current sign-in cannot perform this account action; sign in again",
            Self::NotFound => "The account does not exist; it may have been deleted",
            Self::NotMember => "The account is not a member of this tenant",
            Self::LastManager => {
                "The tenant must keep at least one manager; nothing was changed"
            }
            Self::CsrfRejected => "This page has expired; reload it and submit again",
            Self::Conflict => "Account has changed; reload and retry",
            Self::UsernameTaken => "Username is already taken",
            Self::PasswordRejected => {
                "The new password must have at least 12 characters; choose a longer one"
            }
            Self::InvalidName => {
                "A name cannot be empty and can have at most 80 characters; remove line breaks, tabs and other characters that cannot be displayed"
            }
            Self::RateLimited => "Too many attempts; try again later",
            Self::Unavailable => "Account service unavailable",
            Self::Referenced => "Other records still reference this account; delete them first",
            Self::WrongDatabase => {
                "The operation could not be completed because of a system configuration problem; contact an operator"
            }
            Self::ProtectedAccount => {
                "This account is protected and cannot be disabled or deleted"
            }
        })
    }
}

impl std::error::Error for AccountError {}

/// Resource service 查成员角色等账户操作直接用 `?`。限流与不可用都是重试可能成功的失败，凭据错误按无权处理，不合规的密码与名字改了输入才会成功；账户不存在与不是成员带账户自己的文案，页面据此区分找不到与无权。
impl From<AccountError> for crate::fly::ResourceError {
    fn from(error: AccountError) -> Self {
        use crate::fly::ResourceErrorKind as Kind;
        match error {
            AccountError::NotFound | AccountError::NotMember => {
                Self::builtin(Kind::NotFound, error.message_key())
            }
            AccountError::LastManager | AccountError::ProtectedAccount => {
                Self::builtin(Kind::Conflict, error.message_key())
            }
            AccountError::InvalidCredentials
            | AccountError::SignedOut
            | AccountError::ChallengeInvalid
            | AccountError::Denied
            | AccountError::CsrfRejected => Self::operation(Kind::Denied),
            AccountError::Conflict | AccountError::UsernameTaken | AccountError::Referenced => {
                Self::operation(Kind::Conflict)
            }
            AccountError::PasswordRejected | AccountError::InvalidName => {
                Self::operation(Kind::Invalid)
            }
            AccountError::RateLimited | AccountError::Unavailable | AccountError::WrongDatabase => {
                Self::operation(Kind::Failed)
            }
        }
    }
}
