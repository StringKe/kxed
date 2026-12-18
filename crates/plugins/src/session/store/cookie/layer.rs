use super::cipher::{
    build_clear_cookie, extract_cookie_value, CookieSessionCipher, UnsealedPayload,
};
use super::{CookieSlotStore, RequestSlot};
use crate::session::config::cookie::CookieSpec;
use crate::session::layer::class::restore_persistence;
use crate::session::layer::rotation::ResponseFuture;
use crate::session::lock::Leases;
use crate::session::store::RecordLimits;
use crate::session::{verify_csrf, CsrfError, Session, SessionError, SessionMetrics, CSRF_HEADER};
use axum::extract::Request;
use axum::http::header::SET_COOKIE;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::{is_safe, AppErr};
use kxed_web_site::{SiteCsrfPolicy, SitePolicy, SiteSessionCookieOverride, SiteSessionPolicy};
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use time::OffsetDateTime;
use tower::{Layer, Service};
use tower_sessions::Expiry;

const MAX_OVERRIDE_CACHE_ENTRIES: usize = 64;

pub(crate) struct CookieTemplate {
    pub(crate) cipher: Arc<CookieSessionCipher>,
    pub(crate) limits: RecordLimits,
    pub(crate) metrics: SessionMetrics,
    pub(crate) expiry: Expiry,
    pub(crate) always_save: bool,
    pub(crate) base_cookie: CookieSpec,
    pub(crate) leases: Leases,
}

pub(crate) fn around(graphs: PublicHttpGraphs, template: CookieTemplate) -> PublicHttpGraphs {
    let graphs = crate::session::lock::reject_without_leases(graphs, &template.leases);
    graphs.layer_all(CookieStack {
        template: Arc::new(template),
    })
}

#[derive(Clone)]
struct CookieStack {
    template: Arc<CookieTemplate>,
}

impl<S: Clone> Layer<S> for CookieStack {
    type Service = CookieStackService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        CookieStackService {
            inner,
            template: Arc::clone(&self.template),
            overrides: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

struct CookieStackService<S> {
    inner: S,
    template: Arc<CookieTemplate>,
    overrides: Arc<Mutex<HashMap<SiteSessionCookieOverride, CookieSpec>>>,
}

impl<S: Clone> Clone for CookieStackService<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            template: Arc::clone(&self.template),
            overrides: Arc::clone(&self.overrides),
        }
    }
}

impl<S> CookieStackService<S> {
    fn resolve_spec(&self, override_cfg: &SiteSessionCookieOverride) -> Result<CookieSpec, AppErr> {
        {
            let cache = self
                .overrides
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(cached) = cache.get(override_cfg) {
                return Ok(cached.clone());
            }
        }
        let effective = self.template.base_cookie.apply_override(override_cfg);
        effective.validate().map_err(|error| {
            AppErr::wiring(format!("invalid site session cookie override: {error}"))
        })?;
        let mut cache = self
            .overrides
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if cache.len() < MAX_OVERRIDE_CACHE_ENTRIES {
            cache.insert(override_cfg.clone(), effective.clone());
        }
        Ok(effective)
    }
}

