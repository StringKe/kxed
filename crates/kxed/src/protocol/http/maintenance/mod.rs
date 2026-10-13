//! HTTP 维护 stage：套在 Security 等固定 pipeline stage 外侧，维护期间业务路由与 WebSocket upgrade 回 503。
//! 状态来自 Task 共享控制行（`TaskService::maintenance`），每个进程每秒读一次；运维端点不经过这里。

mod bypass;
#[cfg(test)]
mod tests;

#[cfg(feature = "fuzz")]
pub(crate) use bypass::fuzz_bypass;
pub(crate) use bypass::BYPASS_PREFIX;

use crate::plugin::AppState;
use crate::{App, AppErr};
use axum::extract::{Request, State};
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Router as AxumRouter;
use bypass::Bypass;
use kxed_core::crypto::AppConfig;
use kxed_core::ConfigRepository;
use kxed_task::{Maintenance, TaskService};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

/// 维护响应的错误码，写进 JSON 响应的 `error` 字段。
const MAINTENANCE_CODE: &str = "maintenance";
pub(crate) const DEFAULT_RETRY_SECS: u32 = 60;
const DEFAULT_MESSAGE: &str = "the service is down for maintenance";
const REFRESH: Duration = Duration::from_secs(1);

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

/// 请求路径读的缓存；后台循环每秒刷新，全部 gate 被丢弃（服务停止）后循环退出。
#[derive(Clone)]
struct MaintenanceGate {
    state: watch::Receiver<Snapshot>,
    page: Option<Arc<MaintenancePage>>,
}

impl MaintenanceGate {
    /// 必须在 Tokio runtime 内调用。没有 `TaskService` 的进程没有维护状态，返回 `None`。
    fn spawn(
        service: Option<Arc<TaskService>>,
        page: Option<Arc<MaintenancePage>>,
        secure: bool,
    ) -> Option<Self> {
        let service = service?;
        let (sender, state) = watch::channel(Snapshot::Unloaded);
        tokio::spawn(refresh(Arc::downgrade(&service), sender, secure));
        Some(Self { state, page })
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
    let Some(gate) = MaintenanceGate::spawn(state.get::<TaskService>(), page, !plain_http) else {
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
        if let Some(token) = bypass.opens(request.uri().path()) {
            return bypass.grant(token);
        }
        if bypass.admits(request.headers()) {
            return next.run(request).await;
        }
    }
    gate.refuse(&active)
}

/// 读取失败时保留上一次的结论，与队列暂停的刷新同一取舍；第一次就失败时按未维护放行，存储故障不让整个站点下线。
async fn refresh(service: Weak<TaskService>, state: watch::Sender<Snapshot>, secure: bool) {
    let mut ticks = tokio::time::interval(REFRESH);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut failing = false;
    loop {
        tokio::select! {
            () = state.closed() => return,
            _ = ticks.tick() => {}
        }
        let Some(service) = service.upgrade() else {
            return;
        };
        let read = service.maintenance().await;
        drop(service);
        match read {
            Ok(maintenance) => {
                failing = false;
                let active =
                    maintenance.map(|maintenance| Arc::new(Active::new(&maintenance, secure)));
                state.send_replace(Snapshot::Loaded(active));
            }
            Err(error) => {
                if !failing {
                    tracing::warn!(%error, "reading the maintenance state failed; keeping the last known state");
                }
                failing = true;
                state.send_if_modified(|snapshot| {
                    let first = !snapshot.loaded();
                    if first {
                        *snapshot = Snapshot::Loaded(None);
                    }
                    first
                });
            }
        }
    }
}
