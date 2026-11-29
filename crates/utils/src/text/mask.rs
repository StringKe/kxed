//! 敏感文本字段脱敏：手机号、邮箱、Token 与 URL 凭据。

/// 脱敏手机号：长度大于等于 7 时保留前 3 位与后 4 位，其余短号码全部替换为 `***`。
pub fn mask_phone(phone: &str) -> String {
    let trimmed = phone.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() < 7 {
        return "***".to_owned();
    }
    let prefix: String = chars[..3].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}****{suffix}")
}

/// 脱敏邮箱地址：保留域名，本地部分保留首字符（长度 >= 4 时同时保留末字符）。
pub fn mask_email(email: &str) -> String {
    let trimmed = email.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return "***".to_owned();
    };
    if local.is_empty() || domain.is_empty() {
        return "***".to_owned();
    }
    let chars: Vec<char> = local.chars().collect();
    let masked_local = match chars.len() {
        1 => "*".to_owned(),
        2..=3 => format!("{}***", chars[0]),
        len => format!("{}***{}", chars[0], chars[len - 1]),
    };
    format!("{masked_local}@{domain}")
}

/// 脱敏令牌或密钥：长度大于等于 12 时保留前 4 位与后 4 位，否则统一返回 `***`。
pub fn mask_token(token: &str) -> String {
    let trimmed = token.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() < 12 {
        return "***".to_owned();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}***{suffix}")
}

/// 脱敏 URL 中的用户名密码凭据，将 `scheme://user:pass@host` 改写为 `scheme://user:***@host`。
pub fn mask_url_credentials(raw: &str) -> String {
    let Some((scheme, rest)) = raw.split_once("://") else {
        return raw.to_owned();
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(authority_end);
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return raw.to_owned();
    };
    let masked_userinfo = match userinfo.split_once(':') {
        Some((user, _)) if !user.is_empty() => format!("{user}:***"),
        _ => "***".to_owned(),
    };
    format!("{scheme}://{masked_userinfo}@{host}{suffix}")
}
