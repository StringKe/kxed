use super::cipher::Crypto;
use super::key::{mac_matches, AppKey, Keyring, MacInput};
use crate::{AppCtx, AppErr, StatusCode};
use axum::extract::FromRequestParts;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Request, Response};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use cookie::CookieJar;
pub use cookie::{Cookie, SameSite};
use parking_lot::Mutex;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use tower::{Layer, Service};

const SIGNED_DOMAIN: &str = "kxed signed cookie v1";
const PRIVATE_CONTEXT: &[u8] = b"kxed private cookie v1:";

/// 本次请求的 cookie：读请求带来的，写入的在响应时变成 `Set-Cookie`。handler 里改了就生效，不必放进返回值。
/// `add` 系列未写的属性取缺省 `Path=/`、`HttpOnly`、`SameSite=Lax`；signed 与 private 用 `app.key`。
#[derive(Clone)]
pub struct Cookies {
    jar: Arc<Mutex<CookieJar>>,
    keys: Option<Keyring>,
}

#[derive(Clone)]
struct JarHandle(Arc<Mutex<CookieJar>>);

impl Cookies {
    pub fn get(&self, name: &str) -> Option<Cookie<'static>> {
        self.jar.lock().get(name).cloned()
    }

    pub fn add(&self, cookie: impl Into<Cookie<'static>>) {
        self.jar.lock().add(with_defaults(cookie.into()));
    }

    /// 删除时的 `Path` 与 `Domain` 必须与写入时相同，浏览器才认作同一个 cookie。
    pub fn remove(&self, cookie: impl Into<Cookie<'static>>) {
        let mut cookie = cookie.into();
        if cookie.path().is_none() {
            cookie.set_path("/");
        }
        self.jar.lock().remove(cookie);
    }

    /// 值可读但改了就验不过；缺失、被篡改或 `app.key` 未配置时返回 `None`。
    pub fn get_signed(&self, name: &str) -> Option<Cookie<'static>> {
        let keys = self.keys.as_ref()?;
        let mut cookie = self.get(name)?;
        let value = verified_value(keys, name, cookie.value())?;
        cookie.set_value(value);
        Some(cookie)
    }

    pub fn add_signed(&self, cookie: impl Into<Cookie<'static>>) -> Result<(), AppErr> {
        let keys = self.keys.as_ref().ok_or_else(super::key_missing)?;
        let mut cookie = cookie.into();
        let value = signed_value(keys, cookie.name(), cookie.value());
        cookie.set_value(value);
        self.add(cookie);
        Ok(())
    }

    /// 值加密后写入，客户端看不到也改不了；密文绑定 cookie 名，挪到另一个名字下解不开。
    pub fn get_private(&self, name: &str) -> Option<Cookie<'static>> {
        let mut cookie = self.get(name)?;
        let value = opened_value(self.keys.as_ref()?, name, cookie.value())?;
        cookie.set_value(value);
        Some(cookie)
    }

    pub fn add_private(&self, cookie: impl Into<Cookie<'static>>) -> Result<(), AppErr> {
        let keys = self.keys.as_ref().ok_or_else(super::key_missing)?;
        let mut cookie = cookie.into();
        let sealed = sealed_value(keys, cookie.name(), cookie.value())?;
        cookie.set_value(sealed);
        self.add(cookie);
        Ok(())
    }
}

pub(super) fn signed_value(keys: &Keyring, name: &str, value: &str) -> String {
    let mac = cookie_mac(keys.current(), name, value);
    format!("{}.{value}", URL_SAFE_NO_PAD.encode(mac.as_bytes()))
}

/// `raw` 是客户端带回的 cookie 值；签名对不上任何一把已配置的密钥时返回 `None`。
pub(super) fn verified_value(keys: &Keyring, name: &str, raw: &str) -> Option<String> {
    let (mac, value) = raw.split_once('.')?;
    let mac = URL_SAFE_NO_PAD.decode(mac).ok()?;
    keys.all()
        .any(|key| mac_matches(&cookie_mac(key, name, value), &mac))
        .then(|| value.to_owned())
}

