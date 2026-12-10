use super::super::names::invisible;
use std::collections::HashSet;
use std::fmt;

/// 个人 API Token 名称的字符数上限。
pub const MAX_API_TOKEN_NAME_CHARS: usize = 64;
/// 个人 API Token 名称的 UTF-8 字节上限，与有状态认证记录 `device` 字段上限一致。
pub const MAX_API_TOKEN_NAME_BYTES: usize = 128;
/// 个人 API Token 有效期的默认天数上限。
pub const MAX_API_TOKEN_DAYS: u32 = 365;
/// 单条 Token 最多携带的能力数，与认证层一致。
pub const MAX_API_TOKEN_ABILITIES: usize = 64;
/// 个人 API Token 页面展示的预设有效期天数。
pub const API_TOKEN_EXPIRY_PRESETS: &[u32] = &[7, 30, 90, 365];

/// 可授予个人 API Token 的能力目录条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbilityOption {
    pub code: String,
    pub label: String,
    pub description: String,
    pub group: Option<String>,
}

impl AbilityOption {
    pub fn new(
        code: impl Into<String>,
        label: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            label: label.into(),
            description: description.into(),
            group: None,
        }
    }

    /// 为权限项指定所属分组（例如按业务应用名称分组）；空字符串会被忽略。
    pub fn group(mut self, group: impl Into<String>) -> Self {
        let trimmed = group.into().trim().to_owned();
        self.group = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }
}

/// 对外展示的个人 API Token 元数据摘要，不含任何明文或哈希。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiTokenSummary {
    pub id: String,
    pub name: String,
    pub abilities: Vec<String>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub expires_at: i64,
}

/// 签发成功后一次性返回的明文令牌及其摘要；`Debug` 脱敏明文防止意外落入日志。
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedApiToken {
    pub summary: ApiTokenSummary,
    pub plain_token: String,
}

impl fmt::Debug for IssuedApiToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IssuedApiToken")
            .field("summary", &self.summary)
            .field("plain_token", &"[redacted]")
            .finish()
    }
}

/// 签发个人 API Token 的输入请求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueApiTokenRequest {
    pub name: String,
    pub abilities: Vec<String>,
    pub expires_in_days: u32,
}

/// 个人 API Token 管理的领域错误。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiTokenError {
    /// 模拟登录状态禁止为被模拟用户签发个人 API Token。
    ImpersonationForbidden,
    /// 个人 API Token 新签发已暂停，仅保留已有令牌的查看与吊销。
    IssuancePaused,
    /// 令牌名称为空、超长或包含控制字符与不可显示字符。
    InvalidName,
    /// 未勾选能力、存在重复项，或包含不在应用能力目录白名单中的能力码。
    InvalidAbilities,
    /// 有效期天数不在允许范围内。
    InvalidExpiry,
    /// 目标令牌不存在或不属于当前登录用户。
    NotFound,
    /// 当前会话已失效，需要重新登录。
    SignedOut,
    /// 当前凭据不能执行该操作（例如非 Cookie 会话或跨 guard）。
    Denied,
    /// 当前账户活跃会话与令牌数已达上限。
    LimitReached,
    /// 底层认证存储暂时不可用。
    Unavailable,
}

impl ApiTokenError {
    /// 面向用户的内置 i18n 文案键。
    pub const fn message_key(&self) -> &'static str {
        match self {
            Self::ImpersonationForbidden => "fly-api-tokens-impersonation-forbidden",
            Self::IssuancePaused => "fly-api-tokens-issuance-paused",
            Self::InvalidName => "fly-api-tokens-invalid-name",
            Self::InvalidAbilities => "fly-api-tokens-invalid-abilities",
            Self::InvalidExpiry => "fly-api-tokens-invalid-expiry",
            Self::NotFound => "fly-api-tokens-not-found",
            Self::SignedOut => "fly-api-tokens-signed-out",
            Self::Denied => "fly-api-tokens-denied",
            Self::LimitReached => "fly-api-tokens-limit-reached",
            Self::Unavailable => "fly-api-tokens-unavailable",
        }
    }
}

