//! fuzz target `app_signed_token` 的入口：输入是 `purpose`、`0` 字节与 token，或 `1` 字节开头的 `path?query`。

use super::{AppKey, Signer};
use std::time::Duration;

const FUZZ_KEY: [u8; 64] = [7; 64];

fn signer() -> Signer {
    Signer::new(AppKey::from_bytes(&FUZZ_KEY).expect("fixed fuzz key"))
}

/// 验过的 token 再签一次必须能验回同一个载荷；验不过的输入只要求不 panic。
pub fn signed_token(data: &[u8]) -> bool {
    let signer = signer();
    if let Some(url) = data.strip_prefix(&[1]) {
        let Ok(url) = std::str::from_utf8(url) else {
            return false;
        };
        let (path, query) = match url.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (url, None),
        };
        return signer.verify_url(path, query).is_ok();
    }
    let mut parts = data.splitn(2, |byte| *byte == 0);
    let (Some(Ok(purpose)), Some(Ok(token))) = (
        parts.next().map(std::str::from_utf8),
        parts.next().map(std::str::from_utf8),
    ) else {
        return false;
    };
    let Ok(payload) = signer.verify_token::<serde_json::Value>(purpose, token) else {
        return false;
    };
    let reissued = signer
        .sign_token(purpose, &payload, Duration::from_secs(3_600))
        .expect("a verified payload signs again");
    let reopened = signer.verify_token::<serde_json::Value>(purpose, &reissued);
    assert_eq!(reopened.ok(), Some(payload));
    true
}

/// 合法种子：一个不过期的 token 与一个签名 URL。
pub fn seeds() -> Vec<Vec<u8>> {
    let signer = signer();
    let century = Duration::from_secs(100 * 365 * 24 * 3_600);
    let token = signer
        .sign_token(
            "invite",
            &serde_json::json!({"team": 7, "role": "member"}),
            century,
        )
        .expect("seed token");
    let url = signer
        .sign_url("/unsubscribe?u=7&list=news", None)
        .expect("seed url");
    let mut token_seed = b"invite\0".to_vec();
    token_seed.extend_from_slice(token.as_bytes());
    let mut url_seed = vec![1];
    url_seed.extend_from_slice(url.as_bytes());
    vec![token_seed, url_seed]
}
