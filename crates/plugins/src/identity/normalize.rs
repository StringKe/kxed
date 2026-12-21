//! 标识符全仓唯一规范化器、脱敏展示、Unicode 安全防护与 IANA 时区校验。

use crate::identity::compat::is_invisible_or_bidi;
use crate::identity::error::IdentityError;
use crate::identity::model::IdentityType;
use unicode_normalization::UnicodeNormalization;

/// 规范化结果：唯一查找键（存入 `identifier_key`）与展示原值（存入 `identifier_raw`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedIdentifier {
    pub key: String,
    pub raw: String,
}

/// 按全仓唯一口径规范化各类识别标识，拒绝控制字符与不可见/双向控制字符。
pub fn normalize_identifier(
    identity_type: &IdentityType,
    input: &str,
) -> Result<NormalizedIdentifier, IdentityError> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 255 {
        return Err(IdentityError::invalid_input(
            "identifier",
            "identifier must be 1..=255 bytes",
        ));
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || is_invisible_or_bidi(ch))
    {
        return Err(IdentityError::invalid_input(
            "identifier",
            "identifier contains control or invisible characters",
        ));
    }
    match identity_type {
        IdentityType::Phone => normalize_phone(trimmed),
        IdentityType::Email => normalize_email(trimmed),
        IdentityType::Username => normalize_username(trimmed),
        IdentityType::EmployeeNo => normalize_employee_no(trimmed),
        IdentityType::Telegram => normalize_telegram_id(trimmed),
        IdentityType::Google
        | IdentityType::Apple
        | IdentityType::Facebook
        | IdentityType::Oidc(_)
        | IdentityType::External { .. } => normalize_case_sensitive_sub(trimmed),
    }
}

/// 严格 E.164 手机号规范化：去除空格/短横线/括号，要求 `+` 加 7..=15 位数字（首位非 0）。
fn normalize_phone(input: &str) -> Result<NormalizedIdentifier, IdentityError> {
    let mut cleaned = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, ' ' | '-' | '(' | ')' | '.') {
            continue;
        }
        cleaned.push(ch);
    }
    let Some(digits) = cleaned.strip_prefix('+') else {
        return Err(IdentityError::invalid_input(
            "phone",
            "phone must be in E.164 format starting with '+'",
        ));
    };
    if !(7..=15).contains(&digits.len())
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || digits.starts_with('0')
    {
        return Err(IdentityError::invalid_input(
            "phone",
            "phone must contain 7..=15 E.164 digits after '+'",
        ));
    }
    let key = format!("+{digits}");
    Ok(NormalizedIdentifier {
        raw: key.clone(),
        key,
    })
}

/// 邮箱规范化：`trim` 后转 ASCII 小写，校验基本 RFC 格式与长度上限 191。
fn normalize_email(input: &str) -> Result<NormalizedIdentifier, IdentityError> {
    if input.len() > 191 || input.chars().any(char::is_whitespace) {
        return Err(IdentityError::invalid_input(
            "email",
            "invalid email format or length",
        ));
    }
    let Some((local, domain)) = input.split_once('@') else {
        return Err(IdentityError::invalid_input(
            "email",
            "missing '@' in email",
        ));
    };
    if local.is_empty()
        || local.len() > 64
        || domain.is_empty()
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
        || domain.contains('@')
    {
        return Err(IdentityError::invalid_input(
            "email",
            "invalid email format",
        ));
    }
    let key = input.to_ascii_lowercase();
    Ok(NormalizedIdentifier {
        key,
        raw: input.to_owned(),
    })
}

