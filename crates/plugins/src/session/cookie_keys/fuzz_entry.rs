//! `session_cookie_reissue` 与 `session_cookie_parse` 模糊测试入口：覆盖轮换重签、无状态 AEAD Cookie 解封与 signed/private Cookie 解析。

use super::{CookieKeys, CookieSessionKeys, Reissued, Reissuer};
use crate::session::store::cookie::cipher::{
    extract_cookie_value, CookiePayload, CookieSessionCipher, MAX_COOKIE_VALUE_BYTES,
};
use axum::extract::Request;
use axum::http::header::COOKIE;
use axum::http::{HeaderMap, HeaderValue};
use kxed_core::crypto::AppKey;
use std::collections::HashMap;
use tower_cookies::cookie::{Cookie, CookieJar};
use tower_cookies::Key;
use tower_sessions::session::Id;

const NAME: &str = "id";
const FIXED_NOW_UNIX: i64 = 1_750_000_000;

fn reissuer(private: bool) -> (Reissuer, Key) {
    let previous = Key::from(&[2u8; 64]);
    let reissuer = Reissuer {
        name: NAME.to_owned(),
        keys: CookieKeys {
            private,
            current: Key::from(&[1u8; 64]),
            previous: vec![previous.clone()],
        },
    };
    (reissuer, previous)
}

fn aead_cipher() -> CookieSessionCipher {
    let current = AppKey::from_bytes(&[1u8; 64]).expect("current fuzz app key");
    let previous = AppKey::from_bytes(&[2u8; 64]).expect("previous fuzz app key");
    CookieSessionCipher::new(CookieSessionKeys {
        current,
        previous: vec![previous],
    })
}

/// 首字节最低位选择 `signed` 或 `private` 模式，其余字节作为 `Cookie` 请求头输入。
pub fn reissue(data: &[u8]) -> bool {
    let Some((mode, header)) = data.split_first() else {
        return false;
    };
    let Ok(value) = HeaderValue::from_bytes(header) else {
        return false;
    };
    let (reissuer, _) = reissuer(mode & 1 == 1);
    let mut request = Request::new(axum::body::Body::empty());
    request.headers_mut().insert(COOKIE, value.clone());
    reissuer.rewrite(&mut request);
    if request.extensions().get::<Reissued>().is_none() {
        assert_eq!(request.headers().get(COOKIE), Some(&value));
        return false;
    }
    let rewritten = request.headers().get(COOKIE).expect("a rewritten header");
    let text = rewritten
        .to_str()
        .expect("a rewritten header is visible ASCII");
    let reissued = text
        .split(';')
        .filter_map(|pair| Cookie::parse_encoded(pair.to_owned()).ok())
        .filter(|cookie| cookie.name() == NAME)
        .filter_map(|cookie| reissuer.open(&reissuer.keys.current, cookie.value()))
        .count();
    assert!(
        reissued > 0,
        "the reissued value opens under the current key"
    );
    true
}

/// 首字节对 3 取余选模式：0 为无状态 AEAD Cookie 解封，1 为 signed，2 为 private；其余字节作 `Cookie` 请求头。
pub fn parse(data: &[u8]) -> bool {
    let Some((mode, header)) = data.split_first() else {
        return false;
    };
    let Ok(value) = HeaderValue::from_bytes(header) else {
        return false;
    };
    let mut headers = HeaderMap::new();
    headers.insert(COOKIE, value);
    let Some(raw) = extract_cookie_value(&headers, NAME) else {
        return false;
    };
    match mode % 3 {
        0 => {
            let cipher = aead_cipher();
            let Some(unsealed) = cipher.unseal(NAME, &raw, FIXED_NOW_UNIX) else {
                return false;
            };
            assert_eq!(unsealed.payload.v, 1);
            assert!(unsealed.payload.exp > FIXED_NOW_UNIX);
            let rekeyed = cipher
                .seal(NAME, &unsealed.payload, MAX_COOKIE_VALUE_BYTES)
                .expect("unsealed cookie payload re-seals");
            let again = cipher
                .unseal(NAME, &rekeyed, FIXED_NOW_UNIX)
                .expect("rekeyed cookie unseals");
            assert!(!again.reissue);
            assert_eq!(again.payload.id, unsealed.payload.id);
            assert_eq!(again.payload.exp, unsealed.payload.exp);
            assert_eq!(again.payload.created, unsealed.payload.created);
            assert_eq!(again.payload.data, unsealed.payload.data);
            true
        }
        kind => {
            let private = kind == 2;
            let (reissuer, _) = reissuer(private);
            let opened = reissuer.open(&reissuer.keys.current, &raw).or_else(|| {
                reissuer
                    .keys
                    .previous
                    .iter()
                    .find_map(|key| reissuer.open(key, &raw))
            });
            let Some(plain) = opened else {
                return false;
            };
            let mut jar = CookieJar::new();
            let cookie = Cookie::new(NAME, plain.clone());
            if private {
                jar.private_mut(&reissuer.keys.current).add(cookie);
            } else {
                jar.signed_mut(&reissuer.keys.current).add(cookie);
            }
            let encoded = jar.get(NAME).expect("re-encoded cookie").value().to_owned();
            assert_eq!(reissuer.open(&reissuer.keys.current, &encoded), Some(plain));
            true
        }
    }
}

/// 生成 `signed` 与 `private` 模式各一条由轮换前密钥签发的种子语料。
pub fn seeds() -> Vec<Vec<u8>> {
    [false, true]
        .into_iter()
        .map(|private| {
            let (_, previous) = reissuer(private);
            let mut jar = CookieJar::new();
            let cookie = Cookie::new(NAME, "9c4f1d0e-session-id");
            if private {
                jar.private_mut(&previous).add(cookie);
            } else {
                jar.signed_mut(&previous).add(cookie);
            }
            let value = jar.get(NAME).expect("seed cookie").value().to_owned();
            let mut seed = vec![u8::from(private)];
            seed.extend(format!("theme=dark; {NAME}={value}").into_bytes());
            seed
        })
        .collect()
}

/// 生成无状态 AEAD、`signed`、`private` 三种会话 Cookie 解析种子。
pub fn parse_seeds() -> Vec<Vec<u8>> {
    let cipher = aead_cipher();
    let mut data = HashMap::new();
    data.insert("uid".to_owned(), serde_json::json!(42));
    let payload = CookiePayload::new(Id(7), FIXED_NOW_UNIX + 3600, FIXED_NOW_UNIX, data);
    let token = cipher
        .seal(NAME, &payload, MAX_COOKIE_VALUE_BYTES)
        .expect("aead seed seals");
    let mut aead_seed = vec![0u8];
    aead_seed.extend(format!("pref=1; {NAME}={token}").into_bytes());

    let mut out = vec![aead_seed];
    for (mode, private) in [(1u8, false), (2u8, true)] {
        let (reissuer, _) = reissuer(private);
        let mut jar = CookieJar::new();
        let cookie = Cookie::new(NAME, "session-42");
        if private {
            jar.private_mut(&reissuer.keys.current).add(cookie);
        } else {
            jar.signed_mut(&reissuer.keys.current).add(cookie);
        }
        let value = jar.get(NAME).expect("seed cookie").value().to_owned();
        let mut seed = vec![mode];
        seed.extend(format!("theme=dark; {NAME}={value}").into_bytes());
        out.push(seed);
    }
    out
}
