//! 统一身份错误模型：稳定机器码、Fluent 多语言键、参数与 HTTP 状态码映射（严格对齐 `auth_outage` 503 合同）。

use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::collections::BTreeMap;
use std::fmt;

/// 统一身份内核与路由层错误类型，全部变体均携带稳定机器码与多语言键。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentityError {
    /// 缺少凭证、凭证无效、账号不存在或已被禁用/合并（映射 HTTP 401 `unauthenticated`）。
    Unauthenticated(String),
    /// 会话或令牌已过空闲期或绝对上限（映射 HTTP 401 `authentication_expired`）。
    AuthenticationExpired,
    /// 存储或认证基础设施不可用（映射 HTTP 503 `authentication_unavailable`，绝不误踢用户）。
    AuthenticationUnavailable(String),
    /// 无权执行操作或当前主体角色不足（映射 HTTP 403 `forbidden`）。
    Forbidden(String),
    /// 所属租户已被停用（映射 HTTP 403 `tenant_suspended`）。
    TenantSuspended,
    /// 输入参数不合法或格式不通过校验（映射 HTTP 400 `invalid_input`）。
    InvalidInput { field: String, reason: String },
    /// 密码不满足 `PasswordPolicy` 复杂度或长度要求（映射 HTTP 400 `password_policy_violation`）。
    PasswordPolicyViolation { min_length: usize, reason: String },
    /// 资源或主体不存在（映射 HTTP 404 `not_found`）。
    NotFound(String),
    /// 标识已绑定他人或已被占用（映射 HTTP 409 `identity_already_bound`）。
    IdentityAlreadyBound,
    /// 标识按策略永久退役，禁止再次注册（映射 HTTP 409 `identity_retired`）。
    IdentityRetired,
    /// 账号处于注销冷静期内，暂不可重注或恢复（映射 HTTP 409 `account_erased_recently`）。
    AccountErasedRecently { retry_after_days: u64 },
    /// 已满冷静期但策略仅允许恢复原号，禁止新建第二账号（映射 HTTP 409 `reopen_required`）。
    ReopenRequired,
    /// 仅剩最后一条生效可登录标识，解绑将导致账号锁死（映射 HTTP 409 `last_identity_cannot_unbind`）。
    LastIdentityCannotUnbind,
    /// 仅剩最后一名有效管理员，禁止停用、删除或降权（映射 HTTP 409 `last_manager_protected`）。
    LastManagerProtected,
    /// 乐观锁或并发状态冲突（映射 HTTP 409 `conflict`）。
    Conflict(String),
    /// 登录、注册、建游客或验证超出限流配额（映射 HTTP 429 `rate_limited`）。
    RateLimited { retry_after_secs: u64 },
    /// 存在未完成的必做合规动作或半认证挑战（映射 HTTP 403 `required_actions_pending`）。
    RequiredActionsPending { actions: Vec<String> },
    /// 挑战令牌、一次性换票或邀请令牌无效/过期（映射 HTTP 401 `invalid_login_challenge`）。
    InvalidChallenge,
    /// 近期高危操作二次确认缺失或已过期（映射 HTTP 403 `recent_auth_required`）。
    RecentAuthRequired,
    /// 当前策略已关闭对应认证因子、自助注册或功能开关（映射 HTTP 403 `feature_disabled`）。
    FeatureDisabled(String),
    /// 配置错误或密钥缺失（映射 HTTP 500 `identity_config_failed`）。
    Configuration(String),
}

