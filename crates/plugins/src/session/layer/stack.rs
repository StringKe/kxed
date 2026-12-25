use super::failure::{FAILED, FAILED_LOADS};
use super::rotation::{CookieCodec, single_csrf_header};
use crate::session::SessionRecords;
use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::CookieKeys;
use crate::session::lock::{HeldLease, Leases};
use crate::session::{CsrfError, Session, verify_csrf};
use kxed_core::http::header::{RETRY_AFTER, SET_COOKIE};
use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{HeaderValue, Request, Response, StatusCode};
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::{AppErr, RequestContext, is_safe};
use kxed_web_site::{SiteCsrfPolicy, SitePolicy, SiteSessionCookieOverride, SiteSessionPolicy};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use tower_sessions_core::Expiry;

const MAX_OVERRIDE_CACHE_ENTRIES: usize = 64;

pub(crate) struct SessionTemplate {
    pub(crate) store: SessionRecords,
    pub(crate) expiry: Expiry,
    pub(crate) always_save: bool,
    pub(crate) base_cookie: CookieSpec,
    pub(crate) keys: Option<CookieKeys>,
    pub(crate) leases: Leases,
}

impl SessionTemplate {
    fn build_codec(&self, spec: &CookieSpec) -> Arc<CookieCodec> {
        Arc::new(CookieCodec::from_spec(
            spec,
            self.keys.clone(),
            self.always_save,
            self.expiry,
        ))
    }
}

/// 将无状态跳过、按站点 Cookie 覆写缓存、多密钥轮换重签、同步器 CSRF、后端故障收口与 CHIPS `Partitioned` 合成为单层原生中间件。
pub(crate) fn around(graphs: PublicHttpGraphs, template: SessionTemplate) -> PublicHttpGraphs {
    let graphs = crate::session::lock::reject_without_leases(graphs, &template.leases);
    let default_codec = template.build_codec(&template.base_cookie);
    graphs.layer_all(SessionStack {
        template: Arc::new(template),
        default_codec,
        overrides: Arc::new(Mutex::new(HashMap::new())),
    })
}

#[derive(Clone)]
struct SessionStack {
    template: Arc<SessionTemplate>,
    default_codec: Arc<CookieCodec>,
    overrides: Arc<Mutex<HashMap<SiteSessionCookieOverride, Arc<CookieCodec>>>>,
}

impl SessionStack {
    fn resolve_override(
        &self,
        override_cfg: &SiteSessionCookieOverride,
    ) -> Result<Arc<CookieCodec>, AppErr> {
        {
            let cache = self
                .overrides
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(cached) = cache.get(override_cfg) {
                return Ok(Arc::clone(cached));
            }
        }
        let effective = self.template.base_cookie.apply_override(override_cfg);
        effective.validate().map_err(|error| {
            AppErr::wiring(format!("invalid site session cookie override: {error}"))
        })?;
        let built = self.template.build_codec(&effective);
        let mut cache = self
            .overrides
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(cached) = cache.get(override_cfg) {
            return Ok(Arc::clone(cached));
        }
        if cache.len() < MAX_OVERRIDE_CACHE_ENTRIES {
            cache.insert(override_cfg.clone(), Arc::clone(&built));
        }
        Ok(built)
    }

