use crate::{in_memory, stalled_listing};
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::{ObjectStoreCapability, ObjectStoreClient, ObjectStorePlugin};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Seen = Arc<Mutex<Vec<String>>>;

/// 依赖方在 start 写入一个对象，在两轮退出里读回，再按 `outcome` 成功、失败或挂起。
struct Dependent {
    seen: Seen,
    outcome: Outcome,
}

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

impl Dependent {
    fn new(seen: &Seen, outcome: Outcome) -> Self {
        Self {
            seen: seen.clone(),
            outcome,
        }
    }

    async fn read(&self, stores: &ObjectStoreClient, round: &str) -> PluginResult {
        let bytes = stores
            .get(&Path::from("probe/marker"))
            .await
            .map_err(|error| error.to_string())?;
        self.seen
            .lock()
            .unwrap()
            .push(format!("{round}:{}", String::from_utf8_lossy(&bytes)));
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<ObjectStoreCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let stores = ctx.require_state::<ObjectStoreClient>()?;
        stores
            .put(&Path::from("probe/marker"), "ok")
            .await
            .map_err(|error| error.to_string())?;
        self.read(&stores, "start").await?;
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => std::future::pending().await,
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.read(&*ctx.require_state::<ObjectStoreClient>()?, "begin_drain")
            .await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.read(&*ctx.require_state::<ObjectStoreClient>()?, "drain")
            .await
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

#[tokio::test]
async fn a_dependent_without_the_plugin_fails_registration() {
    let seen = seen();
    let error = PluginHarness::new()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .err()
        .expect("the capability has no provider");
    assert!(
        error.to_string().contains("ObjectStoreCapability"),
        "{error}"
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_store_stays_usable_through_both_drain_rounds_and_shutdown_stops_the_plugin() {
    let seen = seen();
    let mut running = PluginHarness::new()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .plugin(in_memory())
        .boot()
        .await
        .unwrap();
    assert!(running.status::<ObjectStorePlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(
        *seen.lock().unwrap(),
        ["start:ok", "begin_drain:ok", "drain:ok"]
    );
}

#[tokio::test]
async fn a_failed_readiness_probe_keeps_the_plugin_unready_and_rolls_back() {
    let plugin = ObjectStorePlugin::with_stores(stalled_listing(Duration::from_millis(100)));
    let error = PluginHarness::new()
        .plugin(plugin)
        .boot()
        .await
        .err()
        .expect("a stalled store never becomes ready");
    let message = error.to_string();
    assert!(
        message.contains("readiness probe failed") && message.contains("timed out"),
        "{message}"
    );
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let seen = seen();
    let error = PluginHarness::new()
        .plugin(Dependent::new(&seen, Outcome::Fail))
        .plugin(in_memory())
        .boot()
        .await
        .err()
        .expect("the dependent fails start");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        ["start:ok", "begin_drain:ok", "drain:ok"],
        "rollback runs the shared exit path while the store stays usable"
    );
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let seen = seen();
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager
        .register(Dependent::new(&seen, Outcome::Hang))
        .unwrap();
    manager.register(in_memory()).unwrap();
    let boot = tokio::time::timeout(Duration::from_millis(200), manager.boot()).await;
    assert!(boot.is_err(), "the hanging dependent never finishes start");
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(
        *seen.lock().unwrap(),
        ["start:ok", "begin_drain:ok", "drain:ok"]
    );
}
