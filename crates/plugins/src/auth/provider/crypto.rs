use super::{OAuthErrorCode, OAuthProviderError};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::hmac;
use sha2::{Digest, Sha256};
use std::time::UNIX_EPOCH;

const TOKEN_ENTROPY_BYTES: usize = 32;
const DEVICE_CODE_ENTROPY_BYTES: usize = 32;
/// RFC 8628 §6.1 推荐的 20 字符去混淆字母表（去除易混淆的元音及 0/1/O/I/L）。
const USER_CODE_ALPHABET: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";
const USER_CODE_RAW_LEN: usize = 8;

/// 对凭据原文（授权码、令牌、设备码、用户码、客户端密钥）计算小写十六进制 SHA-256 摘要，持久化层只存摘要。
pub fn hash_secret(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    const_hex::encode(digest)
}

/// 常数时间字节串相等校验。
pub fn is_constant_time_eq(left: &str, right: &str) -> bool {
    kxed_utils::codec::is_constant_time_eq(left.as_bytes(), right.as_bytes())
}

/// 生成带可选前缀的高熵 URL 安全随机令牌（256-bit CSPRNG 熵）。
pub fn generate_token(prefix: &str) -> Result<String, OAuthProviderError> {
    let mut bytes = [0_u8; TOKEN_ENTROPY_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| OAuthProviderError::EntropyUnavailable)?;
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    if prefix.is_empty() {
        Ok(encoded)
    } else {
        Ok(format!("{prefix}{encoded}"))
    }
}

/// 生成 RFC 8628 设备码（256-bit 随机串）。
pub fn generate_device_code() -> Result<String, OAuthProviderError> {
    let mut bytes = [0_u8; DEVICE_CODE_ENTROPY_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| OAuthProviderError::EntropyUnavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// 生成易读的 8 位去混淆用户码（格式化为 `XXXX-XXXX`）。
pub fn generate_user_code() -> Result<String, OAuthProviderError> {
    let mut raw = [0_u8; 32];
    getrandom::fill(&mut raw).map_err(|_| OAuthProviderError::EntropyUnavailable)?;
    let mut chars = Vec::with_capacity(USER_CODE_RAW_LEN);
    // 拒绝采样消除模偏置（240 是 20 的整数倍）。
    for byte in raw {
        if byte < 240 {
            chars.push(USER_CODE_ALPHABET[(byte % 20) as usize] as char);
            if chars.len() == USER_CODE_RAW_LEN {
                break;
            }
        }
    }
    while chars.len() < USER_CODE_RAW_LEN {
        let mut extra = [0_u8; 16];
        getrandom::fill(&mut extra).map_err(|_| OAuthProviderError::EntropyUnavailable)?;
        for byte in extra {
            if byte < 240 {
                chars.push(USER_CODE_ALPHABET[(byte % 20) as usize] as char);
                if chars.len() == USER_CODE_RAW_LEN {
                    break;
                }
            }
        }
    }
    let left: String = chars[..4].iter().collect();
    let right: String = chars[4..].iter().collect();
    Ok(format!("{left}-{right}"))
}

/// 规范化用户输入的用户码：去空白与连字符、转大写，便于匹配存储哈希。
pub fn normalize_user_code(input: &str) -> String {
    input
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
        .collect()
}

/// 校验 RFC 7636 PKCE `code_verifier` 格式并比对 S256 `code_challenge`。
pub fn validate_pkce_s256(
    code_verifier: &str,
    expected_challenge: &str,
) -> Result<(), OAuthProviderError> {
    if !(43..=128).contains(&code_verifier.len())
        || !code_verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidGrant,
            "invalid PKCE code_verifier format",
        ));
    }
    let computed = crate::auth::oauth::pkce_s256_challenge(code_verifier);
    if !is_constant_time_eq(&computed, expected_challenge) {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidGrant,
            "PKCE code_verifier does not match code_challenge",
        ));
    }
    Ok(())
}

/// 校验 PKCE `code_challenge` 的合法性（必须为 S256 产生的 43 字节 Base64URL）。
pub fn validate_pkce_challenge(
    challenge: &str,
    method: Option<&str>,
) -> Result<(), OAuthProviderError> {
    match method {
        Some("S256") => {}
        Some(_) => {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "only PKCE code_challenge_method=S256 is supported",
            ));
        }
        None => {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "PKCE code_challenge_method=S256 is required",
            ));
        }
    }
    if challenge.len() != 43
        || !challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(OAuthProviderError::protocol(
            OAuthErrorCode::InvalidRequest,
            "invalid PKCE code_challenge format",
        ));
    }
    Ok(())
}

/// 按 OIDC Core §3.1.3.6 计算 `at_hash`（RS256/ES256 均使用 SHA-256 左半 128 位 Base64URL）。
pub fn compute_at_hash(access_token: &str) -> String {
    let digest = Sha256::digest(access_token.as_bytes());
    URL_SAFE_NO_PAD.encode(&digest[..16])
}

/// 用 HMAC-SHA256 签发短效防 CSRF 表单载荷（格式 `<payload_b64>.<sig_b64>`）。
pub fn sign_csrf_payload(secret: &[u8], payload: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let tag = hmac::sign(&key, payload);
    format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(payload),
        URL_SAFE_NO_PAD.encode(tag.as_ref())
    )
}

/// 校验并解包防 CSRF 签名载荷。
pub fn verify_csrf_payload(secret: &[u8], token: &str) -> Result<Vec<u8>, OAuthProviderError> {
    let (payload_b64, sig_b64) = token.split_once('.').ok_or_else(|| {
        OAuthProviderError::protocol(OAuthErrorCode::InvalidRequest, "malformed CSRF token")
    })?;
    let payload = URL_SAFE_NO_PAD.decode(payload_b64).map_err(|_| {
        OAuthProviderError::protocol(OAuthErrorCode::InvalidRequest, "invalid CSRF payload")
    })?;
    let sig = URL_SAFE_NO_PAD.decode(sig_b64).map_err(|_| {
        OAuthProviderError::protocol(OAuthErrorCode::InvalidRequest, "invalid CSRF signature")
    })?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    hmac::verify(&key, &payload, &sig).map_err(|_| {
        OAuthProviderError::protocol(OAuthErrorCode::AccessDenied, "CSRF verification failed")
    })?;
    Ok(payload)
}

/// 使用框架统一应用时钟取得当前 Unix 秒（测试可由 `TestClock` 控制）。
pub fn now_unix_secs() -> Result<i64, OAuthProviderError> {
    let duration = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| OAuthProviderError::internal("system clock is before UNIX_EPOCH"))?;
    i64::try_from(duration.as_secs())
        .map_err(|_| OAuthProviderError::internal("system clock timestamp overflow"))
}

/// 拆分并去重规范化空格分隔的 scope 列表。
pub fn parse_scopes(raw: &str) -> Vec<String> {
    let mut scopes = Vec::new();
    for item in raw.split_whitespace() {
        if !item.is_empty() && !scopes.iter().any(|existing| existing == item) {
            scopes.push(item.to_owned());
        }
    }
    scopes
}

/// 将字符串按 HTML 安全转义（用于同意页、设备确认页与登出确认页防 XSS）。
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            other => out.push(other),
        }
    }
    out
}
