//! 同步 HTTP 边界守卫适配层：将前置拦截与后置响应改写组合为原生 [`Middleware`]。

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

use kxed_core::http::middleware::{BoxHttpService, Middleware};
use kxed_core::http::{Request, Response};
use std::sync::Arc;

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

impl<G: Guard> Middleware for GuardLayer<G> {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let guard = Arc::clone(&self.0);
        BoxHttpService::from_fn(move |mut request| {
            let guard = Arc::clone(&guard);
            let next = next.clone();
            async move {
                match guard.enter(&mut request) {
                    Ok(ctx) => {
                        let mut response = next.call(request).await;
                        guard.leave(ctx, &mut response);
                        response
                    }
                    Err(response) => *response,
                }
            }
        })
    }
}
