use axum::http::header::{ACCESS_CONTROL_REQUEST_METHOD, ORIGIN};
use axum::http::{Method, Request, Response};
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};
use tower_http::cors::{Cors, CorsLayer, ResponseFuture};

/// 仅将同时携带 `Origin` 与 `Access-Control-Request-Method` 的预检请求交由 CORS 层直接应答，普通 `OPTIONS` 请求继续进入限流与业务路由；
/// 命中 `exempt_path_prefixes` 或 `exempt_paths` 的请求整个绕过 CORS 层。
#[derive(Clone)]
pub(crate) struct PreflightLayer {
    cors: CorsLayer,
    exempt_prefixes: Arc<[String]>,
    exempt_paths: Arc<BTreeSet<Box<str>>>,
}

impl PreflightLayer {
    pub(crate) fn new(
        cors: CorsLayer,
        exempt_prefixes: Vec<String>,
        exempt_paths: BTreeSet<Box<str>>,
    ) -> Self {
        Self {
            cors,
            exempt_prefixes: exempt_prefixes.into(),
            exempt_paths: Arc::new(exempt_paths),
        }
    }
}

impl<S: Clone> Layer<S> for PreflightLayer {
    type Service = PreflightSwitch<S>;

    fn layer(&self, inner: S) -> Self::Service {
        PreflightSwitch {
            cors: self.cors.layer(inner.clone()),
            inner,
            exempt_prefixes: Arc::clone(&self.exempt_prefixes),
            exempt_paths: Arc::clone(&self.exempt_paths),
        }
    }
}

#[derive(Clone)]
pub(crate) struct PreflightSwitch<S> {
    cors: Cors<S>,
    inner: S,
    exempt_prefixes: Arc<[String]>,
    exempt_paths: Arc<BTreeSet<Box<str>>>,
}

impl<S> PreflightSwitch<S> {
    /// 路径无法规范化时不豁免，避免 `%2f`、点段等写法借道。
    fn is_exempt(&self, path: &str) -> bool {
        if self.exempt_prefixes.is_empty() && self.exempt_paths.is_empty() {
            return false;
        }
        kxed_core::canonical_path(path).is_some_and(|path| {
            self.exempt_paths.contains(path.as_ref())
                || self
                    .exempt_prefixes
                    .iter()
                    .any(|prefix| kxed_core::matches_path_prefix(&path, prefix))
        })
    }
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for PreflightSwitch<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>>,
    S::Future: Unpin,
    ResBody: Default,
{
    type Response = Response<ResBody>;
    type Error = S::Error;
    type Future = PreflightFuture<ResponseFuture<S::Future>, S::Future>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match self.cors.poll_ready(cx) {
            Poll::Ready(Ok(())) => self.inner.poll_ready(cx),
            pending_or_error => pending_or_error,
        }
    }

    fn call(&mut self, request: Request<ReqBody>) -> Self::Future {
        if (request.method() == Method::OPTIONS && !is_preflight(&request))
            || self.is_exempt(request.uri().path())
        {
            PreflightFuture::Route(self.inner.call(request))
        } else {
            PreflightFuture::Cors(self.cors.call(request))
        }
    }
}

fn is_preflight<B>(request: &Request<B>) -> bool {
    let headers = request.headers();
    headers.contains_key(ORIGIN) && headers.contains_key(ACCESS_CONTROL_REQUEST_METHOD)
}

pub(crate) enum PreflightFuture<C, R> {
    Cors(C),
    Route(R),
}

impl<C, R, T> Future for PreflightFuture<C, R>
where
    C: Future<Output = T> + Unpin,
    R: Future<Output = T> + Unpin,
{
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        match self.get_mut() {
            PreflightFuture::Cors(future) => Pin::new(future).poll(cx),
            PreflightFuture::Route(future) => Pin::new(future).poll(cx),
        }
    }
}
