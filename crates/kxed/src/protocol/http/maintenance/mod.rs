//! HTTP 维护 stage：套在 Security 等固定 pipeline stage 外侧，维护期间业务路由与 WebSocket upgrade 回 503。
//! 状态订阅自 `TaskService::maintenance_updates`（随队列控制刷新循环同步发布，无独立轮询）；运维端点绕过此层。

mod bypass;
#[cfg(test)]
mod tests;

#[cfg(feature = "fuzz")]
pub(crate) use bypass::fuzz_bypass;
pub(crate) use bypass::BYPASS_PREFIX;

use super::client_source::Sources;
use crate::plugin::AppState;
use crate::{App, AppErr};
use arc_swap::ArcSwap;
use axum::extract::Request;
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router as AxumRouter;
use bypass::{bypass_cookie_name, Bypass, Open};
use kxed_core::crypto::AppConfig;
use kxed_core::ConfigRepository;
use kxed_runtime::task::{Maintenance, MaintenanceSnapshot, TaskService};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::watch;
use tower_layer::Layer;
use tower_service::Service;

/// 维护响应的错误码，写进 JSON 响应的 `error` 字段。
const MAINTENANCE_CODE: &str = "maintenance";
/// 与 Security 限流同一个 code，客户端按同一种 429 处理。
const THROTTLED_CODE: &str = "rate_limited";
pub(crate) const DEFAULT_RETRY_SECS: u32 = 60;
const DEFAULT_MESSAGE: &str = "the service is down for maintenance";

type PageFn = dyn Fn(Option<&str>) -> Response + Send + Sync;

/// `App::maintenance_page` 登记的页面，经 App state 交给 Transport。
struct MaintenancePage(Arc<PageFn>);

impl App {
    /// 维护期间业务路由的响应，参数是 `./app down --message` 的文案。
    /// 状态码固定为 503，`Retry-After` 由框架写入；不调用时回 JSON 错误 `{"error":"maintenance"}`。
    pub fn maintenance_page<F, R>(self, page: F) -> Self
    where
        F: Fn(Option<&str>) -> R + Send + Sync + 'static,
        R: IntoResponse,
    {
        let page: Arc<PageFn> = Arc::new(move |message| page(message).into_response());
        self.provide(MaintenancePage(page))
    }
}

/// 进行中的一次维护，读到状态时算好放行凭据。
#[derive(Debug)]
struct Active {
    retry_after_secs: u32,
    message: Option<String>,
    bypass: Option<Bypass>,
}

impl Active {
    fn new(maintenance: &Maintenance, secure: bool, cookie_name: &str) -> Self {
        Self {
            retry_after_secs: maintenance
                .retry_after_secs()
                .unwrap_or(DEFAULT_RETRY_SECS)
                .max(1),
            bypass: maintenance
                .bypass_digest()
                .map(|digest| Bypass::with_cookie_name(digest, secure, cookie_name.to_owned())),
            message: maintenance.message().map(str::to_owned),
        }
    }
}

#[derive(Clone, Debug)]
enum Snapshot {
    /// 进程启动后还没读到过一次：请求等第一次读取，刚执行过 `down` 的应用不会先放行一批请求。
    Unloaded,
    Loaded(Option<Arc<Active>>),
}

impl Snapshot {
    fn loaded(&self) -> bool {
        matches!(self, Self::Loaded(_))
    }

    fn active(&self) -> Option<Arc<Active>> {
        match self {
            Self::Loaded(active) => active.clone(),
            Self::Unloaded => None,
        }
    }
}

/// 请求路径读的缓存；后台任务跟随 TaskService 的维护快照，全部 gate 被丢弃（服务停止）后退出。
/// 请求路径只读 `current`（无锁快照，没有维护时不分配也不克隆）；`loaded` 只在启动后第一次读取前被等待，也让后台任务看得到 gate 是否还在。
#[derive(Clone)]
struct MaintenanceGate {
    current: Arc<ArcSwap<Snapshot>>,
    loaded: Arc<watch::Receiver<Snapshot>>,
    page: Option<Arc<MaintenancePage>>,
    sources: Sources,
}