impl<S> Service<Request> for CookieStackService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + Sync + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = ResponseFuture;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        let policy = SitePolicy::from_extensions(request.extensions()).cloned();
        let spec = match policy.as_ref().map(|p| &p.session) {
            Some(SiteSessionPolicy::Stateless) => {
                let mut inner = self.inner.clone();
                return Box::pin(async move {
                    let Ok(()) = poll_fn(|cx| inner.poll_ready(cx)).await;
                    inner.call(request).await
                });
            }
            Some(SiteSessionPolicy::Override(override_cfg)) if !override_cfg.is_empty() => {
                match self.resolve_spec(override_cfg) {
                    Ok(spec) => spec,
                    Err(error) => return Box::pin(async move { Ok(error.into_response()) }),
                }
            }
            _ => self.template.base_cookie.clone(),
        };

        let raw_cookie = extract_cookie_value(request.headers(), &spec.name);
        let had_cookie = raw_cookie.is_some();
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let unsealed = raw_cookie
            .as_deref()
            .and_then(|token| self.template.cipher.unseal(&spec.name, token, now));
        let (initial, reissue, had_valid) = match unsealed {
            Some(UnsealedPayload { payload, reissue }) => (Some(payload), reissue, true),
            None => (None, false, false),
        };
        let initial_id = initial.as_ref().map(|payload| payload.id);
        #[cfg(feature = "auth-session")]
        if let (Some(context), Some(payload)) = (
            request.extensions().get::<kxed_core::RequestContext>(),
            initial.as_ref(),
        ) {
            context.attach(Arc::new(crate::session::VerifiedCookie {
                key: crate::session::SessionKey::of(&payload.id).to_string(),
                expires_at: payload.exp,
            }));
        }
        let slot = RequestSlot::new(
            spec.clone(),
            Arc::clone(&self.template.cipher),
            self.template.limits,
            self.template.expiry,
            self.template.metrics.clone(),
            initial,
        );
        let session = tower_sessions::Session::new(
            initial_id,
            Arc::new(CookieSlotStore(Arc::clone(&slot))),
            Some(self.template.expiry),
        );
        request.extensions_mut().insert(session.clone());
        request
            .extensions_mut()
            .insert(self.template.leases.clone());

        let enforce_csrf = !is_safe(request.method())
            && policy
                .as_ref()
                .is_some_and(|p| p.security.csrf == SiteCsrfPolicy::SynchronizerToken);
        let submitted_csrf = enforce_csrf.then(|| single_csrf_header(request.headers()));

        let clone = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, clone);
        let always_save = self.template.always_save;
        let default_expiry = self.template.expiry;

        Box::pin(async move {
            if let Some(submitted) = submitted_csrf {
                let Some(token) = submitted else {
                    return Ok(AppErr::from(CsrfError::Rejected).into_response());
                };
                let handle = Session::from(session.clone());
                if let Err(error) = verify_csrf(&handle, &token).await {
                    return Ok(AppErr::from(error).into_response());
                }
            }
            let Ok(()) = poll_fn(|cx| ready.poll_ready(cx)).await;
            let Ok(response) = ready.call(request).await;
            Ok(finalize_response(
                response,
                &session,
                &slot,
                &spec,
                default_expiry,
                always_save,
                had_cookie,
                had_valid,
                reissue,
            )
            .await)
        })
    }
}

#[expect(clippy::too_many_arguments)]
async fn finalize_response(
    mut response: Response,
    session: &tower_sessions::Session,
    slot: &RequestSlot,
    spec: &CookieSpec,
    default_expiry: Expiry,
    always_save: bool,
    had_cookie: bool,
    had_valid: bool,
    reissue: bool,
) -> Response {
    if response.status().is_server_error() {
        return response;
    }
    if slot.was_loaded() || session.is_modified() {
        crate::session::flash::age(session).await;
    }
    let force_save = reissue || (always_save && had_valid);
    restore_persistence(session, force_save).await;

    if slot.is_deleted() && session.id().is_none() && session.is_empty().await {
        if had_cookie {
            if let Some(clear) = build_clear_cookie(spec) {
                response.headers_mut().append(SET_COOKIE, clear);
            }
        }
        return response;
    }

    if session.is_modified() {
        if let Err(error) = session.save().await {
            return AppErr::from(SessionError::from(error)).into_response();
        }
    } else if force_save {
        if let Some(mut record) = slot.loaded_record() {
            record.expiry_date = match session.expiry().unwrap_or(default_expiry) {
                Expiry::OnInactivity(dur) => OffsetDateTime::now_utc().saturating_add(dur),
                Expiry::AtDateTime(at) => at,
                Expiry::OnSessionEnd => record.expiry_date,
            };
            if let Err(error) = slot.seal_record(&record, false) {
                return AppErr::from(SessionError::from(tower_sessions::session::Error::Store(
                    error,
                )))
                .into_response();
            }
        }
    }

    match slot.take_sealed_header(session.expiry()) {
        Ok(Some(header)) => {
            response.headers_mut().append(SET_COOKIE, header);
            response
        }
        Ok(None) => response,
        Err(error) => AppErr::from(SessionError::from(tower_sessions::session::Error::Store(
            error,
        )))
        .into_response(),
    }
}

fn single_csrf_header(headers: &HeaderMap) -> Option<String> {
    let mut values = headers.get_all(CSRF_HEADER).iter();
    let first = values.next()?;
    if values.next().is_some() {
        return None;
    }
    first.to_str().ok().map(str::to_owned)
}
