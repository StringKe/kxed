use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::Reissued;
use crate::session::lock::Leases;
use crate::session::{CSRF_HEADER, CsrfError, Session, SessionError, verify_csrf};
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::{AppErr, RequestContext, is_safe};
use kxed_web_site::{SiteCsrfPolicy, SitePolicy};
use std::cell::Cell;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use time::OffsetDateTime;
use tower::Service;
use tower_cookies::cookie::CookieJar;
use tower_cookies::{Cookie, Cookies, Key};
use tower_sessions::Expiry;
use tower_sessions::cookie::SameSite;
use tower_sessions::session::Id;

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
    partitioned: bool,
    protection: Protection,
    always_save: bool,
    default_expiry: Expiry,
}

pub(crate) enum Protection {
    Plaintext,
    Signed(Key),
    Private(Key),
}

impl RotatedCookie {
    pub(crate) fn from_spec(
        spec: &CookieSpec,
        protection: Protection,
        always_save: bool,
        default_expiry: Expiry,
    ) -> Self {
        Self {
            name: spec.name.clone(),
            path: spec.path.clone(),
            domain: spec.domain.clone(),
            same_site: spec.same_site.into_tower(),
            secure: spec.secure,
            http_only: spec.http_only,
            partitioned: spec.partitioned,
            protection,
            always_save,
            default_expiry,
        }
    }

    fn build(&self, id: Id, expiry: Option<Expiry>) -> Cookie<'static> {
        let mut builder = Cookie::build((self.name.clone(), id.to_string()))
            .http_only(self.http_only)
            .same_site(self.same_site)
            .secure(self.secure)
            .path(self.path.clone());
        if self.partitioned {
            builder = builder.partitioned(true);
        }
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

pub(crate) type ResponseFuture = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

/// 在响应写回前推进闪存生命周期、恢复持久期限，并将已轮换的新会话 ID 或重签后的 Cookie 写入外层 `Cookies`。
/// 若站点策略声明 `SiteCsrfPolicy::SynchronizerToken`，同步对非安全方法强校验 `X-CSRF-Token`。
#[derive(Clone)]
pub(crate) struct Delivery<S> {
    inner: S,
    cookie: Arc<RotatedCookie>,
    leases: Leases,
}

impl<S> Delivery<S> {
    pub(crate) fn new(inner: S, cookie: Arc<RotatedCookie>, leases: Leases) -> Self {
        Self {
            inner,
            cookie,
            leases,
        }
    }
}

impl<S> Service<Request> for Delivery<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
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
        let enforce_csrf = !is_safe(request.method())
            && SitePolicy::from_extensions(request.extensions())
                .is_some_and(|policy| policy.security.csrf == SiteCsrfPolicy::SynchronizerToken);
        if enforce_csrf {
            let Some(submitted) = single_csrf_header(request.headers()) else {
                return Box::pin(async { Ok(AppErr::from(CsrfError::Rejected).into_response()) });
            };
            return self.call_with_csrf(request, session, submitted);
        }
        self.call_inner(request, session)
    }
}

impl<S> Delivery<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    fn call_inner(&mut self, request: Request, session: tower_sessions::Session) -> ResponseFuture {
        let context = prepare_delivery(&request, session, &self.cookie);
        let response = self.inner.call(request);
        let response = crate::session::store::track_loads(async move {
            let response = response.await;
            (response, crate::session::store::loaded_session())
        });
        Box::pin(async move {
            let (Ok(response), loaded) = response.await;
            finalize_delivery(response, loaded, context).await
        })
    }

    fn call_with_csrf(
        &mut self,
        request: Request,
        session: tower_sessions::Session,
        submitted: String,
    ) -> ResponseFuture {
        let context = prepare_delivery(&request, session, &self.cookie);
        let clone = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, clone);
        Box::pin(crate::session::store::track_loads(async move {
            let handle = Session::from(context.session.clone());
            if let Err(error) = verify_csrf(&handle, &submitted).await {
                return Ok(AppErr::from(error).into_response());
            }
            let Ok(response) = ready.call(request).await;
            let loaded = crate::session::store::loaded_session();
            finalize_delivery(response, loaded, context).await
        }))
    }
}

struct DeliveryContext {
    session: tower_sessions::Session,
    cookies: Option<Cookies>,
    reissued: bool,
    before: Option<Id>,
    cookie: Arc<RotatedCookie>,
}

fn prepare_delivery(
    request: &Request,
    session: tower_sessions::Session,
    cookie: &Arc<RotatedCookie>,
) -> DeliveryContext {
    let cookies = request.extensions().get::<Cookies>().cloned();
    let reissued = request.extensions().get::<Reissued>().is_some();
    let before = session.id();
    if let Some(context) = request.extensions().get::<RequestContext>() {
        let session = session.clone();
        let cookie = Arc::clone(cookie);
        context.register_deadline_set_cookie(move || {
            let after = session.id().filter(|after| Some(*after) != before)?;
            cookie.header_value(after, session.expiry())
        });
    }
    DeliveryContext {
        session,
        cookies,
        reissued,
        before,
        cookie: Arc::clone(cookie),
    }
}

async fn finalize_delivery(
    mut response: Response,
    loaded: crate::session::store::LoadedSession,
    context: DeliveryContext,
) -> Result<Response, Infallible> {
    if loaded.loaded || context.session.is_modified() {
        crate::session::flash::age(&context.session).await;
    }
    let sliding_renewed = super::class::maybe_renew_inactivity(
        &context.session,
        loaded,
        context.cookie.default_expiry,
        context.cookie.always_save,
    )
    .await;
    super::class::restore_persistence(
        &context.session,
        context.reissued || context.cookie.always_save,
    )
    .await;
    let Some(after) = context
        .session
        .id()
        .filter(|after| Some(*after) != context.before)
    else {
        if let (true, Some(id), Some(cookies)) = (
            context.reissued || sliding_renewed,
            context.session.id(),
            &context.cookies,
        ) {
            let effective = context
                .session
                .expiry()
                .or(Some(context.cookie.default_expiry));
            context.cookie.add(cookies, id, effective);
        }
        return Ok(response);
    };
    if let Some(cookies) = &context.cookies {
        context.cookie.add(cookies, after, context.session.expiry());
    }
    let status = response.status();
    if status.is_server_error() {
        response.extensions_mut().insert(DeferredStatus(status));
        *response.status_mut() = StatusCode::OK;
    }
    Ok(response)
}

pub(crate) fn single_csrf_header(headers: &HeaderMap) -> Option<String> {
    let mut values = headers.get_all(CSRF_HEADER).iter();
    let first = values.next()?;
    if values.next().is_some() {
        return None;
    }
    first.to_str().ok().map(str::to_owned)
}

pub(crate) fn restore_status(response: &mut Response) {
    if let Some(DeferredStatus(status)) = response.extensions_mut().remove::<DeferredStatus>() {
        *response.status_mut() = status;
    }
}
