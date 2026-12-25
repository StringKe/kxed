use kxed_core::http::Router;
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::openapi::OpenApiPlugin;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<&'static str>>>;

/// 排在 `OpenApiPlugin` 之后启动，按 `outcome` 成功、失败或挂起，并记下自己经过的 hook。
struct Later {
    seen: Seen,
    outcome: Outcome,
    entered: Arc<Notify>,
}

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

impl Plugin for Later {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.after::<OpenApiPlugin>();
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        self.seen.lock().unwrap().push("start");
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("later startup failed")),
            Outcome::Hang => {
                self.entered.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, _ctx: PluginStop) -> PluginResult {
        self.seen.lock().unwrap().push("begin_drain");
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        self.seen.lock().unwrap().push("drain");
        Ok(())
    }
}

fn later(outcome: Outcome) -> (Seen, Later) {
    let seen = Seen::default();
    let plugin = Later {
        seen: seen.clone(),
        outcome,
        entered: Arc::new(Notify::new()),
    };
    (seen, plugin)
}

#[tokio::test]
async fn the_plugin_is_ready_without_route_docs_and_both_drain_rounds_reach_shutdown() {
    let (seen, plugin) = later(Outcome::Succeed);
    let mut running = PluginHarness::new()
        .plugin(OpenApiPlugin::new())
        .plugin(plugin)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    assert!(running.status::<OpenApiPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let (seen, plugin) = later(Outcome::Fail);
    let error = PluginHarness::new()
        .plugin(OpenApiPlugin::new())
        .plugin(plugin)
        .boot()
        .await
        .err()
        .expect("the later plugin fails start");
    assert!(
        error.to_string().contains("later startup failed"),
        "{error}"
    );
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let (seen, plugin) = later(Outcome::Hang);
    let entered = plugin.entered.clone();
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing().load().unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(OpenApiPlugin::new()).unwrap();
    manager.register(plugin).unwrap();
    {
        // OpenApiPlugin 已启动、后一个 plugin 挂在 start 里时丢弃 boot，等同进程在启动中途被取消。
        let mut boot = Box::pin(manager.boot());
        tokio::select! {
            _ = &mut boot => panic!("the hanging plugin never finishes start"),
            () = entered.notified() => {}
        }
    }
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert!(!manager.readiness().is_ready());
    let statuses = manager.readiness().statuses();
    let openapi = statuses
        .iter()
        .find(|status| status.plugin.ends_with("OpenApiPlugin"))
        .expect("OpenApiPlugin has a health entry");
    assert!(!openapi.ready && openapi.failure_count == 0, "{openapi:?}");
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
}
