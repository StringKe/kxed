//! session cookie 的保护密钥：显式配置或从 `app.key` 派生，第一把签发，其余只用于验证。

use crate::config::cookie::decode_key;
use crate::SessionConfig;
use axum::extract::Request;
use axum::http::header::COOKIE;
use axum::http::HeaderValue;
use kxed_core::crypto::{AppConfig, AppKey};
use kxed_core::{ConfigError, ConfigSection};
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::Service;
use tower_cookies::cookie::{Cookie, CookieJar};
use tower_cookies::Key;
use zeroize::Zeroizing;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;

/// `AppKey::derive` 的用途名；改动它等于换掉全部 session cookie 的密钥。
const DERIVED_PURPOSE: &str = "session cookie";
/// `cookie` crate 的 `Key` 固定 64 字节：前半签名，后半加密。
const KEY_BYTES: usize = 64;

#[derive(Clone)]
pub(crate) struct CookieKeys {
    pub(crate) private: bool,
    pub(crate) current: Key,
    pub(crate) previous: Vec<Key>,
}

/// 预检与 start 共用：缺显式 key 又缺 `app.key` 时两处给出同一条错误，错误不回显密钥。
pub(crate) fn resolve(
    config: &SessionConfig,
    app: &AppConfig,
) -> Result<Option<CookieKeys>, ConfigError> {
    let Some((private, explicit, previous)) = config.cookie.protection.keys() else {
        return Ok(None);
    };
    let (current, previous) = match explicit {
        Some(key) => (
            decode_key(key)?,
            previous
                .iter()
                .map(decode_key)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => {
            let mut keys = app.keys().map(derived);
            let current = keys.next().ok_or_else(|| {
                ConfigError::section(
                    SessionConfig::NAMESPACE,
                    "session.cookie.protection.mode = signed or private needs a key: set app.key (KXED__APP__KEY, the session key is derived from it) or session.cookie.protection.key_base64",
                )
            })?;
            (current, keys.collect())
        }
    };
    Ok(Some(CookieKeys {
        private,
        current,
        previous,
    }))
}

fn derived(key: &AppKey) -> Key {
    let mut bytes = Zeroizing::new([0u8; KEY_BYTES]);
    key.derive(DERIVED_PURPOSE, bytes.as_mut_slice());
    Key::from(bytes.as_slice())
}

/// 请求带来的 session cookie 只能用旧 key 验过时，在 session 层读到它之前换成当前 key 重签的值，
/// 并在 request extensions 留下 [`Reissued`]，响应期据此重发 cookie；轮换期间登录态因此不中断。
pub(crate) struct Reissuer {
    name: String,
    keys: CookieKeys,
}

/// 本次请求的 session cookie 已按当前 key 重签，响应要重发它。
#[derive(Clone, Copy)]
pub(crate) struct Reissued;

impl Reissuer {
    /// 没有旧 key 时不必改写任何请求，返回 `None`。
    pub(crate) fn new(name: &str, keys: CookieKeys) -> Option<Arc<Self>> {
        (!keys.previous.is_empty()).then(|| {
            Arc::new(Self {
                name: name.to_owned(),
                keys,
            })
        })
    }

    pub(crate) fn rewrite(&self, request: &mut Request) {
        let mut changed = false;
        let values: Vec<HeaderValue> = request
            .headers()
            .get_all(COOKIE)
            .iter()
            .map(|value| match self.rewrite_header(value) {
                Some(fresh) => {
                    changed = true;
                    fresh
                }
                None => value.clone(),
            })
            .collect();
        if !changed {
            return;
        }
        let headers = request.headers_mut();
        headers.remove(COOKIE);
        for value in values {
            headers.append(COOKIE, value);
        }
        request.extensions_mut().insert(Reissued);
    }

    /// 与 tower-cookies 相同地按 `;` 切分并百分号解码；只替换本 cookie 名的值，其余原样保留。
    fn rewrite_header(&self, value: &HeaderValue) -> Option<HeaderValue> {
        let text = value.to_str().ok()?;
        let mut changed = false;
        let pairs: Vec<String> = text
            .split(';')
            .map(|pair| match Cookie::parse_encoded(pair.to_owned()) {
                Ok(cookie) if cookie.name() == self.name => match self.reissue(cookie.value()) {
                    Some(fresh) => {
                        changed = true;
                        format!("{}={fresh}", self.name)
                    }
                    None => pair.trim().to_owned(),
                },
                _ => pair.trim().to_owned(),
            })
            .collect();
        if !changed {
            return None;
        }
        HeaderValue::from_str(&pairs.join("; ")).ok()
    }

    /// 当前 key 验得过或任何旧 key 都验不过时返回 `None`，交给 session 层按原值处理。
    pub(crate) fn reissue(&self, value: &str) -> Option<String> {
        if self.open(&self.keys.current, value).is_some() {
            return None;
        }
        let plain = self
            .keys
            .previous
            .iter()
            .find_map(|key| self.open(key, value))?;
        let mut jar = CookieJar::new();
        let cookie = Cookie::new(self.name.clone(), plain);
        if self.keys.private {
            jar.private_mut(&self.keys.current).add(cookie);
        } else {
            jar.signed_mut(&self.keys.current).add(cookie);
        }
        jar.get(&self.name).map(|cookie| cookie.value().to_owned())
    }

    pub(crate) fn open(&self, key: &Key, value: &str) -> Option<String> {
        let mut jar = CookieJar::new();
        jar.add_original(Cookie::new(self.name.clone(), value.to_owned()));
        let opened = if self.keys.private {
            jar.private(key).get(&self.name)
        } else {
            jar.signed(key).get(&self.name)
        };
        opened.map(|cookie| cookie.value().to_owned())
    }
}

/// session 层最外侧的一层：在 CookieManager 解析 cookie 之前改写请求头。
#[derive(Clone)]
pub(crate) struct Reissue<S> {
    inner: S,
    reissuer: Option<Arc<Reissuer>>,
}

impl<S> Reissue<S> {
    pub(crate) fn new(inner: S, reissuer: Option<Arc<Reissuer>>) -> Self {
        Self { inner, reissuer }
    }
}

impl<S: Service<Request>> Service<Request> for Reissue<S> {
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), S::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> S::Future {
        if let Some(reissuer) = &self.reissuer {
            reissuer.rewrite(&mut request);
        }
        self.inner.call(request)
    }
}
