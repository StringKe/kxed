//! 门禁扮演 dave 的验证器 App：与 `examples/fly-tenant/src/seed.rs` 的 `DAVE_TOTP_SECRET` 必须逐字节一致。

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use std::time::{SystemTime, UNIX_EPOCH};

const DAVE_TOTP_SECRET: &[u8; 20] = b"kxed-fly-tenant-dave";
const STEP_SECONDS: u64 = 30;

/// 离下一步不足 3 秒时先等到下一步，避免码在请求途中过期、把合法登录误判成失败。
pub fn dave_code() -> String {
    let mut now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    if now % STEP_SECONDS >= STEP_SECONDS - 3 {
        std::thread::sleep(std::time::Duration::from_secs(
            STEP_SECONDS - now % STEP_SECONDS,
        ));
        now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
    }
    code_at(DAVE_TOTP_SECRET, now / STEP_SECONDS)
}

fn code_at(secret: &[u8], step: u64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC accepts keys of any length");
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[digest.len() - 1] & 0x0f);
    let value = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    format!("{:06}", value % 1_000_000)
}

#[cfg(test)]
mod tests {
    #[test]
    fn matches_the_rfc_6238_sha1_vector() {
        assert_eq!(super::code_at(b"12345678901234567890", 1), "287082");
    }
}