impl IdentityError {
    /// 返回稳定机器错误码（与 `clients/` SDK 与 `auth_outage` 合同逐字对齐）。
    pub fn machine_code(&self) -> &'static str {
        match self {
            Self::Unauthenticated(_) => "unauthenticated",
            Self::AuthenticationExpired => "authentication_expired",
            Self::AuthenticationUnavailable(_) => "authentication_unavailable",
            Self::Forbidden(_) => "forbidden",
            Self::TenantSuspended => "tenant_suspended",
            Self::InvalidInput { .. } => "invalid_input",
            Self::PasswordPolicyViolation { .. } => "password_policy_violation",
            Self::NotFound(_) => "not_found",
            Self::IdentityAlreadyBound => "identity_already_bound",
            Self::IdentityRetired => "identity_retired",
            Self::AccountErasedRecently { .. } => "account_erased_recently",
            Self::ReopenRequired => "reopen_required",
            Self::LastIdentityCannotUnbind => "last_identity_cannot_unbind",
            Self::LastManagerProtected => "last_manager_protected",
            Self::Conflict(_) => "conflict",
            Self::RateLimited { .. } => "rate_limited",
            Self::RequiredActionsPending { .. } => "required_actions_pending",
            Self::InvalidChallenge => "invalid_login_challenge",
            Self::RecentAuthRequired => "recent_auth_required",
            Self::FeatureDisabled(_) => "feature_disabled",
            Self::Configuration(_) => "identity_config_failed",
        }
    }

    /// 返回对应的 Fluent 多语言词条键（定义于 `identity.ftl`）。
    pub fn i18n_key(&self) -> &'static str {
        match self {
            Self::Unauthenticated(_) => "identity-error-unauthenticated",
            Self::AuthenticationExpired => "identity-error-authentication-expired",
            Self::AuthenticationUnavailable(_) => "identity-error-authentication-unavailable",
            Self::Forbidden(_) => "identity-error-forbidden",
            Self::TenantSuspended => "identity-error-tenant-suspended",
            Self::InvalidInput { .. } => "identity-error-invalid-input",
            Self::PasswordPolicyViolation { .. } => "identity-error-password-policy",
            Self::NotFound(_) => "identity-error-not-found",
            Self::IdentityAlreadyBound => "identity-error-identity-already-bound",
            Self::IdentityRetired => "identity-error-identity-retired",
            Self::AccountErasedRecently { .. } => "identity-error-account-erased-recently",
            Self::ReopenRequired => "identity-error-reopen-required",
            Self::LastIdentityCannotUnbind => "identity-error-last-identity-cannot-unbind",
            Self::LastManagerProtected => "identity-error-last-manager-protected",
            Self::Conflict(_) => "identity-error-conflict",
            Self::RateLimited { .. } => "identity-error-rate-limited",
            Self::RequiredActionsPending { .. } => "identity-error-required-actions-pending",
            Self::InvalidChallenge => "identity-error-invalid-challenge",
            Self::RecentAuthRequired => "identity-error-recent-auth-required",
            Self::FeatureDisabled(_) => "identity-error-feature-disabled",
            Self::Configuration(_) => "identity-error-configuration",
        }
    }

    /// 返回渲染多语言文案所需的结构化变量，不含任何机密或内部堆栈。
    pub fn i18n_args(&self) -> BTreeMap<&'static str, String> {
        let mut args = BTreeMap::new();
        match self {
            Self::InvalidInput { field, .. } => {
                args.insert("field", field.clone());
            }
            Self::PasswordPolicyViolation { min_length, .. } => {
                args.insert("min_length", min_length.to_string());
            }
            Self::AccountErasedRecently { retry_after_days } => {
                args.insert("days", retry_after_days.to_string());
            }
            Self::RateLimited { retry_after_secs } => {
                args.insert("retry_after", retry_after_secs.to_string());
            }
            Self::FeatureDisabled(feature) => {
                args.insert("feature", feature.clone());
            }
            _ => {}
        }
        args
    }

    /// 对应的 HTTP 状态码。
    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::Unauthenticated(_) | Self::AuthenticationExpired | Self::InvalidChallenge => {
                StatusCode::UNAUTHORIZED
            }
            Self::AuthenticationUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Forbidden(_)
            | Self::TenantSuspended
            | Self::RequiredActionsPending { .. }
            | Self::RecentAuthRequired
            | Self::FeatureDisabled(_) => StatusCode::FORBIDDEN,
            Self::InvalidInput { .. } | Self::PasswordPolicyViolation { .. } => {
                StatusCode::BAD_REQUEST
            }
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::IdentityAlreadyBound
            | Self::IdentityRetired
            | Self::AccountErasedRecently { .. }
            | Self::ReopenRequired
            | Self::LastIdentityCannotUnbind
            | Self::LastManagerProtected
            | Self::Conflict(_) => StatusCode::CONFLICT,
            Self::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::Configuration(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// 是否属于认证存储或基础设施暂不可用故障（503 `auth_outage` 合同）。
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Self::AuthenticationUnavailable(_))
    }

    pub fn invalid_input(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::InvalidInput {
            field: field.into(),
            reason: reason.into(),
        }
    }

    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::AuthenticationUnavailable(reason.into())
    }
}