impl MaintenanceGate {
    /// 必须在 Tokio runtime 内调用。没有 `TaskService` 的进程没有维护状态，返回 `None`。
    fn spawn(
        service: Option<Arc<TaskService>>,
        page: Option<Arc<MaintenancePage>>,
        secure: bool,
        cookie_name: String,
        sources: Sources,
    ) -> Option<Self> {
        let updates = service?.maintenance_updates();
        let (sender, loaded) = watch::channel(Snapshot::Unloaded);
        let current = Arc::new(ArcSwap::from_pointee(Snapshot::Unloaded));
        tokio::spawn(follow(
            updates,
            sender,
            current.clone(),
            secure,
            cookie_name,
        ));
        Some(Self {
            current,
            loaded: Arc::new(loaded),
            page,
            sources,
        })
    }

    /// 只在进程启动后第一次读取之前走到：等到读取完成再按结果处置。
    async fn loaded_active(&self) -> Option<Arc<Active>> {
        let mut state = (*self.loaded).clone();
        let _ = state.wait_for(Snapshot::loaded).await;
        let snapshot = state.borrow().active();
        snapshot
    }

    /// 维护进行中时对一个请求的处置：`None` 是放行，`Some` 是直接给出的响应。
    fn verdict(&self, active: &Active, request: &Request) -> Option<Response> {
        if let Some(bypass) = &active.bypass {
            match bypass.opens(request.uri().path(), self.sources.of(request)) {
                Open::Granted(token) => return Some(bypass.grant(token)),
                Open::Throttled(wait) => return Some(throttled(wait)),
                Open::NotEntry | Open::Refused => {}
            }
            if bypass.admits(request.headers()) {
                return None;
            }
        }
        Some(self.refuse(active))
    }

    fn refuse(&self, active: &Active) -> Response {
        let Some(page) = &self.page else {
            let message = active.message.as_deref().unwrap_or(DEFAULT_MESSAGE);
            let retry_after = Duration::from_secs(u64::from(active.retry_after_secs));
            return AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message)
                .with_code(MAINTENANCE_CODE)
                .with_retry_after(retry_after)
                .into_response();
        };
        let mut response = (page.0)(active.message.as_deref());
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
        response
            .headers_mut()
            .insert(RETRY_AFTER, HeaderValue::from(active.retry_after_secs));
        response
    }
}

/// Transport 在 pipeline 之后、并入运维端点之前调用：公网业务 graph 与独立 WebSocket graph 共用一个 gate。
pub(crate) fn guard(
    state: &AppState,
    router: AxumRouter,
    separate: Option<AxumRouter>,
) -> (AxumRouter, Option<AxumRouter>) {
    let page = state.get::<MaintenancePage>();
    let app = state
        .get::<ConfigRepository>()
        .and_then(|repository| repository.config::<AppConfig>().ok());
    let plain_http = app
        .as_ref()
        .is_some_and(|app| app.url().is_some_and(|url| url.starts_with("http://")));
    let cookie_name = bypass_cookie_name(app.as_deref());
    let sources = Sources::new(state);
    let service = state.get::<TaskService>();
    let Some(gate) = MaintenanceGate::spawn(service, page, !plain_http, cookie_name, sources)
    else {
        return (router, separate);
    };
    let separate = separate.map(|separate| layer(separate, gate.clone()));
    (layer(router, gate), separate)
}

/// `Router::layer` 套在每条路由与 fallback 上：未匹配的路径与放行入口也经过这里，外层准入仍读得到 `MatchedPath`；与运维端点 merge 时两边都是缺省 fallback，axum 取后者，即这一份。
fn layer(router: AxumRouter, gate: MaintenanceGate) -> AxumRouter {
    router.layer(MaintenanceLayer(gate))
}

