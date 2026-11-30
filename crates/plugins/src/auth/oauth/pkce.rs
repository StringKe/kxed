use super::{OAuthError, OAuthPendingState};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::time::UNIX_EPOCH;
use subtle::ConstantTimeEq;

/// 32 字节（256 位）随机熵经 Base64URL 编码后为 43 字符，满足 RFC 7636 对 `code_verifier` 的最小长度与字符集要求。
const ENTROPY_BYTES: usize = 32;

/// 使用操作系统 CSPRNG 生成 256 位 URL 安全随机串，用于 `state`、`nonce` 与 PKCE `code_verifier`。
pub(crate) fn random_urlsafe_token() -> Result<String, OAuthError> {
    let mut bytes = [0_u8; ENTROPY_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| OAuthError::EntropyUnavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// 按 RFC 7636 计算 PKCE S256 挑战串：`BASE64URL(SHA256(ASCII(code_verifier)))`。
pub fn pkce_s256_challenge(code_verifier: &str) -> String {
    let digest = Sha256::digest(code_verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// 对 `state` 与 `nonce` 执行常量时间字节比较，避免时序侧信道。
pub(crate) fn constant_time_eq(left: &str, right: &str) -> bool {
    !left.is_empty() && !right.is_empty() && bool::from(left.as_bytes().ct_eq(right.as_bytes()))
}

/// 校验回调携带的 `state`、提供商归属以及有效期；不匹配优先按 `StateMismatch` 拒绝，过期返回 `StateExpired`。
pub(crate) fn validate_pending_state(
    provider: &str,
    returned_state: &str,
    pending: &OAuthPendingState,
    now_unix: i64,
) -> Result<(), OAuthError> {
    if pending.provider != provider || !constant_time_eq(returned_state, &pending.state) {
        return Err(OAuthError::StateMismatch);
    }
    if pending.is_expired(now_unix) {
        return Err(OAuthError::StateExpired);
    }
    Ok(())
}

/// 按框架统一应用时钟取得当前 Unix 秒，便于单测通过 `TestClock` 精确推进时间。
pub(crate) fn now_unix_secs() -> Result<i64, OAuthError> {
    let duration = kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| OAuthError::invalid_input("system clock is before UNIX_EPOCH"))?;
    i64::try_from(duration.as_secs())
        .map_err(|_| OAuthError::invalid_input("system clock timestamp overflow"))
}
