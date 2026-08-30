use crate::{
    broadcast_with_runtime, push_with_runtime, AppErr, ConfigError, ConfigRepository,
    ConfigSection, Event, HttpRequestAdmission, Identity, Reject, RequestContext, Runtime, Uid,
};
use axum::extract::FromRequestParts;
use axum::http::{request::Parts, StatusCode};
use bytes::Bytes;
use std::pin::Pin;
use std::sync::{Arc, Weak};

#[derive(Clone)]
pub(crate) struct HttpRuntimeContext {
    runtime: Weak<Runtime>,
}

pub(crate) struct HttpRequestGuard {
    runtime: Arc<Runtime>,
    request: RequestContext,
    _admission: HttpRequestAdmission,
}

impl HttpRequestGuard {
    pub(crate) fn new(runtime: Arc<Runtime>, admission: HttpRequestAdmission) -> Self {
        let id = runtime.presence.conns.alloc();
        runtime.connections_added(1);
        let request = RequestContext::cancellable(
            Arc::<str>::from(format!("http-{:016x}", id.0)),
            runtime.plugin_state.clone(),
        );
        Self {
            runtime,
            request,
            _admission: admission,
        }
    }

    pub(crate) fn runtime_context(&self) -> HttpRuntimeContext {
        HttpRuntimeContext {
            runtime: Arc::downgrade(&self.runtime),
        }
    }

    pub(crate) fn request_context(&self) -> RequestContext {
        self.request.clone()
    }

    pub(crate) fn is_accepting(&self) -> bool {
        self.runtime.is_accepting()
    }

    pub(crate) fn request_id(&self) -> &str {
        self.request.request_id()
    }
}

impl Drop for HttpRequestGuard {
    fn drop(&mut self) {
        self.request.cancel();
        self.runtime.connections_removed(1);
    }
}

pub(crate) struct HttpRequestBody {
    inner: axum::body::Body,
    _guard: HttpRequestGuard,
}

impl HttpRequestBody {
    pub(crate) fn new(inner: axum::body::Body, guard: HttpRequestGuard) -> Self {
        Self {
            inner,
            _guard: guard,
        }
    }
}

impl axum::body::HttpBody for HttpRequestBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<std::result::Result<http_body::Frame<Self::Data>, Self::Error>>>
    {
        let this = self.get_mut();
        Pin::new(&mut this.inner).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

#[derive(Clone)]
pub struct AppCtx {
    pub(crate) runtime: Weak<Runtime>,
    pub(crate) request: Option<RequestContext>,
}

impl AppCtx {
    pub fn current() -> std::result::Result<Self, AppErr> {
        let runtime = Runtime::current()?;
        Ok(Self {
            runtime: Arc::downgrade(&runtime),
            request: None,
        })
    }

    fn runtime(&self) -> std::result::Result<Arc<Runtime>, Reject> {
        let runtime = self.runtime.upgrade().ok_or(Reject::Closed)?;
        if runtime.is_operational() {
            Ok(runtime)
        } else {
            Err(Reject::Closed)
        }
    }

    pub fn push<E: Event>(&self, uid: Uid, event: E) -> std::result::Result<(), Reject> {
        push_with_runtime(&self.runtime()?, &uid, &event)
    }

    pub fn broadcast<E: Event>(&self, topic: &str, event: E) -> std::result::Result<(), Reject> {
        broadcast_with_runtime(&self.runtime()?, topic, &event)
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        if let Some(request) = &self.request {
            request.state::<T>()
        } else {
            self.runtime.upgrade()?.plugin_state.get::<T>()
        }
    }

    pub fn config<T>(&self) -> std::result::Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        let repository = self
            .state::<ConfigRepository>()
            .ok_or(ConfigError::Unavailable)?;
        repository.section::<T>()
    }

    pub fn request_context(&self) -> Option<&RequestContext> {
        self.request.as_ref()
    }

    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.request.as_ref()?.identity()
    }
}

impl<S> FromRequestParts<S> for AppCtx
where
    S: Send + Sync,
{
    type Rejection = AppErr;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        let request = parts.extensions.get::<RequestContext>().cloned();
        let runtime = parts.extensions.get::<HttpRuntimeContext>().cloned();
        match (request, runtime) {
            (Some(request), Some(runtime)) => Ok(Self {
                runtime: runtime.runtime,
                request: Some(request),
            }),
            _ => Err(AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "framework request context is unavailable",
            )),
        }
    }
}