#[derive(Clone)]
struct MaintenanceLayer(MaintenanceGate);

impl<S> Layer<S> for MaintenanceLayer {
    type Service = Maintained<S>;

    fn layer(&self, inner: S) -> Self::Service {
        Maintained {
            inner,
            gate: self.0.clone(),
        }
    }
}

/// 手写 Service 而不用 `from_fn`：没有维护的常态下每个请求只读一次快照，不克隆 `watch` 接收端，也不装箱 `Next` 与 future。
#[derive(Clone)]
struct Maintained<S> {
    inner: S,
    gate: MaintenanceGate,
}

type Waiting = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

enum MaintainedFuture<F> {
    Inner(F),
    Refused(Option<Response>),
    /// 启动后第一次读取之前的请求，只在进程刚启动时出现。
    Waiting(Waiting),
}

impl<S> Service<Request> for Maintained<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + Unpin + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = MaintainedFuture<S::Future>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let snapshot = self.gate.current.load();
        let active = match &**snapshot {
            Snapshot::Loaded(None) => return MaintainedFuture::Inner(self.inner.call(request)),
            Snapshot::Loaded(Some(active)) => active.clone(),
            Snapshot::Unloaded => {
                drop(snapshot);
                return self.wait_for_first_load(request);
            }
        };
        drop(snapshot);
        match self.gate.verdict(&active, &request) {
            None => MaintainedFuture::Inner(self.inner.call(request)),
            Some(response) => MaintainedFuture::Refused(Some(response)),
        }
    }
}

impl<S> Maintained<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + Unpin + 'static,
{
    #[cold]
    fn wait_for_first_load(&mut self, request: Request) -> MaintainedFuture<S::Future> {
        let not_ready = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, not_ready);
        let gate = self.gate.clone();
        MaintainedFuture::Waiting(Box::pin(async move {
            let refused = match gate.loaded_active().await {
                Some(active) => gate.verdict(&active, &request),
                None => None,
            };
            match refused {
                Some(response) => Ok(response),
                None => ready.call(request).await,
            }
        }))
    }
}

impl<F> Future for MaintainedFuture<F>
where
    F: Future<Output = Result<Response, Infallible>> + Unpin,
{
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match self.get_mut() {
            Self::Inner(future) => Pin::new(future).poll(context),
            Self::Refused(response) => Poll::Ready(Ok(response
                .take()
                .expect("maintenance response polled after completion"))),
            Self::Waiting(future) => future.as_mut().poll(context),
        }
    }
}

/// `Retry-After` 向上取整到秒，客户端按它重试时窗口已经结束。
fn throttled(wait: Duration) -> Response {
    let wait = Duration::from_secs(wait.as_secs() + u64::from(wait.subsec_nanos() > 0));
    AppErr::new(
        StatusCode::TOO_MANY_REQUESTS,
        "too many wrong maintenance bypass secrets; retry later",
    )
    .with_code(THROTTLED_CODE)
    .with_retry_after(wait)
    .into_response()
}

/// 跟随 TaskService 的维护快照，内容变化时才重算放行凭据；service 停止或全部 gate 被丢弃后退出。读失败的取舍在 TaskService 侧。
async fn follow(
    mut updates: watch::Receiver<MaintenanceSnapshot>,
    state: watch::Sender<Snapshot>,
    current: Arc<ArcSwap<Snapshot>>,
    secure: bool,
    cookie_name: String,
) {
    loop {
        let snapshot = match &*updates.borrow_and_update() {
            MaintenanceSnapshot::Loaded(maintenance) => Snapshot::Loaded(
                maintenance
                    .as_ref()
                    .map(|maintenance| Arc::new(Active::new(maintenance, secure, &cookie_name))),
            ),
            _ => Snapshot::Unloaded,
        };
        current.store(Arc::new(snapshot.clone()));
        state.send_replace(snapshot);
        tokio::select! {
            () = state.closed() => return,
            changed = updates.changed() => if changed.is_err() { return },
        }
    }
}
