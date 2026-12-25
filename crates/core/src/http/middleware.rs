//! 原生 HTTP 中间件体系：`&self HttpService`、`BoxHttpService`、`Middleware`、`Next`、`Guard` 与函数式包装器。

use super::body::{Request, Response};
use super::extract::State;
use super::response::IntoResponse;
use futures_util::future::BoxFuture;
use std::future::Future;
use std::sync::Arc;

/// 原生异步 HTTP 服务抽象（无需 `&mut self` 与 `poll_ready` 样板）。
pub trait HttpService: Send + Sync + 'static {
    fn call(&self, req: Request) -> impl Future<Output = Response> + Send;
}

trait ErasedHttpService: Send + Sync + 'static {
    fn call_boxed(&self, req: Request) -> BoxFuture<'static, Response>;
}

struct ServiceAdapter<S>(Arc<S>);

impl<S: HttpService> ErasedHttpService for ServiceAdapter<S> {
    fn call_boxed(&self, req: Request) -> BoxFuture<'static, Response> {
        let svc = Arc::clone(&self.0);
        Box::pin(async move { svc.call(req).await })
    }
}

struct FnService<F>(Arc<F>);

impl<F, Fut> ErasedHttpService for FnService<F>
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    fn call_boxed(&self, req: Request) -> BoxFuture<'static, Response> {
        Box::pin((self.0)(req))
    }
}

/// 类型擦除的共享 HTTP 服务句柄，可廉价 `Clone` 与跨任务共享。
#[derive(Clone)]
pub struct BoxHttpService(Arc<dyn ErasedHttpService>);

impl std::fmt::Debug for BoxHttpService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoxHttpService").finish_non_exhaustive()
    }
}

impl BoxHttpService {
    pub fn new<S: HttpService>(service: S) -> Self {
        Self(Arc::new(ServiceAdapter(Arc::new(service))))
    }

    pub fn from_fn<F, Fut>(f: F) -> Self
    where
        F: Fn(Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Response> + Send + 'static,
    {
        Self(Arc::new(FnService(Arc::new(f))))
    }

    pub async fn call(&self, req: Request) -> Response {
        self.0.call_boxed(req).await
    }
}

impl HttpService for BoxHttpService {
    fn call(&self, req: Request) -> impl Future<Output = Response> + Send {
        self.0.call_boxed(req)
    }
}

/// 将内层 [`BoxHttpService`] 包装为新服务的中间件 trait。
pub trait Middleware: Send + Sync + 'static {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService;
}

impl<M: Middleware + ?Sized> Middleware for Arc<M> {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        (**self).wrap(next)
    }
}

/// 传给函数式中间件的下游调用句柄。
#[derive(Clone, Debug)]
pub struct Next {
    inner: BoxHttpService,
}

impl Next {
    pub fn new(inner: BoxHttpService) -> Self {
        Self { inner }
    }

    pub async fn run(self, req: Request) -> Response {
        self.inner.call(req).await
    }
}

/// 基于 `async fn(Request, Next) -> impl IntoResponse` 构造中间件。
pub fn from_fn<F, Fut, R>(f: F) -> FromFn<F>
where
    F: Fn(Request, Next) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: IntoResponse,
{
    FromFn { f }
}

#[derive(Clone, Debug)]
pub struct FromFn<F> {
    f: F,
}

impl<F, Fut, R> Middleware for FromFn<F>
where
    F: Fn(Request, Next) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: IntoResponse,
{
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let f = self.f.clone();
        BoxHttpService::from_fn(move |req| {
            let f = f.clone();
            let next = Next::new(next.clone());
            async move { f(req, next).await.into_response() }
        })
    }
}

/// 基于 `async fn(State<S>, Request, Next) -> impl IntoResponse` 构造带状态的中间件。
pub fn from_fn_with_state<S, F, Fut, R>(state: S, f: F) -> FromFnWithState<S, F>
where
    S: Clone + Send + Sync + 'static,
    F: Fn(State<S>, Request, Next) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: IntoResponse,
{
    FromFnWithState { state, f }
}

#[derive(Clone, Debug)]
pub struct FromFnWithState<S, F> {
    state: S,
    f: F,
}

impl<S, F, Fut, R> Middleware for FromFnWithState<S, F>
where
    S: Clone + Send + Sync + 'static,
    F: Fn(State<S>, Request, Next) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: IntoResponse,
{
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let state = self.state.clone();
        let f = self.f.clone();
        BoxHttpService::from_fn(move |req| {
            let state = state.clone();
            let f = f.clone();
            let next = Next::new(next.clone());
            async move { f(State(state), req, next).await.into_response() }
        })
    }
}

/// 异步改写请求的中间件。
pub fn map_request<F, Fut>(f: F) -> MapRequest<F>
where
    F: Fn(Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Request> + Send + 'static,
{
    MapRequest { f }
}

#[derive(Clone, Debug)]
pub struct MapRequest<F> {
    f: F,
}

impl<F, Fut> Middleware for MapRequest<F>
where
    F: Fn(Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Request> + Send + 'static,
{
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let f = self.f.clone();
        BoxHttpService::from_fn(move |req| {
            let f = f.clone();
            let next = next.clone();
            async move {
                let req = f(req).await;
                next.call(req).await
            }
        })
    }
}

/// 异步改写响应的中间件。
pub fn map_response<F, Fut>(f: F) -> MapResponse<F>
where
    F: Fn(Response) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    MapResponse { f }
}

#[derive(Clone, Debug)]
pub struct MapResponse<F> {
    f: F,
}

impl<F, Fut> Middleware for MapResponse<F>
where
    F: Fn(Response) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let f = self.f.clone();
        BoxHttpService::from_fn(move |req| {
            let f = f.clone();
            let next = next.clone();
            async move {
                let res = next.call(req).await;
                f(res).await
            }
        })
    }
}

/// 零分配同步请求守卫原语：放行时继续调用下游，拒绝时直接短路返回响应。
pub trait Guard: Send + Sync + 'static {
    #[allow(clippy::result_large_err)]
    fn check(&self, req: &mut Request) -> Result<(), Response>;
}

/// 将同步 [`Guard`] 包装为 [`Middleware`]。
#[derive(Clone, Debug)]
pub struct GuardLayer<G>(pub G);

impl<G: Guard + Clone> Middleware for GuardLayer<G> {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let guard = self.0.clone();
        BoxHttpService::from_fn(move |mut req| {
            let guard = guard.clone();
            let next = next.clone();
            async move {
                match guard.check(&mut req) {
                    Ok(()) => next.call(req).await,
                    Err(res) => res,
                }
            }
        })
    }
}
