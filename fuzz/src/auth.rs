//! 两步验证的文本输入：TOTP 密钥的 base32、登录时提交的验证码与恢复码；JWT 与存储记录的种子来自 `kxed_plugins::auth::fuzz_entry`。

use kxed_plugins::auth::{hash_recovery_code, matches_recovery_code, TotpSecret};

const NOW: i64 = 1_700_000_000;

/// 输入按第一个 0 字节分成密钥文本与提交的码。解出的密钥写回 base32 必须解回同一密钥；命中的验证码在记下 step 后不能再命中同一或更早的 step；格式合法的恢复码对自己的摘要必须验过，任意文本当作摘要时不 panic。
pub fn totp_input(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let (secret_text, code) = text.split_once('\0').unwrap_or((text, ""));
    let mut accepted = false;
    if let Ok(secret) = TotpSecret::from_base32(secret_text) {
        let again = TotpSecret::from_base32(&secret.base32()).expect("base32 round trip");
        assert_eq!(again.as_bytes(), secret.as_bytes());
        if let Some(step) = secret.verify(code, NOW, None) {
            if let Some(later) = secret.verify(code, NOW, Some(step)) {
                assert!(later > step, "step {later} replayed after {step}");
            }
        }
        accepted = true;
    }
    if let Ok(Some(digest)) = hash_recovery_code(code) {
        assert!(matches_recovery_code(code, &digest), "{code:?}");
        accepted = true;
    }
    let _ = matches_recovery_code(code, secret_text);
    accepted
}

pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let jwt = kxed_plugins::auth::fuzz_entry::jwt_seeds()
        .into_iter()
        .map(|seed| ("auth_jwt_claims", seed));
    let stored = kxed_plugins::auth::fuzz_entry::stored_session_seeds()
        .into_iter()
        .map(|seed| ("auth_stored_session", seed));
    [
        "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ\0287082",
        "gezd gnbv gy3t qojq gezd gnbv gy3t qojq\0 005924 ",
        "not-a-secret\0abcde-f0123-45678-9abcd",
        "0123456789abcdef0123:00\0ABCDEF0123456789ABCD",
    ]
    .into_iter()
    .map(|seed| ("totp_input", seed.as_bytes().to_vec()))
    .chain(jwt)
    .chain(stored)
    .collect()
}
