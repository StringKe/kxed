use super::failure::BackendGuard;
use super::partitioned::ensure_partitioned;
use super::rotation::{Delivery, Protection, ResponseFuture, RotatedCookie};
use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::{CookieKeys, Reissue, Reissuer};
use crate::session::lock::Leases;
use crate::session::SessionRecords;
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use kxed_core::plugin::PublicHttpGraphs;
use kxed_core::AppErr;
use kxed_web_site::{SitePolicy, SiteSessionCookieOverride, SiteSessionPolicy};
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use tower::{Layer, Service};
use tower_cookies::{CookieManager, Key};
use tower_sessions::service::{
    CookieController, PlaintextCookie, PrivateCookie, SessionManager, SignedCookie,
};
use tower_sessions::{Expiry, SessionManagerLayer};

const MAX_OVERRIDE_CACHE_ENTRIES: usize = 64;

pub(crate) trait CookieMode: Clone + Send + Sync + 'static {
    type Controller: CookieController + Sync;

    fn apply(
        &self,
        layer: SessionManagerLayer<SessionRecords>,
    ) -> SessionManagerLayer<SessionRecords, Self::Controller>;

    fn protection(&self) -> Protection;
}

#[derive(Clone, Copy)]
pub(crate) struct PlaintextMode;

impl CookieMode for PlaintextMode {
    type Controller = PlaintextCookie;

    fn apply(
        &self,
        layer: SessionManagerLayer<SessionRecords>,
    ) -> SessionManagerLayer<SessionRecords, Self::Controller> {
        layer
    }

    fn protection(&self) -> Protection {
        Protection::Plaintext
    }
}

#[derive(Clone)]
pub(crate) struct SignedMode(pub(crate) Key);

impl CookieMode for SignedMode {
    type Controller = SignedCookie;

    fn apply(
        &self,
        layer: SessionManagerLayer<SessionRecords>,
    ) -> SessionManagerLayer<SessionRecords, Self::Controller> {
        layer.with_signed(self.0.clone())
    }

    fn protection(&self) -> Protection {
        Protection::Signed(self.0.clone())
    }
}

#[derive(Clone)]
pub(crate) struct PrivateMode(pub(crate) Key);

impl CookieMode for PrivateMode {
    type Controller = PrivateCookie;

    fn apply(
        &self,
        layer: SessionManagerLayer<SessionRecords>,
    ) -> SessionManagerLayer<SessionRecords, Self::Controller> {
        layer.with_private(self.0.clone())
    }

    fn protection(&self) -> Protection {
        Protection::Private(self.0.clone())
    }
}

type SessionService<S, M> =
    CookieManager<SessionManager<Delivery<S>, SessionRecords, <M as CookieMode>::Controller>>;
type PipelineService<S, M> = Reissue<BackendGuard<SessionService<S, M>>>;

pub(crate) struct SessionTemplate<M: CookieMode> {
    pub(crate) store: SessionRecords,
    pub(crate) expiry: Expiry,
    pub(crate) always_save: bool,
    pub(crate) base_cookie: CookieSpec,
    pub(crate) mode: M,
    pub(crate) keys: Option<CookieKeys>,
    pub(crate) leases: Leases,
}

impl<M: CookieMode> SessionTemplate<M> {
    fn build_pipeline<S>(&self, inner: S, spec: &CookieSpec) -> CachedPipeline<S, M> {
        let mut layer = SessionManagerLayer::new(self.store.clone())
            .with_name(spec.name.clone())
            .with_path(spec.path.clone())
            .with_same_site(spec.same_site.into_tower())
            .with_secure(spec.secure)
            .with_http_only(spec.http_only)
            .with_expiry(self.expiry)
            .with_always_save(self.always_save);
        if let Some(domain) = &spec.domain {
            layer = layer.with_domain(domain.clone());
        }
        let layer = self.mode.apply(layer);
        let cookie = Arc::new(RotatedCookie::from_spec(
            spec,
            self.mode.protection(),
            self.always_save,
            self.expiry,
        ));
        let reissuer = self
            .keys
            .as_ref()
            .and_then(|keys| Reissuer::new(&spec.name, keys.clone()));
        let delivery = Delivery::new(inner, cookie, self.leases.clone());
        let service = Reissue::new(BackendGuard::new(layer.layer(delivery)), reissuer);
        CachedPipeline {
            service,
            cookie_name: Arc::from(spec.name.as_str()),
            partitioned: spec.partitioned,
        }
    }
}

struct CachedPipeline<S, M: CookieMode> {
    service: PipelineService<S, M>,
    cookie_name: Arc<str>,
    partitioned: bool,
}

