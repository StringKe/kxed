//! 会话 Cookie 保护密钥解析与平滑轮换：优先读取显式密钥，省略时从 `app.key` 派生，首把密钥签发，其余密钥仅用于验签与重签。

use crate::session::config::cookie::decode_key;
use crate::session::{CookieProtection, SessionConfig};
use axum::extract::Request;
use axum::http::header::COOKIE;
use axum::http::HeaderValue;
use kxed_core::crypto::{AppConfig, AppKey};
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::Service;
use tower_cookies::cookie::{Cookie, CookieJar};
use tower_cookies::Key;
use zeroize::Zeroizing;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;

/// `AppKey::derive` 的固定上下文标签，保证同一 `app.key` 跨版本派生一致的 Cookie 密钥。
const DERIVED_PURPOSE: &str = "session cookie";
const KEY_BYTES: usize = 64;

#[derive(Clone)]
pub(crate) struct CookieKeys {
    pub(crate) private: bool,
    pub(crate) current: Key,
    pub(crate) previous: Vec<Key>,
}

/// `session.backend = "cookie"` 专用的 AEAD 密钥环（复用 `kxed_core::crypto::AppKey`）。
#[derive(Clone)]
pub(crate) struct CookieSessionKeys {
    pub(crate) current: AppKey,
    pub(crate) previous: Vec<AppKey>,
}

pub(crate) fn resolve_cookie_session(
    config: &SessionConfig,
    explicit_mode: bool,
    app: &AppConfig,
    shared_key: Option<&SecretString>,
) -> Result<CookieSessionKeys, ConfigError> {
    if let Some(key) = shared_key {
        return Ok(CookieSessionKeys {
            current: decode_app_key(key)?,
            previous: Vec::new(),
        });
    }
    let (explicit, previous) = match &config.cookie.protection {
        CookieProtection::Private { key, previous_keys } => {
            (key.as_ref(), previous_keys.as_slice())
        }
        CookieProtection::Plaintext if !explicit_mode => (None, &[][..]),
        CookieProtection::Plaintext | CookieProtection::Signed { .. } => {
            return Err(ConfigError::section(
                SessionConfig::NAMESPACE,
                "session.backend = \"cookie\" requires encrypted cookies: omit session.cookie.protection.mode or set it to \"private\"",
            ));
        }
    };
    let (current, previous) = match explicit {
        Some(key) => (
            decode_app_key(key)?,
            previous
                .iter()
                .map(decode_app_key)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => {
            let mut keys = app.keys().cloned();
            let current = keys.next().ok_or_else(|| {
                ConfigError::section(
                    SessionConfig::NAMESPACE,
                    "session.backend = \"cookie\" requires an encryption key: set app.key (KXED__APP__KEY) or session.cookie.protection.key",
                )
            })?;
            (current, keys.collect())
        }
    };
    Ok(CookieSessionKeys { current, previous })
}

fn decode_app_key(secret: &SecretString) -> Result<AppKey, ConfigError> {
    AppKey::from_base64(secret.expose_secret()).map_err(|_| {
        ConfigError::section(
            SessionConfig::NAMESPACE,
            "session cookie protection key must be valid base64 for at least 64 bytes",
        )
    })
}

pub(crate) fn resolve(
    config: &SessionConfig,
    app: &AppConfig,
    shared_key: Option<&SecretString>,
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
        None => match shared_key {
            Some(key) => (derived(&decode_app_key(key)?), Vec::new()),
            None => {
                let mut keys = app.keys().map(derived);
                let current = keys.next().ok_or_else(|| {
                    ConfigError::section(
                        SessionConfig::NAMESPACE,
                        "session.cookie.protection.mode = signed or private needs a key: set app.key (KXED__APP__KEY, the session key is derived from it) or session.cookie.protection.key",
                    )
                })?;
                (current, keys.collect())
            }
        },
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

/// 当请求携带由 `previous` 密钥保护的 Cookie 时，在进入会话层前将其重签为 `current` 密钥并标记 [`Reissued`]，使响应平滑下发新值。
pub(crate) struct Reissuer {
    name: String,
    keys: CookieKeys,
}

#[derive(Clone, Copy)]
pub(crate) struct Reissued;

impl Reissuer {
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
