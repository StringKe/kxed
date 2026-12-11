//! 依赖声明、就绪、回滚（start 失败与被取消）、两轮 drain 与 shutdown：依赖方在 start 与两轮 drain 里都能查 IP 信息。

use crate::support::{fixture, ENTERPRISE};
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::client_meta::{ClientMetaPlugin, IpDatabase};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<String>>>;

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

struct Dependent {
    seen: Seen,
    outcome: Outcome,
    hanging: Option<Arc<Notify>>,
}

impl Dependent {
    fn new(seen: &Seen, outcome: Outcome) -> Self {
        Self {
            seen: seen.clone(),
            outcome,
            hanging: None,
        }
    }

    fn with_hanging_signal(mut self, hanging: Arc<Notify>) -> Self {
        self.hanging = Some(hanging);
        self
    }

    fn look(&self, database: &IpDatabase, round: &str) -> PluginResult {
        let info = database
            .lookup("74.209.24.1".parse().unwrap())
            .map_err(|error| error.to_string())?;
        let country = info.and_then(|info| info.country).unwrap_or_default();
        self.seen.lock().unwrap().push(format!("{round}:{country}"));
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<ClientMetaPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.look(&*ctx.require_state::<IpDatabase>()?, "start")?;
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => {
                if let Some(hanging) = &self.hanging {
                    hanging.notify_one();
                }
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.look(&*ctx.require_state::<IpDatabase>()?, "begin_drain")
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.look(&*ctx.require_state::<IpDatabase>()?, "drain")
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

const EVERY_ROUND: [&str; 3] = ["start:US", "begin_drain:US", "drain:US"];

#[tokio::test]
async fn a_dependent_without_the_plugin_fails_registration() {
    let seen = seen();
    let error = PluginHarness::new()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .err()
        .expect("the dependency is not registered");
    assert!(error.to_string().contains("ClientMetaPlugin"), "{error}");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn lookups_stay_usable_through_both_drain_rounds_and_shutdown_stops_the_plugin() {
    let seen = seen();
    let mut running = PluginHarness::new()
        .config_override("client_meta.ip.database", fixture(ENTERPRISE))
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .plugin(ClientMetaPlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.status::<ClientMetaPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), EVERY_ROUND);
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let seen = seen();
    let error = PluginHarness::new()
        .config_override("client_meta.ip.database", fixture(ENTERPRISE))
        .plugin(Dependent::new(&seen, Outcome::Fail))
        .plugin(ClientMetaPlugin::new())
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
        EVERY_ROUND,
        "rollback runs the shared exit path while lookups keep working"
    );
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let seen = seen();
    let config = ConfigLoader::testing()
        .with_override("client_meta.ip.database", fixture(ENTERPRISE))
        .unwrap();
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(config.load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    let hanging = Arc::new(Notify::new());
    manager
        .register(Dependent::new(&seen, Outcome::Hang).with_hanging_signal(hanging.clone()))
        .unwrap();
    manager.register(ClientMetaPlugin::new()).unwrap();
    let cancelled = tokio::time::timeout(EVENT_LIMIT, async {
        tokio::select! {
            result = manager.boot() => panic!("the hanging dependent never finishes start: {result:?}"),
            () = hanging.notified() => true,
        }
    })
    .await
    .expect("dependent should reach Hang within EVENT_LIMIT");
    assert!(cancelled);
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), EVERY_ROUND);
}