impl fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthenticated(msg) => write!(formatter, "unauthenticated: {msg}"),
            Self::AuthenticationExpired => formatter.write_str("authentication expired"),
            Self::AuthenticationUnavailable(msg) => {
                write!(formatter, "authentication unavailable: {msg}")
            }
            Self::Forbidden(msg) => write!(formatter, "forbidden: {msg}"),
            Self::TenantSuspended => formatter.write_str("tenant is suspended"),
            Self::InvalidInput { field, reason } => {
                write!(formatter, "invalid input ({field}): {reason}")
            }
            Self::PasswordPolicyViolation { min_length, reason } => {
                write!(
                    formatter,
                    "password policy violation (min {min_length}): {reason}"
                )
            }
            Self::NotFound(msg) => write!(formatter, "not found: {msg}"),
            Self::IdentityAlreadyBound => formatter.write_str("identity is already bound"),
            Self::IdentityRetired => {
                formatter.write_str("identity is permanently retired and cannot re-register")
            }
            Self::AccountErasedRecently { retry_after_days } => write!(
                formatter,
                "account was erased recently; retry after {retry_after_days} days"
            ),
            Self::ReopenRequired => formatter
                .write_str("identity must reopen original account instead of creating a new one"),
            Self::LastIdentityCannotUnbind => {
                formatter.write_str("cannot unbind the last active login identity")
            }
            Self::LastManagerProtected => {
                formatter.write_str("cannot disable, delete or demote the last active manager")
            }
            Self::Conflict(msg) => write!(formatter, "conflict: {msg}"),
            Self::RateLimited { retry_after_secs } => {
                write!(formatter, "rate limited; retry after {retry_after_secs}s")
            }
            Self::RequiredActionsPending { actions } => {
                write!(
                    formatter,
                    "required actions pending: {}",
                    actions.join(", ")
                )
            }
            Self::InvalidChallenge => formatter.write_str("invalid or expired challenge"),
            Self::RecentAuthRequired => {
                formatter.write_str("recent authentication confirmation required")
            }
            Self::FeatureDisabled(name) => write!(formatter, "feature disabled: {name}"),
            Self::Configuration(msg) => write!(formatter, "identity configuration error: {msg}"),
        }
    }
}

impl std::error::Error for IdentityError {}

impl CallFailure for IdentityError {
    fn code(&self) -> &'static str {
        self.machine_code()
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::AuthenticationUnavailable(_) | Self::RateLimited { .. } => {
                FailureClass::NotExecuted
            }
            _ => FailureClass::Settled,
        }
    }
}

impl From<IdentityError> for AppErr {
    #[track_caller]
    fn from(error: IdentityError) -> Self {
        let status = error.status_code();
        let code = error.machine_code();
        match &error {
            IdentityError::AuthenticationUnavailable(_) => {
                AppErr::new(status, "authentication service temporarily unavailable")
                    .with_code(code)
                    .with_failure(&error)
            }
            IdentityError::Configuration(msg) => AppErr::internal(msg.clone())
                .with_code(code)
                .with_failure(&error),
            // HTTP 限次保留 429。AppErr 只允许 503 携带 NotExecuted。
            IdentityError::RateLimited { .. } => {
                AppErr::new(status, error.to_string()).with_code(code)
            }
            _ => AppErr::new(status, error.to_string())
                .with_code(code)
                .with_failure(&error),
        }
    }
}