impl<S: Clone, M: CookieMode> Clone for CachedPipeline<S, M> {
    fn clone(&self) -> Self {
        Self {
            service: self.service.clone(),
            cookie_name: Arc::clone(&self.cookie_name),
            partitioned: self.partitioned,
        }
    }
}

/// 将无状态跳过、按站点 Cookie 覆写缓存、密钥轮换重签、后端故障收口与 CHIPS `Partitioned` 补齐合成为单层 `Layer`。
pub(crate) fn around<M: CookieMode>(
    graphs: PublicHttpGraphs,
    template: SessionTemplate<M>,
) -> PublicHttpGraphs {
    let graphs = crate::session::lock::reject_without_leases(graphs, &template.leases);
    graphs.layer_all(SessionStack {
        template: Arc::new(template),
    })
}

struct SessionStack<M: CookieMode> {
    template: Arc<SessionTemplate<M>>,
}

impl<M: CookieMode> Clone for SessionStack<M> {
    fn clone(&self) -> Self {
        Self {
            template: Arc::clone(&self.template),
        }
    }
}

impl<S: Clone, M: CookieMode> Layer<S> for SessionStack<M> {
    type Service = SessionStackService<S, M>;

    fn layer(&self, inner: S) -> Self::Service {
        let default = self
            .template
            .build_pipeline(inner.clone(), &self.template.base_cookie);
        SessionStackService {
            inner,
            default,
            template: Arc::clone(&self.template),
            overrides: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

struct SessionStackService<S, M: CookieMode> {
    inner: S,
    default: CachedPipeline<S, M>,
    template: Arc<SessionTemplate<M>>,
    overrides: Arc<Mutex<HashMap<SiteSessionCookieOverride, CachedPipeline<S, M>>>>,
}

impl<S: Clone, M: CookieMode> Clone for SessionStackService<S, M> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            default: self.default.clone(),
            template: Arc::clone(&self.template),
            overrides: Arc::clone(&self.overrides),
        }
    }
}

enum Dispatch<S, M: CookieMode> {
    Default,
    Stateless,
    Override(Box<CachedPipeline<S, M>>),
    Invalid(AppErr),
}

impl<S: Clone, M: CookieMode> SessionStackService<S, M> {
    fn resolve_override(
        &self,
        override_cfg: &SiteSessionCookieOverride,
    ) -> Result<CachedPipeline<S, M>, AppErr> {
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
        let built = self.template.build_pipeline(self.inner.clone(), &effective);
        let mut cache = self
            .overrides
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(cached) = cache.get(override_cfg) {
            return Ok(cached.clone());
        }
        if cache.len() < MAX_OVERRIDE_CACHE_ENTRIES {
            cache.insert(override_cfg.clone(), built.clone());
        }
        Ok(built)
    }
}

impl<S, M> Service<Request> for SessionStackService<S, M>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + Sync + 'static,
    S::Future: Send + 'static,
    M: CookieMode,
{
    type Response = Response;
    type Error = Infallible;
    type Future = ResponseFuture;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.default.service.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let dispatch = match SitePolicy::from_extensions(request.extensions()).map(|p| &p.session) {
            Some(SiteSessionPolicy::Stateless) => Dispatch::Stateless,
            Some(SiteSessionPolicy::Override(override_cfg)) if !override_cfg.is_empty() => {
                match self.resolve_override(override_cfg) {
                    Ok(pipeline) => Dispatch::Override(Box::new(pipeline)),
                    Err(error) => Dispatch::Invalid(error),
                }
            }
            _ => Dispatch::Default,
        };
        match dispatch {
            Dispatch::Default => {
                let fut = self.default.service.call(request);
                if !self.default.partitioned {
                    return fut;
                }
                let cookie_name = Arc::clone(&self.default.cookie_name);
                Box::pin(async move {
                    let Ok(mut response) = fut.await;
                    ensure_partitioned(&mut response, &cookie_name);
                    Ok(response)
                })
            }
            Dispatch::Stateless => {
                let mut inner = self.inner.clone();
                Box::pin(async move {
                    let Ok(()) = poll_fn(|cx| inner.poll_ready(cx)).await;
                    inner.call(request).await
                })
            }
            Dispatch::Override(mut pipeline) => Box::pin(async move {
                let Ok(()) = poll_fn(|cx| pipeline.service.poll_ready(cx)).await;
                let Ok(mut response) = pipeline.service.call(request).await;
                if pipeline.partitioned {
                    ensure_partitioned(&mut response, &pipeline.cookie_name);
                }
                Ok(response)
            }),
            Dispatch::Invalid(error) => Box::pin(async move { Ok(error.into_response()) }),
        }
    }
}
