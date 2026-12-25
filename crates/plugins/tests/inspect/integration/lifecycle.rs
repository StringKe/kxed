use crate::support::{recording, request, serial};
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ManagementRoutes, ProcessTopology};
use kxed_plugins::inspect::{InspectPlugin, InspectedRequests};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<String>>>;
type Captured = Arc<Mutex<Option<Arc<InspectedRequests>>>>;

/// 依赖 `InspectPlugin`，在每个阶段看一次缓冲是否可取并留下它，再按 `outcome` 成功、失败或挂起。
struct Later {
    seen: Seen,
    captured: Captured,
    outcome: Outcome,
    entered: Arc<Notify>,
}

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

impl Later {
    fn new(outcome: Outcome) -> (Seen, Captured, Self) {
        let (seen, captured) = (Seen::default(), Captured::default());
        let later = Self {
            seen: seen.clone(),
            captured: captured.clone(),
            outcome,
            entered: Arc::new(Notify::new()),
        };
        (seen, captured, later)
    }

    fn record(&self, round: &str, requests: Option<Arc<InspectedRequests>>) {
        let found = if requests.is_some() {
            "requests"
        } else {
            "none"
        };
        self.seen.lock().unwrap().push(format!("{round}:{found}"));
        *self.captured.lock().unwrap() = requests;
    }
}

impl Plugin for Later {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<InspectPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.record("start", ctx.app_state().get::<InspectedRequests>());
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("later startup failed")),
            Outcome::Hang => {
                self.entered.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("begin_drain", ctx.app_state().get::<InspectedRequests>());
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("drain", ctx.app_state().get::<InspectedRequests>());
        Ok(())
    }
}

const ROUNDS: [&str; 3] = ["start:requests", "begin_drain:requests", "drain:requests"];

fn harness() -> PluginHarness {
    PluginHarness::new()
        .config_override("inspect.enabled", true)
        .plugin(InspectPlugin::new())
}

fn manager(routes: ManagementRoutes) -> PluginManager {
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("inspect.enabled", true)
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide_framework_state(routes).unwrap();
    manager.register(InspectPlugin::new()).unwrap();
    manager
}

#[tokio::test]
async fn a_dependent_reads_the_buffer_through_both_drain_rounds_and_shutdown_stops_it() {
    let _serial = serial().await;
    let (seen, _, later) = Later::new(Outcome::Succeed);
    let mut running = harness().plugin(later).boot().await.unwrap();
    assert!(running.status::<InspectPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
}

#[tokio::test]
async fn a_dependent_fails_to_register_without_the_plugin() {
    let (_, _, later) = Later::new(Outcome::Succeed);
    let error = PluginHarness::new().plugin(later).boot().await.err();
    let error = error.expect("InspectPlugin is required").to_string();
    assert!(error.contains("InspectPlugin"), "{error}");
}

/// 后一个 plugin 启动失败时 `InspectPlugin` 随之回滚，回滚后 Layer 停止写入该缓冲。
#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let mut recording = recording(10).await;
    recording.running.shutdown().await.unwrap();
    let (seen, captured, later) = Later::new(Outcome::Fail);
    let error = harness().plugin(later).boot().await.err();
    let error = error.expect("the later plugin fails start").to_string();
    assert!(error.contains("later startup failed"), "{error}");
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
    request("/after-rollback", Some(200), || {});
    let rolled_back = captured.lock().unwrap().clone().expect("the buffer");
    assert!(rolled_back.is_empty());
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let _serial = serial().await;
    let (seen, _, later) = Later::new(Outcome::Hang);
    let entered = later.entered.clone();
    let mut manager = manager(ManagementRoutes::default());
    manager.register(later).unwrap();
    {
        // InspectPlugin 已启动、后一个 plugin 挂在 start 里时丢弃 boot，等同进程在启动中途被取消。
        let mut boot = Box::pin(manager.boot());
        tokio::select! {
            _ = &mut boot => panic!("the hanging plugin never finishes start"),
            () = entered.notified() => {}
        }
    }
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(!manager.readiness().is_ready());
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
}

fn routes(requests: &InspectedRequests) -> Vec<String> {
    let page = requests.page(None, 10).into_iter();
    page.map(|request| request.route).collect()
}

/// 同一进程里两个 App 都开启记录时各自收到每条请求，后启动的那个停机不影响先启动的继续记录。
#[tokio::test]
async fn every_recording_instance_in_the_process_keeps_recording() {
    let first = recording(10).await;
    let mut second = harness().boot().await.unwrap();
    let second_requests = second.state::<InspectedRequests>().expect("recording");
    request("/both", Some(200), || {});
    second.shutdown().await.unwrap();
    request("/first-only", Some(200), || {});
    assert_eq!(routes(&first.requests), ["/first-only", "/both"]);
    assert_eq!(routes(&second_requests), ["/both"]);
    first.finish().await;
}

/// 运维端口路由在 start 里登记一次；同一路径已被别的 plugin 占用时启动失败。
#[tokio::test]
async fn the_management_route_is_registered_once_and_conflicts_fail_startup() {
    let _serial = serial().await;
    let mut running = harness().boot().await.unwrap();
    let routes = running.state::<ManagementRoutes>().unwrap();
    assert_eq!(routes.seal().unwrap().1, 1);
    running.shutdown().await.unwrap();

    let taken = ManagementRoutes::default();
    let path = kxed_core::http::Router::new()
        .route("/inspect/requests", kxed_core::http::get(|| async { "" }));
    taken.merge(path).unwrap();
    let mut manager = manager(taken);
    let error = manager.boot().await.unwrap_err().to_string();
    assert!(error.contains("management routes conflict"), "{error}");
}
