use axum::http::header::{ACCESS_CONTROL_REQUEST_METHOD, ORIGIN};
use axum::http::{Method, Request, Response};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tower::{Layer, Service};
use tower_http::cors::{Cors, CorsLayer, ResponseFuture};

// tower-http 的 Cors 会直接应答任何 OPTIONS，不区分是否是 CORS 预检；
// 只把带 Origin 与 Access-Control-Request-Method 的预检交给它，
// 其余 OPTIONS 照常进入 rate limit、路由与应用 handler。
#[derive(Clone)]
pub(crate) struct PreflightLayer(CorsLayer);

impl PreflightLayer {
    pub(crate) fn new(cors: CorsLayer) -> Self {
        Self(cors)
    }
}

impl<S: Clone> Layer<S> for PreflightLayer {
    type Service = PreflightGate<S>;

    fn layer(&self, inner: S) -> Self::Service {
        PreflightGate {
            cors: self.0.layer(inner.clone()),
            inner,
        }
    }
}

#[derive(Clone)]
pub(crate) struct PreflightGate<S> {
    cors: Cors<S>,
    inner: S,
}

impl<S, ReqBody, ResBody> Service<Request<ReqBody>> for PreflightGate<S>
where
    S: Service<Request<ReqBody>, Response = Response<ResBody>>,
    S::Future: Unpin,
    ResBody: Default,
{
    type Response = Response<ResBody>;
    type Error = S::Error;
    type Future = GateFuture<ResponseFuture<S::Future>, S::Future>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match self.cors.poll_ready(cx) {
            Poll::Ready(Ok(())) => self.inner.poll_ready(cx),
            pending_or_error => pending_or_error,
        }
    }

    fn call(&mut self, request: Request<ReqBody>) -> Self::Future {
        if request.method() == Method::OPTIONS && !is_preflight(&request) {
            GateFuture::Route(self.inner.call(request))
        } else {
            GateFuture::Cors(self.cors.call(request))
        }
    }
}

fn is_preflight<B>(request: &Request<B>) -> bool {
    let headers = request.headers();
    headers.contains_key(ORIGIN) && headers.contains_key(ACCESS_CONTROL_REQUEST_METHOD)
}

pub(crate) enum GateFuture<C, R> {
    Cors(C),
    Route(R),
}

impl<C, R, T> Future for GateFuture<C, R>
where
    C: Future<Output = T> + Unpin,
    R: Future<Output = T> + Unpin,
{
    type Output = T;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        match self.get_mut() {
            GateFuture::Cors(future) => Pin::new(future).poll(cx),
            GateFuture::Route(future) => Pin::new(future).poll(cx),
        }
    }
}
