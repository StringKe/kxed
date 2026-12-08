//! 零堆分配的同步 HTTP 边界守卫适配层：将前置拦截与后置响应改写组合为静态 Tower `Service` 栈，整条流水线仅在路由边界装箱一次。

pub(crate) mod body_limit;
pub(crate) mod client_ip;
pub(crate) mod csrf;
pub(crate) mod edge;
pub(crate) mod forwarded;
pub(crate) mod host;
pub(crate) mod https_redirect;
pub(crate) mod origin;
pub(crate) mod origin_secret;
pub(crate) mod preflight;
pub(crate) mod warn_rate;

use axum::extract::Request;
use axum::response::Response;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

pub(crate) trait Guard: Send + Sync + 'static {
    type Ctx: Send + Unpin + 'static;

    /// 请求进入下游前的同步检查；返回 `Err` 时直接短路返回拒绝响应。
    fn enter(&self, request: &mut Request) -> Result<Self::Ctx, Box<Response>>;

    /// 下游返回响应后的同步改写；被 [`enter`](Self::enter) 拒绝的响应不经过此处。
    fn leave(&self, _ctx: Self::Ctx, _response: &mut Response) {}
}

pub(crate) struct GuardLayer<G>(Arc<G>);

impl<G> GuardLayer<G> {
    pub(crate) fn new(guard: G) -> Self {
        Self(Arc::new(guard))
    }
}

impl<G> Clone for GuardLayer<G> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S, G: Guard> Layer<S> for GuardLayer<G> {
    type Service = Guarded<S, G>;

    fn layer(&self, inner: S) -> Self::Service {
        Guarded {
            inner,
            guard: self.0.clone(),
        }
    }
}

pub(crate) struct Guarded<S, G> {
    inner: S,
    guard: Arc<G>,
}

impl<S: Clone, G> Clone for Guarded<S, G> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            guard: self.guard.clone(),
        }
    }
}

impl<S, G> Service<Request> for Guarded<S, G>
where
    S: Service<Request, Response = Response>,
    S::Future: Unpin,
    G: Guard,
{
    type Response = Response;
    type Error = S::Error;
    type Future = GuardedFuture<S::Future, G>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        match self.guard.enter(&mut request) {
            Ok(ctx) => GuardedFuture::Running {
                future: self.inner.call(request),
                guard: self.guard.clone(),
                ctx: Some(ctx),
            },
            Err(response) => GuardedFuture::Rejected(Some(*response)),
        }
    }
}

pub(crate) enum GuardedFuture<F, G: Guard> {
    Rejected(Option<Response>),
    Running {
        future: F,
        guard: Arc<G>,
        ctx: Option<G::Ctx>,
    },
}

impl<F, E, G> Future for GuardedFuture<F, G>
where
    F: Future<Output = Result<Response, E>> + Unpin,
    G: Guard,
{
    type Output = Result<Response, E>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut() {
            Self::Rejected(response) => Poll::Ready(Ok(response
                .take()
                .expect("guard response polled after completion"))),
            Self::Running { future, guard, ctx } => {
                let mut response = match Pin::new(future).poll(context) {
                    Poll::Ready(Ok(response)) => response,
                    other => return other,
                };
                let ctx = ctx.take().expect("guard context polled after completion");
                guard.leave(ctx, &mut response);
                Poll::Ready(Ok(response))
            }
        }
    }
}
