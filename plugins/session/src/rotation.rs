use crate::SessionConfig;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::Route;
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::DeadlineSetCookie;
use std::cell::Cell;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use time::OffsetDateTime;
use tower::{Layer, Service};
use tower_cookies::cookie::CookieJar;
use tower_cookies::{Cookie, Cookies, Key};
use tower_sessions::cookie::SameSite;
use tower_sessions::session::Id;
use tower_sessions::Expiry;

use crate::cookie_keys::{Reissue, Reissued, Reissuer};
use crate::lock::Leases;
use crate::{Session, SessionError};

tokio::task_local! {
    /// `cycle_id` 本应删除的旧 id；作用域内 `SessionRecords::delete` 只记下它。
    static DEFERRED_DELETE: Cell<Option<Id>>;
}

pub(crate) fn defer_delete(id: &Id) -> bool {
    DEFERRED_DELETE
        .try_with(|deferred| deferred.set(Some(*id)))
        .is_ok()
}

/// 与 `Session::cycle_id` 相同地换新 id，但不删除旧 id，返回它交给调用方在新 id create 成功、
/// 依赖旧 id 的数据迁移完成后再经 `SessionReader::delete` 删除；create 失败时旧 id 与其数据保持可用。
/// 没有已存储的旧记录（无 cookie 或记录已不存在）时返回 `None`。
pub async fn cycle_id_keep_old(session: &Session) -> Result<Option<Id>, SessionError> {
    let previous = session.id();
    let (cycled, deferred) = DEFERRED_DELETE
        .scope(Cell::new(None), async {
            let cycled = session.cycle_id().await;
            (cycled, DEFERRED_DELETE.with(Cell::get))
        })
        .await;
    cycled?;
    Ok(deferred.filter(|old| Some(*old) == previous))
}

/// tower-sessions 对 5xx 响应不保存也不下发 cookie。handler 已经轮换并保存了新 ID 时，
/// 旧 ID 在存储里已被删除，不下发新 ID 会让浏览器留在失效的旧 cookie 上，同 cookie 的其他登录随之失效。
/// 所以内层把这类 5xx 暂时报成 200 让 session 层照常下发，外层再还原真实状态码。
#[derive(Clone, Copy)]
struct DeferredStatus(StatusCode);

/// 新 ID 的 cookie，属性与 tower-sessions 自己下发的一致。
pub(crate) struct RotatedCookie {
    name: String,
    path: String,
    domain: Option<String>,
    same_site: SameSite,
    secure: bool,
    http_only: bool,
    protection: Protection,
    /// `session.always_save` 时每个请求都会保存，持久期限要在每个请求上恢复。
    always_save: bool,
}

pub(crate) enum Protection {
    Plaintext,
    Signed(Key),
    Private(Key),
}

impl RotatedCookie {
    pub(crate) fn new(config: &SessionConfig, protection: Protection) -> Self {
        let cookie = &config.cookie;
        Self {
            name: cookie.name.clone(),
            path: cookie.path.clone(),
            domain: cookie.domain.clone(),
            same_site: cookie.same_site.into_tower(),
            secure: cookie.secure,
            http_only: cookie.http_only,
            protection,
            always_save: config.always_save,
        }
    }

    fn build(&self, id: Id, expiry: Option<Expiry>) -> Cookie<'static> {
        let mut builder = Cookie::build((self.name.clone(), id.to_string()))
            .http_only(self.http_only)
            .same_site(self.same_site)
            .secure(self.secure)
            .path(self.path.clone());
        builder = match expiry {
            Some(Expiry::OnInactivity(duration)) => builder.max_age(duration),
            Some(Expiry::AtDateTime(at)) => builder.max_age(at - OffsetDateTime::now_utc()),
            Some(Expiry::OnSessionEnd) | None => builder,
        };
        if let Some(domain) = &self.domain {
            builder = builder.domain(domain.clone());
        }
        builder.build()
    }

    fn add(&self, cookies: &Cookies, id: Id, expiry: Option<Expiry>) {
        let cookie = self.build(id, expiry);
        match &self.protection {
            Protection::Plaintext => cookies.add(cookie),
            Protection::Signed(key) => cookies.signed(key).add(cookie),
            Protection::Private(key) => cookies.private(key).add(cookie),
        }
    }

    fn header_value(&self, id: Id, expiry: Option<Expiry>) -> Option<HeaderValue> {
        let cookie = self.build(id, expiry);
        let mut jar = CookieJar::new();
        match &self.protection {
            Protection::Plaintext => jar.add(cookie),
            Protection::Signed(key) => jar.signed_mut(key).add(cookie),
            Protection::Private(key) => jar.private_mut(key).add(cookie),
        }
        let encoded = jar.delta().next()?.to_string();
        HeaderValue::from_str(&encoded).ok()
    }
}

