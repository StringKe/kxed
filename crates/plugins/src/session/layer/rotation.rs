use super::failure::BackendGuard;
use crate::session::cookie_keys::{Reissue, Reissued, Reissuer};
use crate::session::lock::Leases;
use crate::session::{Session, SessionConfig, SessionError};
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::Route;
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::RequestContext;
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

tokio::task_local! {
    /// [`cycle_id_keep_old`] 作用域内暂缓删除的轮换前会话 ID。
    static DEFERRED_DELETE: Cell<Option<Id>>;
}

pub(crate) fn defer_delete(id: &Id) -> bool {
    DEFERRED_DELETE
        .try_with(|deferred| deferred.set(Some(*id)))
        .is_ok()
}

/// 轮换生成新会话 ID 但保留存储中的轮换前记录，并返回轮换前 ID 供调用方在新记录落库及关联状态迁移完成后通过 [`crate::session::SessionReader::delete`] 清理。
/// 请求尚未建立已持久化记录时返回 `Ok(None)`。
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

/// 会话 ID 已轮换落库后若下游返回 5xx，先暂存原始状态码使会话层照常下发新 Cookie，再由外层恢复。
#[derive(Clone, Copy)]
struct DeferredStatus(StatusCode);

pub(crate) struct RotatedCookie {
    name: String,
    path: String,
    domain: Option<String>,
    same_site: SameSite,
    secure: bool,
    http_only: bool,
    protection: Protection,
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

/// 将密钥轮换重签、后端故障收口、会话管理与新 ID 下发合成为单层 `Layer`，避免多层动态路由装箱。
pub(crate) fn around<L>(
    graphs: PublicHttpGraphs,
    session: L,
    cookie: RotatedCookie,
    reissuer: Option<Arc<Reissuer>>,
    leases: Leases,
) -> PublicHttpGraphs
where
    L: Layer<Delivery<Route>> + Clone + Send + Sync + 'static,
    L::Service:
        Service<Request, Response = Response, Error = Infallible> + Clone + Send + Sync + 'static,
    <L::Service as Service<Request>>::Future: Send + 'static,
{
    let graphs = crate::session::lock::reject_without_leases(graphs, &leases);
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
    leases: Leases,
}

impl<L, S> Layer<S> for SessionStack<L>
where
    L: Layer<Delivery<S>>,
{
    type Service = Reissue<BackendGuard<L::Service>>;

    fn layer(&self, inner: S) -> Self::Service {
        let guarded = BackendGuard::new(self.session.layer(Delivery {
            inner,
            cookie: Arc::clone(&self.cookie),
            leases: self.leases.clone(),
        }));
        Reissue::new(guarded, self.reissuer.clone())
    }
}

/// 在响应写回前推进闪存生命周期、恢复持久期限，并将已轮换的新会话 ID 或重签后的 Cookie 写入外层 `Cookies`。
#[derive(Clone)]
pub(crate) struct Delivery<S> {
    inner: S,
    cookie: Arc<RotatedCookie>,
    leases: Leases,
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
        request.extensions_mut().insert(self.leases.clone());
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
        if let Some(context) = request.extensions().get::<RequestContext>() {
            let session = session.clone();
            let cookie = Arc::clone(&self.cookie);
            context.register_deadline_set_cookie(move || {
                let after = session.id().filter(|after| Some(*after) != before)?;
                cookie.header_value(after, session.expiry())
            });
        }
        let cookie = Arc::clone(&self.cookie);
        let response = self.inner.call(request);
        let response = crate::session::store::track_loads(async move {
            let response = response.await;
            (response, crate::session::store::loaded())
        });
        Box::pin(async move {
            let (Ok(mut response), loaded) = response.await;
            if loaded || session.is_modified() {
                crate::session::flash::age(&session).await;
            }
            super::class::restore_persistence(&session, reissued || cookie.always_save).await;
            let Some(after) = session.id().filter(|after| Some(*after) != before) else {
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