    async fn handle(&self, mut request: Request, next: BoxHttpService) -> Response {
        let policy = SitePolicy::from_extensions(request.extensions()).cloned();
        let codec = match policy.as_ref().map(|p| &p.session) {
            Some(SiteSessionPolicy::Stateless) => return next.call(request).await,
            Some(SiteSessionPolicy::Override(override_cfg)) if !override_cfg.is_empty() => {
                match self.resolve_override(override_cfg) {
                    Ok(codec) => codec,
                    Err(error) => return error.into_response(),
                }
            }
            _ => Arc::clone(&self.default_codec),
        };

        let incoming = codec.read_cookie(request.headers());
        let session = tower_sessions_core::Session::new(
            incoming.session_id,
            Arc::new(self.template.store.clone()),
            Some(self.template.expiry),
        );
        let before = session.id();
        if let Some(context) = request.extensions().get::<RequestContext>() {
            let session = session.clone();
            let codec = Arc::clone(&codec);
            context.register_deadline_set_cookie(move || {
                let after = session.id().filter(|after| Some(*after) != before)?;
                codec.encode_set_cookie(after, session.expiry())
            });
        }
        request.extensions_mut().insert(session.clone());
        request
            .extensions_mut()
            .insert(self.template.leases.clone());

        let enforce_csrf = !is_safe(request.method())
            && policy
                .as_ref()
                .is_some_and(|p| p.security.csrf == SiteCsrfPolicy::SynchronizerToken);
        let submitted_csrf = if enforce_csrf {
            let Some(token) = single_csrf_header(request.headers()) else {
                return AppErr::from(CsrfError::Rejected).into_response();
            };
            Some(token)
        } else {
            None
        };

        let (mut response, failed) = FAILED_LOADS
            .scope(RefCell::new(Vec::new()), async {
                FAILED
                    .scope(Cell::new(false), async {
                        let response = crate::session::store::track_loads(async {
                            if let Some(token) = submitted_csrf {
                                let handle = Session::from(session.clone());
                                if let Err(error) = verify_csrf(&handle, &token).await {
                                    return AppErr::from(error).into_response();
                                }
                            }
                            let response = next.call(request).await;
                            let loaded = crate::session::store::loaded_session();
                            finalize(response, loaded, &session, &codec, before, incoming).await
                        })
                        .await;
                        (response, FAILED.with(Cell::get))
                    })
                    .await
            })
            .await;

        if let Some(held) = response.extensions_mut().remove::<HeldLease>() {
            held.release().await;
        }
        if failed && response.status() == StatusCode::INTERNAL_SERVER_ERROR {
            *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("1"));
        }
        response
    }
}

impl Middleware for SessionStack {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let stack = self.clone();
        BoxHttpService::from_fn(move |request| {
            let stack = stack.clone();
            let next = next.clone();
            async move { stack.handle(request, next).await }
        })
    }
}

async fn finalize(
    mut response: Response,
    loaded: crate::session::store::LoadedSession,
    session: &tower_sessions_core::Session,
    codec: &CookieCodec,
    before: Option<tower_sessions_core::session::Id>,
    incoming: super::rotation::IncomingCookie,
) -> Response {
    if loaded.loaded || session.is_modified() {
        crate::session::flash::age(session).await;
    }
    let sliding_renewed = super::class::maybe_renew_inactivity(
        session,
        loaded,
        codec.default_expiry(),
        codec.always_save(),
    )
    .await;
    super::class::restore_persistence(session, incoming.reissued || codec.always_save()).await;

    let rotated = session.id().filter(|after| Some(*after) != before);
    let modified = session.is_modified();
    let empty = session.is_empty().await;

    if incoming.had_valid_cookie && empty {
        if let Some(clear) = codec.encode_clear_cookie() {
            response.headers_mut().append(SET_COOKIE, clear);
        }
        return response;
    }

    if (modified || codec.always_save())
        && !empty
        && (!response.status().is_server_error() || rotated.is_some())
    {
        if let Err(err) = session.save().await {
            tracing::error!(error = %err, "failed to save session");
            let mut err_response = StatusCode::INTERNAL_SERVER_ERROR.into_response();
            if let Some(after) = rotated
                && let Some(header) = codec.encode_set_cookie(after, session.expiry())
            {
                err_response.headers_mut().append(SET_COOKIE, header);
            }
            return err_response;
        }
        let Some(id) = session.id() else {
            tracing::error!("missing session id");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        if let Some(header) = codec.encode_set_cookie(id, session.expiry()) {
            response.headers_mut().append(SET_COOKIE, header);
        }
        return response;
    }

    if let Some(after) = rotated {
        if let Some(header) = codec.encode_set_cookie(after, session.expiry()) {
            response.headers_mut().append(SET_COOKIE, header);
        }
        return response;
    }

    if (incoming.reissued || sliding_renewed)
        && !empty
        && let Some(id) = session.id()
    {
        let effective = session.expiry().or(Some(codec.default_expiry()));
        if let Some(header) = codec.encode_set_cookie(id, effective) {
            response.headers_mut().append(SET_COOKIE, header);
        }
    }

    response
}