/// session 层连同外侧的状态收口与内侧的新 ID 下发合成一个 layer：路由上只多一层装箱的 Route，
/// 每个请求只克隆一次下游、装箱一次 `Next`，避免三个独立 `from_fn` 各做一遍。
pub(crate) fn around<L>(
    graphs: PublicHttpGraphs,
    session: L,
    cookie: RotatedCookie,
    reissuer: Option<Arc<Reissuer>>,
    leases: Option<Leases>,
) -> PublicHttpGraphs
where
    L: Layer<Delivery<Route>> + Clone + Send + Sync + 'static,
    L::Service:
        Service<Request, Response = Response, Error = Infallible> + Clone + Send + Sync + 'static,
    <L::Service as Service<Request>>::Future: Send + 'static,
{
    graphs.layer_all(SessionStack {
        session,
        cookie: Arc::new(cookie),
        reissuer,
        leases,
    })
}

pub(crate) type ResponseFuture = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

#[derive(Clone)]
struct SessionStack<L> {
    session: L,
    cookie: Arc<RotatedCookie>,
    reissuer: Option<Arc<Reissuer>>,
    leases: Option<Leases>,
}

impl<L, S> Layer<S> for SessionStack<L>
where
    L: Layer<Delivery<S>>,
{
    type Service = Reissue<crate::failure::BackendGuard<L::Service>>;

    fn layer(&self, inner: S) -> Self::Service {
        let guarded = crate::failure::BackendGuard::new(self.session.layer(Delivery {
            inner,
            cookie: Arc::clone(&self.cookie),
            leases: self.leases.clone(),
        }));
        Reissue::new(guarded, self.reissuer.clone())
    }
}

/// 新 ID 在 handler 内已经 create 成功，响应阶段 tower-sessions 的再次保存仍可能失败并换成不带 cookie 的空 500。
/// 先把新 ID 写进外层 CookieManager 的 jar：它对任何响应都写出 jar，浏览器因此总能拿到新 ID。
#[derive(Clone)]
pub(crate) struct Delivery<S> {
    inner: S,
    cookie: Arc<RotatedCookie>,
    leases: Option<Leases>,
}

impl<S> Service<Request> for Delivery<S>
where
    S: Service<Request, Response = Response, Error = Infallible>,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = ResponseFuture;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        if let Some(leases) = &self.leases {
            request.extensions_mut().insert(leases.clone());
        }
        let Some(session) = request
            .extensions()
            .get::<tower_sessions::Session>()
            .cloned()
        else {
            return Box::pin(self.inner.call(request));
        };
        let cookies = request.extensions().get::<Cookies>().cloned();
        let reissued = request.extensions().get::<Reissued>().is_some();
        let before = session.id();
        if let Some(slot) = request.extensions().get::<DeadlineSetCookie>() {
            let session = session.clone();
            let cookie = Arc::clone(&self.cookie);
            // tower-sessions 只在新 id 的 create 成功后才写入 id，id 变了就说明新 id 已落盘。
            slot.register(move || {
                let after = session.id().filter(|after| Some(*after) != before)?;
                cookie.header_value(after, session.expiry())
            });
        }
        let cookie = Arc::clone(&self.cookie);
        let response = self.inner.call(request);
        let response = crate::store::track_loads(async move {
            let response = response.await;
            (response, crate::store::loaded())
        });
        Box::pin(async move {
            let (Ok(mut response), loaded) = response.await;
            if loaded || session.is_modified() {
                crate::flash::age(&session).await;
            }
            crate::class::restore_persistence(&session, reissued || cookie.always_save).await;
            let Some(after) = session.id().filter(|after| Some(*after) != before) else {
                // 旧 key 签的 cookie 已在请求里换成新 key 的值，浏览器手里的那份要在本次响应里换掉。
                if let (true, Some(id), Some(cookies)) = (reissued, session.id(), &cookies) {
                    cookie.add(cookies, id, session.expiry());
                }
                return Ok(response);
            };
            if let Some(cookies) = &cookies {
                cookie.add(cookies, after, session.expiry());
            }
            let status = response.status();
            if status.is_server_error() {
                response.extensions_mut().insert(DeferredStatus(status));
                *response.status_mut() = StatusCode::OK;
            }
            Ok(response)
        })
    }
}

pub(crate) fn restore_status(response: &mut Response) {
    if let Some(DeferredStatus(status)) = response.extensions_mut().remove::<DeferredStatus>() {
        *response.status_mut() = status;
    }
}