pub(super) fn sealed_value(keys: &Keyring, name: &str, value: &str) -> Result<String, AppErr> {
    let sealed =
        Crypto::from_keyring(keys.clone()).seal(value.as_bytes(), &private_context(name))?;
    Ok(sealed)
}

/// `raw` 是客户端带回的 cookie 值；解不开或明文不是 UTF-8 时返回 `None`。
pub(super) fn opened_value(keys: &Keyring, name: &str, raw: &str) -> Option<String> {
    let plaintext = Crypto::from_keyring(keys.clone())
        .open(raw, &private_context(name))
        .ok()?;
    String::from_utf8(plaintext).ok()
}

fn with_defaults(mut cookie: Cookie<'static>) -> Cookie<'static> {
    if cookie.path().is_none() {
        cookie.set_path("/");
    }
    if cookie.http_only().is_none() {
        cookie.set_http_only(true);
    }
    if cookie.same_site().is_none() {
        cookie.set_same_site(SameSite::Lax);
    }
    cookie
}

fn cookie_mac(key: &AppKey, name: &str, value: &str) -> blake3::Hash {
    MacInput::new(key, SIGNED_DOMAIN)
        .field(name.as_bytes())
        .field(value.as_bytes())
        .finish()
}

fn private_context(name: &str) -> Vec<u8> {
    [PRIVATE_CONTEXT, name.as_bytes()].concat()
}

/// 没装 [`CookieLayer`] 时是装配错误：500、code `cookies_unavailable`，不静默丢掉写入。
impl<S> FromRequestParts<S> for Cookies
where
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let jar = parts
            .extensions
            .get::<JarHandle>()
            .cloned()
            .ok_or_else(|| {
                AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
                    .with_code("cookies_unavailable")
            })?;
        let keys = AppCtx::from_extensions(&parts.extensions)
            .ok()
            .and_then(|ctx| super::app_config(&ctx).ok())
            .and_then(|config| config.keyring());
        Ok(Self { jar: jar.0, keys })
    }
}

/// facade 装在 HTTP pipeline 上：请求进来时解析 `Cookie` 头，响应出去时把本次写入转成 `Set-Cookie`。
#[derive(Clone, Copy, Debug, Default)]
pub struct CookieLayer;

impl<S> Layer<S> for CookieLayer {
    type Service = CookieService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        CookieService { inner }
    }
}

#[derive(Clone, Debug)]
pub struct CookieService<S> {
    inner: S,
}

impl<S, B, R> Service<Request<B>> for CookieService<S>
where
    S: Service<Request<B>, Response = Response<R>>,
{
    type Response = Response<R>;
    type Error = S::Error;
    type Future = CookieFuture<S::Future>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: Request<B>) -> Self::Future {
        let jar = Arc::new(Mutex::new(request_jar(request.headers())));
        request.extensions_mut().insert(JarHandle(jar.clone()));
        CookieFuture {
            inner: self.inner.call(request),
            jar,
        }
    }
}

pin_project_lite::pin_project! {
    pub struct CookieFuture<F> {
        #[pin]
        inner: F,
        jar: Arc<Mutex<CookieJar>>,
    }
}

impl<F, R, E> Future for CookieFuture<F>
where
    F: Future<Output = Result<Response<R>, E>>,
{
    type Output = Result<Response<R>, E>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        let mut response = ready!(this.inner.poll(cx))?;
        write_delta(&this.jar.lock(), response.headers_mut());
        Poll::Ready(Ok(response))
    }
}

/// 解析不了的片段跳过：一个坏 cookie 不应让整个请求失败。
fn request_jar(headers: &HeaderMap) -> CookieJar {
    let mut jar = CookieJar::new();
    for header in headers.get_all(COOKIE) {
        let Ok(text) = header.to_str() else { continue };
        for cookie in Cookie::split_parse_encoded(text.to_owned()).flatten() {
            jar.add_original(cookie.into_owned());
        }
    }
    jar
}

fn write_delta(jar: &CookieJar, headers: &mut HeaderMap) {
    for cookie in jar.delta() {
        if let Ok(value) = HeaderValue::try_from(cookie.encoded().to_string()) {
            headers.append(SET_COOKIE, value);
        }
    }
}
