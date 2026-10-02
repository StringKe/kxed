use crate::config::SessionCookieConfig;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{from_fn, from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::Route;
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::DeadlineSetCookie;
use std::cell::Cell;
use std::convert::Infallible;
use std::sync::Arc;
use time::OffsetDateTime;
use tower_cookies::cookie::CookieJar;
use tower_cookies::{Cookie, Cookies, Key};
use tower_sessions::cookie::SameSite;
use tower_sessions::session::{Error, Id};
use tower_sessions::{Expiry, Session};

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
/// 依赖旧 id 的数据迁移完成后再经 `SessionStoreHandle::delete` 删除；create 失败时旧 id 与其数据保持可用。
/// 没有已存储的旧记录（无 cookie 或记录已不存在）时返回 `None`。
pub async fn cycle_id_keep_old(session: &Session) -> Result<Option<Id>, Error> {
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
}

pub(crate) enum Protection {
    Plaintext,
    Signed(Key),
    Private(Key),
}

impl RotatedCookie {
    pub(crate) fn new(config: &SessionCookieConfig, protection: Protection) -> Self {
        Self {
            name: config.name.clone(),
            path: config.path.clone(),
            domain: config.domain.clone(),
            same_site: config.same_site.into_tower(),
            secure: config.secure,
            http_only: config.http_only,
            protection,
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

pub(crate) fn around<L>(
    graphs: PublicHttpGraphs,
    session: L,
    cookie: RotatedCookie,
) -> PublicHttpGraphs
where
    L: tower::Layer<Route> + Clone + Send + Sync + 'static,
    L::Service: tower::Service<Request> + Clone + Send + Sync + 'static,
    <L::Service as tower::Service<Request>>::Response: IntoResponse + 'static,
    <L::Service as tower::Service<Request>>::Error: Into<Infallible> + 'static,
    <L::Service as tower::Service<Request>>::Future: Send + 'static,
{
    graphs
        .layer_all(from_fn_with_state(Arc::new(cookie), deliver_rotated_id))
        .layer_all(session)
        .layer_all(from_fn(restore_status))
        .layer_all(from_fn(crate::failure::unavailable_as_503))
}

/// 新 ID 在 handler 内已经 create 成功，响应阶段 tower-sessions 的再次保存仍可能失败并换成不带 cookie 的空 500。
/// 先把新 ID 写进外层 CookieManager 的 jar：它对任何响应都写出 jar，浏览器因此总能拿到新 ID。
async fn deliver_rotated_id(
    State(cookie): State<Arc<RotatedCookie>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(session) = request.extensions().get::<Session>().cloned() else {
        return next.run(request).await;
    };
    let cookies = request.extensions().get::<Cookies>().cloned();
    let before = session.id();
    if let Some(slot) = request.extensions().get::<DeadlineSetCookie>() {
        let session = session.clone();
        let cookie = Arc::clone(&cookie);
        // tower-sessions 只在新 id 的 create 成功后才写入 id，id 变了就说明新 id 已落盘。
        slot.register(move || {
            let after = session.id().filter(|after| Some(*after) != before)?;
            cookie.header_value(after, session.expiry())
        });
    }
    let mut response = next.run(request).await;
    let Some(after) = session.id().filter(|after| Some(*after) != before) else {
        return response;
    };
    if let Some(cookies) = &cookies {
        cookie.add(cookies, after, session.expiry());
    }
    let status = response.status();
    if status.is_server_error() {
        response.extensions_mut().insert(DeferredStatus(status));
        *response.status_mut() = StatusCode::OK;
    }
    response
}

async fn restore_status(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    if let Some(DeferredStatus(status)) = response.extensions_mut().remove::<DeferredStatus>() {
        *response.status_mut() = status;
    }
    response
}
