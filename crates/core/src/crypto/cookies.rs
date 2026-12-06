use super::cipher::Crypto;
use super::key::{mac_matches, AppKey, AppKeyRing, MacInput};
use super::scoped_cookies::ScopedCookies;
use super::signer::unix_now;
use super::slug::format_cookie_name;
use crate::{AppCtx, AppErr};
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
use std::sync::{Arc, OnceLock};
use std::task::{ready, Context, Poll};
use tower::{Layer, Service};

const SIGNED_DOMAIN: &str = "kxed signed cookie v2";
const PRIVATE_CONTEXT: &[u8] = b"kxed private cookie v2:";
const EXPIRY_BYTES: usize = 8;

/// 本次请求的 cookie：读请求带来的，写入的在响应时变成 `Set-Cookie`。handler 里改了就生效，不必放进返回值。
/// `add` 系列未写的属性取缺省 `Path=/`、`HttpOnly`、`SameSite=Lax` 与 `Secure`（`app.url` 写明 `http://` 时不带）；
/// signed 与 private 用 `app.key`，值里带 `Max-Age` 或 `Expires` 算出的到期时刻，过期的值读不出来。
#[derive(Clone)]
pub struct Cookies {
    jar: Arc<RequestJar>,
    keys: Option<AppKeyRing>,
    secure: bool,
    prefix: Option<Arc<str>>,
}

/// `Cookie` 头到 handler 第一次取 `Cookies` 才解析：多数请求不碰 cookie，响应侧见到没建的 jar 就不加锁。
#[derive(Default)]
struct RequestJar(OnceLock<Mutex<CookieJar>>);

impl RequestJar {
    fn open(&self, headers: &HeaderMap) {
        self.0.get_or_init(|| Mutex::new(request_jar(headers)));
    }

    fn lock(&self) -> parking_lot::MutexGuard<'_, CookieJar> {
        self.0.get_or_init(Mutex::default).lock()
    }
}

#[derive(Clone)]
struct JarHandle(Arc<RequestJar>);

impl Cookies {
    /// 当前应用的 Cookie 前缀（来自 `app.slug` 或 `app.name` 派生），未配置时为 `None`。
    pub fn prefix(&self) -> Option<&str> {
        self.prefix.as_deref()
    }

    /// 按当前应用前缀拼接 Cookie 名称，保持 `__Host-` / `__Secure-` 在最前。
    pub fn prefixed_name(&self, name: &str) -> String {
        format_cookie_name(self.prefix(), name)
    }

    /// 返回自动应用前缀的 [`ScopedCookies`] 视图，业务自定 Cookie 推荐使用它避免同域碰撞。
    pub fn scoped(&self) -> ScopedCookies {
        ScopedCookies::new(self.clone())
    }

    pub fn get(&self, name: &str) -> Option<Cookie<'static>> {
        self.jar.lock().get(name).cloned()
    }

    pub fn add(&self, cookie: impl Into<Cookie<'static>>) {
        self.jar
            .lock()
            .add(with_defaults(cookie.into(), self.secure));
    }

    /// 删除时的 `Path` 与 `Domain` 必须与写入时相同，浏览器才认作同一个 cookie。
    pub fn remove(&self, cookie: impl Into<Cookie<'static>>) {
        let mut cookie = cookie.into();
        if cookie.path().is_none() {
            cookie.set_path("/");
        }
        self.jar.lock().remove(cookie);
    }

    /// 值可读但改了就验不过；缺失、被篡改、已过期或 `app.key` 未配置时返回 `None`。
    pub fn get_signed(&self, name: &str) -> Option<Cookie<'static>> {
        let keys = self.keys.as_ref()?;
        let mut cookie = self.get(name)?;
        let value = verified_value(keys, name, cookie.value(), unix_now())?;
        cookie.set_value(value);
        Some(cookie)
    }

    pub fn add_signed(&self, cookie: impl Into<Cookie<'static>>) -> Result<(), AppErr> {
        let keys = self.keys.as_ref().ok_or_else(super::key_missing)?;
        let mut cookie = cookie.into();
        let value = signed_value(keys, cookie.name(), cookie.value(), expiry_of(&cookie));
        cookie.set_value(value);
        self.add(cookie);
        Ok(())
    }

    /// 值经认证加密写入，客户端不可读且不可篡改；密文绑定 cookie 名，换用其他名字无法解开。
    pub fn get_private(&self, name: &str) -> Option<Cookie<'static>> {
        let mut cookie = self.get(name)?;
        let value = opened_value(self.keys.as_ref()?, name, cookie.value(), unix_now())?;
        cookie.set_value(value);
        Some(cookie)
    }

    pub fn add_private(&self, cookie: impl Into<Cookie<'static>>) -> Result<(), AppErr> {
        let keys = self.keys.as_ref().ok_or_else(super::key_missing)?;
        let mut cookie = cookie.into();
        let sealed = sealed_value(keys, cookie.name(), cookie.value(), expiry_of(&cookie))?;
        cookie.set_value(sealed);
        self.add(cookie);
        Ok(())
    }
}

