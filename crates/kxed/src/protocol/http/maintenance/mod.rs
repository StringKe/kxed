//! HTTP 维护 stage：套在 Security 等固定 pipeline stage 外侧，维护期间业务路由与 WebSocket upgrade 回 503。
//! 状态来自 `TaskService::maintenance_updates`：队列控制的刷新循环读控制行时一并发布，这里只订阅，不再单独轮询；运维端点不经过这里。

mod bypass;
#[cfg(test)]
mod tests;

#[cfg(feature = "fuzz")]
pub(crate) use bypass::fuzz_bypass;
pub(crate) use bypass::BYPASS_PREFIX;

use super::client_source::Sources;
use crate::plugin::AppState;
use crate::{App, AppErr};
use axum::extract::{Request, State};
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Router as AxumRouter;
use bypass::{Bypass, Open};
use kxed_core::crypto::AppConfig;
use kxed_core::ConfigRepository;
use kxed_task::{Maintenance, MaintenanceSnapshot, TaskService};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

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
    fn new(maintenance: &Maintenance, secure: bool) -> Self {
        Self {
            retry_after_secs: maintenance
                .retry_after_secs()
                .unwrap_or(DEFAULT_RETRY_SECS)
                .max(1),
            bypass: maintenance
                .bypass_digest()
                .map(|digest| Bypass::new(digest, secure)),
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
#[derive(Clone)]
struct MaintenanceGate {
    state: watch::Receiver<Snapshot>,
    page: Option<Arc<MaintenancePage>>,
    sources: Sources,
}

impl MaintenanceGate {
    /// 必须在 Tokio runtime 内调用。没有 `TaskService` 的进程没有维护状态，返回 `None`。
    fn spawn(
        service: Option<Arc<TaskService>>,
        page: Option<Arc<MaintenancePage>>,
        secure: bool,
        sources: Sources,
    ) -> Option<Self> {
        let updates = service?.maintenance_updates();
        let (sender, state) = watch::channel(Snapshot::Unloaded);
        tokio::spawn(follow(updates, sender, secure));
        Some(Self {
            state,
            page,
            sources,
        })
    }

    async fn current(&self) -> Option<Arc<Active>> {
        let mut state = self.state.clone();
        let _ = state.wait_for(Snapshot::loaded).await;
        let snapshot = state.borrow().active();
        snapshot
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
    let plain_http = state
        .get::<ConfigRepository>()
        .and_then(|repository| repository.config::<AppConfig>().ok())
        .is_some_and(|app| app.url().is_some_and(|url| url.starts_with("http://")));
    let sources = Sources::new(state);
    let service = state.get::<TaskService>();
    let Some(gate) = MaintenanceGate::spawn(service, page, !plain_http, sources) else {
        return (router, separate);
    };
    let separate = separate.map(|separate| layer(separate, gate.clone()));
    (layer(router, gate), separate)
}

/// `Router::layer` 套在每条路由与 fallback 上：未匹配的路径与放行入口也经过这里，
/// 外层准入仍读得到 `MatchedPath`；与运维端点 merge 时两边都是缺省 fallback，axum 取后者，即这一份。
fn layer(router: AxumRouter, gate: MaintenanceGate) -> AxumRouter {
    router.layer(axum::middleware::from_fn_with_state(gate, admit))
}

async fn admit(State(gate): State<MaintenanceGate>, request: Request, next: Next) -> Response {
    let Some(active) = gate.current().await else {
        return next.run(request).await;
    };
    if let Some(bypass) = &active.bypass {
        match bypass.opens(request.uri().path(), gate.sources.of(&request)) {
            Open::Granted(token) => return bypass.grant(token),
            Open::Throttled(wait) => return throttled(wait),
            Open::NotEntry | Open::Refused => {}
        }
        if bypass.admits(request.headers()) {
            return next.run(request).await;
        }
    }
    gate.refuse(&active)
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
    secure: bool,
) {
    loop {
        let snapshot = match &*updates.borrow_and_update() {
            MaintenanceSnapshot::Loaded(maintenance) => Snapshot::Loaded(
                maintenance
                    .as_ref()
                    .map(|maintenance| Arc::new(Active::new(maintenance, secure))),
            ),
            _ => Snapshot::Unloaded,
        };
        state.send_replace(snapshot);
        tokio::select! {
            () = state.closed() => return,
            changed = updates.changed() => if changed.is_err() { return },
        }
    }
}