/// 用户名规范化：NFKC 规整 + 拒绝不可见字符，转 ASCII 小写，满足 `^[a-z][a-z0-9_.-]{2,31}$`。
fn normalize_username(input: &str) -> Result<NormalizedIdentifier, IdentityError> {
    let nfkc: String = input.nfkc().collect();
    let trimmed = nfkc.trim();
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || is_invisible_or_bidi(ch))
    {
        return Err(IdentityError::invalid_input(
            "username",
            "username contains invisible or control characters",
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    if !(3..=32).contains(&bytes.len()) || !bytes[0].is_ascii_lowercase() {
        return Err(IdentityError::invalid_input(
            "username",
            "username must be 3..=32 ASCII chars starting with a letter",
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(IdentityError::invalid_input(
            "username",
            "username may only contain a-z, 0-9, '_', '.', '-'",
        ));
    }
    Ok(NormalizedIdentifier {
        key: lower,
        raw: trimmed.to_owned(),
    })
}

/// 工号规范化：纯数字字符串（1..=32 位）。
fn normalize_employee_no(input: &str) -> Result<NormalizedIdentifier, IdentityError> {
    if !(1..=32).contains(&input.len()) || !input.bytes().all(|b| b.is_ascii_digit()) {
        return Err(IdentityError::invalid_input(
            "employee_no",
            "employee_no must be 1..=32 ASCII digits",
        ));
    }
    Ok(NormalizedIdentifier {
        key: input.to_owned(),
        raw: input.to_owned(),
    })
}

/// Telegram 数字 `user_id` 规范化（严禁用可变 `@username` 作键）。
fn normalize_telegram_id(input: &str) -> Result<NormalizedIdentifier, IdentityError> {
    let parsed: i64 = input.parse().map_err(|_| {
        IdentityError::invalid_input("telegram", "telegram identifier must be positive user_id")
    })?;
    if parsed <= 0 {
        return Err(IdentityError::invalid_input(
            "telegram",
            "telegram user_id must be positive",
        ));
    }
    let canonical = parsed.to_string();
    Ok(NormalizedIdentifier {
        key: canonical.clone(),
        raw: canonical,
    })
}

/// 区分大小写的外部稳定主体标识（OAuth `sub` / 外部平台 `user_idx`），原样保留。
fn normalize_case_sensitive_sub(input: &str) -> Result<NormalizedIdentifier, IdentityError> {
    if input.len() > 191 || input.chars().any(char::is_whitespace) {
        return Err(IdentityError::invalid_input(
            "external_sub",
            "external subject must be 1..=191 non-whitespace bytes",
        ));
    }
    Ok(NormalizedIdentifier {
        key: input.to_owned(),
        raw: input.to_owned(),
    })
}

/// 规范化显示名（NFKC + 拒绝不可见字符 + 限制 1..=128 字符）。
pub fn normalize_display_name(input: &str) -> Result<String, IdentityError> {
    let nfkc: String = input.nfkc().collect();
    let trimmed = nfkc.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 128
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || is_invisible_or_bidi(ch))
    {
        return Err(IdentityError::invalid_input(
            "display_name",
            "display_name must be 1..=128 visible characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// 校验 IANA 时区名称合法性（如 `Asia/Dubai`、`UTC`、`America/New_York`）。
pub fn validate_iana_timezone(tz: &str) -> Result<String, IdentityError> {
    let trimmed = tz.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(IdentityError::invalid_input(
            "timezone",
            "timezone must be 1..=64 characters",
        ));
    }
    // 复用 kxed_utils 校验合法 IANA 时区（底层调用 jiff::tz::TimeZone::get）。
    kxed_utils::time::BusinessDay::parse(trimmed)
        .map_err(|_| IdentityError::invalid_input("timezone", "invalid IANA timezone"))?;
    Ok(trimmed.to_owned())
}

/// 校验 BCP 47 语言标签（如 `zh-CN`、`en-US`、`hi-IN`、`ur-PK`）。
pub fn validate_locale_tag(locale: &str) -> Result<String, IdentityError> {
    let trimmed = locale.trim();
    if !(2..=16).contains(&trimmed.len())
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || trimmed.starts_with('-')
        || trimmed.ends_with('-')
        || trimmed.contains("--")
    {
        return Err(IdentityError::invalid_input(
            "preferred_locale",
            "invalid BCP 47 locale tag",
        ));
    }
    Ok(trimmed.to_owned())
}

/// 对外日志与审计流水的标识脱敏展示（手机号/邮箱打码，不暴露明文 PII）。
pub fn mask_identifier(identity_type: &IdentityType, value: &str) -> String {
    match identity_type {
        IdentityType::Phone => {
            let chars: Vec<char> = value.chars().collect();
            if chars.len() <= 6 {
                "***".to_owned()
            } else {
                let head: String = chars[..3].iter().collect();
                let tail: String = chars[chars.len() - 4..].iter().collect();
                format!("{head}****{tail}")
            }
        }
        IdentityType::Email => match value.split_once('@') {
            Some((local, domain)) => {
                let prefix: String = local.chars().take(2).collect();
                format!("{prefix}***@{domain}")
            }
            None => "***".to_owned(),
        },
        _ => {
            let chars: Vec<char> = value.chars().collect();
            if chars.len() <= 4 {
                "***".to_owned()
            } else {
                let head: String = chars[..2].iter().collect();
                let tail: String = chars[chars.len() - 2..].iter().collect();
                format!("{head}***{tail}")
            }
        }
    }
}
