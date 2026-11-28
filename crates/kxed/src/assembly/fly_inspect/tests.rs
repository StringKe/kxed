//! 发布 `RequestLog` 的私有 plugin 的生命周期：只在 `InspectPlugin` 开启记录时发布、就绪、两轮停机、后续 plugin 失败、自身 start 失败或启动被取消时回滚。plugin 是 crate 私有类型，只能在 lib 里注册。

use super::FlyInspectPlugin;
use crate::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ManagementRoutes, ProcessTopology};
use kxed_livecell::fly::ops::{InspectedRequest, RequestLog};
use kxed_livecell::fly::sdui::ComponentFuture;
use kxed_livecell::fly::ResourceError;
use kxed_plugins::inspect::InspectPlugin;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<String>>>;

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

/// 依赖方在每个阶段看一次发布的 `RequestLog` 并读一页，再按 `outcome` 成功、失败或挂起。
struct Dependent {
    seen: Seen,
    outcome: Outcome,
    entered: Arc<Notify>,
}

impl Dependent {
    fn new(seen: &Seen, outcome: Outcome) -> Self {
        Self {
            seen: seen.clone(),
            outcome,
            entered: Arc::new(Notify::new()),
        }
    }

    async fn record(&self, round: &str, state: &crate::plugin::AppState) {
        let log = state.get::<Arc<dyn RequestLog>>();
        let read = match log {
            Some(log) => log
                .requests(None, 10)
                .await
                .map_or(0, |page| page.len())
                .to_string(),
            None => "none".to_owned(),
        };
        self.seen.lock().unwrap().push(format!("{round}:{read}"));
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<FlyInspectPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.record("start", &ctx.app_state()).await;
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => {
                self.entered.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("begin_drain", &ctx.app_state()).await;
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record("drain", &ctx.app_state()).await;
        Ok(())
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

const PUBLISHED: [&str; 3] = ["start:0", "begin_drain:0", "drain:0"];
const ABSENT: [&str; 3] = ["start:none", "begin_drain:none", "drain:none"];

#[tokio::test]
async fn the_log_is_published_while_recording_and_stays_through_both_drain_rounds() {
    let seen = seen();
    let mut running = PluginHarness::new()
        .config_override("inspect.enabled", true)
        .plugin(InspectPlugin::new())
        .plugin(FlyInspectPlugin)
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<FlyInspectPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), PUBLISHED);
    assert!(running.state::<Arc<dyn RequestLog>>().is_none());
}

/// 应用没注册 `InspectPlugin`，或把记录关掉时，不发布，启动照常；Fly 的应用 plugin 据此不挂请求记录页。
#[tokio::test]
async fn nothing_is_published_without_a_recording_inspect_plugin() {
    for enabled in [None, Some(false)] {
        let seen = seen();
        let mut harness = PluginHarness::new();
        if let Some(enabled) = enabled {
            harness = harness
                .config_override("inspect.enabled", enabled)
                .plugin(InspectPlugin::new());
        }
        let mut running = harness
            .plugin(FlyInspectPlugin)
            .plugin(Dependent::new(&seen, Outcome::Succeed))
            .boot()
            .await
            .unwrap();
        assert!(running.readiness().is_ready());
        running.shutdown().await.unwrap();
        assert_eq!(*seen.lock().unwrap(), ABSENT, "enabled = {enabled:?}");
    }
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let seen = seen();
    let error = PluginHarness::new()
        .config_override("inspect.enabled", true)
        .plugin(InspectPlugin::new())
        .plugin(FlyInspectPlugin)
        .plugin(Dependent::new(&seen, Outcome::Fail))
        .boot()
        .await
        .err()
        .expect("the dependent fails start");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(*seen.lock().unwrap(), PUBLISHED);
}

/// 同一个 state 已被别人发布时，这个 plugin 自己的 start 失败，已启动的 `InspectPlugin` 随之回滚。
#[tokio::test]
async fn its_own_start_failure_rolls_back_the_inspect_plugin() {
    struct Elsewhere;

    impl RequestLog for Elsewhere {
        fn requests(
            &self,
            _: Option<u64>,
            _: usize,
        ) -> ComponentFuture<'_, Result<Vec<InspectedRequest>, ResourceError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn request(
            &self,
            _: u64,
        ) -> ComponentFuture<'_, Result<Option<InspectedRequest>, ResourceError>> {
            Box::pin(async { Ok(None) })
        }
    }

    let taken: Arc<dyn RequestLog> = Arc::new(Elsewhere);
    let error = PluginHarness::new()
        .config_override("inspect.enabled", true)
        .state(taken)
        .plugin(InspectPlugin::new())
        .plugin(FlyInspectPlugin)
        .boot()
        .await
        .err()
        .expect("the state is already published");
    assert!(error.to_string().contains("RequestLog"), "{error}");
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let seen = seen();
    let dependent = Dependent::new(&seen, Outcome::Hang);
    let entered = dependent.entered.clone();
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("inspect.enabled", true)
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    let topology = ProcessTopology::default();
    manager.provide_framework_state(topology).unwrap();
    manager
        .provide_framework_state(ManagementRoutes::default())
        .unwrap();
    manager.register(InspectPlugin::new()).unwrap();
    manager.register(FlyInspectPlugin).unwrap();
    manager.register(dependent).unwrap();
    {
        let mut boot = Box::pin(manager.boot());
        tokio::select! {
            _ = &mut boot => panic!("the hanging dependent never finishes start"),
            () = entered.notified() => {}
        }
    }
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(seen.lock().unwrap()[0], "start:0");
}