impl fmt::Display for ApiTokenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ImpersonationForbidden => {
                "Personal API tokens cannot be issued while acting as another user"
            }
            Self::IssuancePaused => {
                "Personal API token issuance is currently paused; existing tokens can still be viewed and revoked"
            }
            Self::InvalidName => {
                "Token name must be 1 to 64 characters without control or invisible characters"
            }
            Self::InvalidAbilities => {
                "Select at least one ability from the allowed catalog without duplicates"
            }
            Self::InvalidExpiry => "Token expiration is outside the allowed range",
            Self::NotFound => "The API token does not exist or has already been revoked",
            Self::SignedOut => "Your sign-in has ended; sign in again to manage API tokens",
            Self::Denied => "Your current sign-in cannot manage personal API tokens",
            Self::LimitReached => {
                "Active session and token limit reached; revoke an unused token first"
            }
            Self::Unavailable => "API token service unavailable; try again later",
        })
    }
}

impl std::error::Error for ApiTokenError {}

/// 校验个人 API Token 名称：非空、首尾无空白、1..=64 字符、<= 128 UTF-8 字节，且不含控制符与不可显示字符。
pub fn is_valid_api_token_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= MAX_API_TOKEN_NAME_CHARS
        && name.len() <= MAX_API_TOKEN_NAME_BYTES
        && !name.chars().any(|ch| ch.is_control() || invisible(ch))
}

/// 校验能力码：非空、<= 128 字节、不含 ASCII 空白与控制字符，与认证层 `abilities` 约束一致。
pub fn is_valid_ability_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 128
        && !code
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
}

/// 校验应用配置的能力目录：允许空目录（不细分 scopes，创建默认全权令牌），非空时须 `<= 64` 项、能力码合法且唯一、显示名非空。
pub fn validate_ability_catalog(catalog: &[AbilityOption]) -> Result<(), String> {
    if catalog.len() > MAX_API_TOKEN_ABILITIES {
        return Err(format!(
            "API token ability catalog cannot exceed {MAX_API_TOKEN_ABILITIES} entries"
        ));
    }
    let mut seen = HashSet::with_capacity(catalog.len());
    for option in catalog {
        if !is_valid_ability_code(&option.code) {
            return Err(format!("invalid API token ability code `{}`", option.code));
        }
        if !seen.insert(option.code.as_str()) {
            return Err(format!(
                "duplicate API token ability code `{}`",
                option.code
            ));
        }
        if option.label.trim().is_empty() {
            return Err(format!(
                "API token ability `{}` must have a non-empty label",
                option.code
            ));
        }
    }
    Ok(())
}

/// 校验签发请求：名称合法、有效期在 `1..=max_days` 内；能力目录为空时 `abilities` 允许留空（默认授予 `"*"`），能力目录非空时至少选择一项且须为目录白名单的无重复子集。
pub fn validate_issue_request(
    request: &IssueApiTokenRequest,
    catalog: &[AbilityOption],
    max_days: u32,
) -> Result<(), ApiTokenError> {
    if !is_valid_api_token_name(&request.name) {
        return Err(ApiTokenError::InvalidName);
    }
    let limit_days = max_days.clamp(1, MAX_API_TOKEN_DAYS);
    if request.expires_in_days == 0 || request.expires_in_days > limit_days {
        return Err(ApiTokenError::InvalidExpiry);
    }
    if request.abilities.is_empty() {
        return if catalog.is_empty() {
            Ok(())
        } else {
            Err(ApiTokenError::InvalidAbilities)
        };
    }
    if request.abilities.len() > MAX_API_TOKEN_ABILITIES {
        return Err(ApiTokenError::InvalidAbilities);
    }
    if catalog.is_empty() {
        if request.abilities.len() == 1 && request.abilities[0] == "*" {
            return Ok(());
        }
        return Err(ApiTokenError::InvalidAbilities);
    }
    let allowed: HashSet<&str> = catalog.iter().map(|item| item.code.as_str()).collect();
    let mut seen = HashSet::with_capacity(request.abilities.len());
    for ability in &request.abilities {
        if !is_valid_ability_code(ability)
            || !allowed.contains(ability.as_str())
            || !seen.insert(ability.as_str())
        {
            return Err(ApiTokenError::InvalidAbilities);
        }
    }
    Ok(())
}

/// 计算页面展示的合法有效期天数选项：取预设值中不超过上限的部分，保证至少有一个可选项。
pub fn expiry_choices(max_days: u32) -> Vec<u32> {
    let capped = max_days.clamp(1, MAX_API_TOKEN_DAYS);
    let mut choices: Vec<u32> = API_TOKEN_EXPIRY_PRESETS
        .iter()
        .copied()
        .filter(|days| *days <= capped)
        .collect();
    if choices.is_empty()
        || (!choices.contains(&capped) && capped < *API_TOKEN_EXPIRY_PRESETS.last().unwrap_or(&365))
    {
        choices.push(capped);
    }
    choices
}