/// 到期的 unix 秒，`0` 表示会话 cookie 不带到期；`Max-Age` 优先于 `Expires`，与浏览器一致。
fn expiry_of(cookie: &Cookie<'_>) -> u64 {
    if let Some(max_age) = cookie.max_age() {
        let seconds = u64::try_from(max_age.whole_seconds()).unwrap_or(0);
        return unix_now().saturating_add(seconds).max(1);
    }
    cookie.expires_datetime().map_or(0, |at| {
        u64::try_from(at.unix_timestamp()).unwrap_or(0).max(1)
    })
}

/// 与 `Signer` 同一判定：到期时刻已到即失效。
fn live(expires: u64, now: u64) -> bool {
    expires == 0 || now < expires
}

/// `base64url(MAC).到期 unix 秒.原值`，MAC 覆盖名字、到期时刻与原值。
pub(super) fn signed_value(keys: &AppKeyRing, name: &str, value: &str, expires: u64) -> String {
    let mac = cookie_mac(keys.current(), name, expires, value);
    format!(
        "{}.{expires}.{value}",
        URL_SAFE_NO_PAD.encode(mac.as_bytes())
    )
}

/// `raw` 是客户端带回的 cookie 值；签名对不上任何一把已配置的密钥或已过期时返回 `None`。
pub(super) fn verified_value(keys: &AppKeyRing, name: &str, raw: &str, now: u64) -> Option<String> {
    let (mac, rest) = raw.split_once('.')?;
    let (expires, value) = rest.split_once('.')?;
    if expires.is_empty() || !expires.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let expires: u64 = expires.parse().ok()?;
    let mac = URL_SAFE_NO_PAD.decode(mac).ok()?;
    let signed = keys
        .all()
        .iter()
        .any(|key| mac_matches(&cookie_mac(key, name, expires, value), &mac));
    (signed && live(expires, now)).then(|| value.to_owned())
}

/// 明文是 8 字节大端到期时刻加原值，到期时刻随原值一起受认证加密保护。
pub(super) fn sealed_value(
    keys: &AppKeyRing,
    name: &str,
    value: &str,
    expires: u64,
) -> Result<String, AppErr> {
    let plaintext = [&expires.to_be_bytes()[..], value.as_bytes()].concat();
    let sealed = Crypto::from_keyring(keys.clone()).seal(&plaintext, &private_context(name))?;
    Ok(sealed)
}

/// `raw` 是客户端带回的 cookie 值；解不开、已过期或明文不是 UTF-8 时返回 `None`。
pub(super) fn opened_value(keys: &AppKeyRing, name: &str, raw: &str, now: u64) -> Option<String> {
    let plaintext = Crypto::from_keyring(keys.clone())
        .open(raw, &private_context(name))
        .ok()?;
    let (expires, value) = plaintext.split_first_chunk::<EXPIRY_BYTES>()?;
    if !live(u64::from_be_bytes(*expires), now) {
        return None;
    }
    String::from_utf8(value.to_vec()).ok()
}

fn with_defaults(mut cookie: Cookie<'static>, secure: bool) -> Cookie<'static> {
    if cookie.path().is_none() {
        cookie.set_path("/");
    }
    if cookie.http_only().is_none() {
        cookie.set_http_only(true);
    }
    if cookie.same_site().is_none() {
        cookie.set_same_site(SameSite::Lax);
    }
    if cookie.secure().is_none() && secure {
        cookie.set_secure(true);
    }
    cookie
}

fn cookie_mac(key: &AppKey, name: &str, expires: u64, value: &str) -> blake3::Hash {
    MacInput::new(key, SIGNED_DOMAIN)
        .field(name.as_bytes())
        .field(&expires.to_be_bytes())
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
                AppErr::wiring("Cookies needs CookieLayer on its Router")
                    .with_code("cookies_unavailable")
            })?;
        jar.0.open(&parts.headers);
        let config = AppCtx::from_extensions(&parts.extensions)
            .ok()
            .and_then(|ctx| super::app_config(&ctx).ok());
        let keys = config.as_ref().and_then(|config| config.keyring());
        let secure = config.as_ref().is_none_or(|config| config.serves_https());
        let prefix = config
            .as_ref()
            .and_then(|config| config.cookie_prefix())
            .map(Arc::<str>::from);
        Ok(Self {
            jar: jar.0,
            keys,
            secure,
            prefix,
        })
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
        let jar = Arc::new(RequestJar::default());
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
        jar: Arc<RequestJar>,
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
        if let Some(jar) = this.jar.0.get() {
            write_delta(&jar.lock(), response.headers_mut());
        }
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
