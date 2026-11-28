//! `session_cookie_reissue` 模糊测试入口：验证任意 `Cookie` 请求头经轮换密钥改写后可由当前密钥正常解封且不发生 panic。

use super::{CookieKeys, Reissued, Reissuer};
use axum::extract::Request;
use axum::http::header::COOKIE;
use axum::http::HeaderValue;
use tower_cookies::cookie::{Cookie, CookieJar};
use tower_cookies::Key;

const NAME: &str = "id";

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
