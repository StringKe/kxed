//! 依赖声明、就绪、回滚（start 失败与被取消）、两轮 drain 与 shutdown：依赖方在 start 与两轮 drain 里都能判定开关；
//! 重读任务属于本 plugin，停机后不再重读。

use crate::support::{declared, seaorm, serving, sqlite, until_async};
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugin_features::{Features, FeaturesPlugin};
use kxed_plugin_seaorm::SeaOrmPlugin;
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

    async fn judge(&self, features: &Features, round: &str) -> PluginResult {
        let active = features
            .is_active("launched", "user:1")
            .await
            .map_err(|error| error.to_string())?;
        self.seen.lock().unwrap().push(format!("{round}:{active}"));
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<FeaturesPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.judge(&*ctx.require_state::<Features>()?, "start")
            .await?;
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
        self.judge(&*ctx.require_state::<Features>()?, "begin_drain")
            .await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.judge(&*ctx.require_state::<Features>()?, "drain")
            .await
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

const EXIT_PATH: [&str; 3] = ["start:true", "begin_drain:true", "drain:true"];

async fn boot_error(harness: PluginHarness) -> String {
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed");
        }
        Err(error) => error.to_string(),
    }
}

#[tokio::test]
async fn features_require_the_seaorm_plugin() {
    let message = boot_error(PluginHarness::new().plugin(declared())).await;
    assert!(message.contains("requires missing plugin"), "{message}");
}

/// 应用的 Migrator 没有并入覆盖表时，服务进程启动失败并指出要加的迁移。
#[tokio::test]
async fn a_missing_table_fails_the_serving_start_and_names_the_migration() {
    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .plugin(SeaOrmPlugin::new())
        .plugin(declared());
    let message = boot_error(harness).await;
    assert!(
        message.contains("FeaturesPlugin::migrations()"),
        "{message}"
    );
}

#[tokio::test]
async fn flags_stay_readable_through_both_drain_rounds_and_shutdown_stops_the_refresh() {
    let db = sqlite();
    let seen = seen();
    let mut running = serving(&db.url)
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<FeaturesPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    let stopped = running.require_state::<Features>().unwrap();
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), EXIT_PATH);

    // 写入之前就在运行的另一个服务进程靠重读读到全局关闭：同一间隔下停机的进程不再重读，快照停在停机前。
    let mut other = serving(&db.url).boot().await.unwrap();
    let mut witness = serving(&db.url).boot().await.unwrap();
    let live = other.require_state::<Features>().unwrap();
    let watching = witness.require_state::<Features>().unwrap();
    assert!(watching.is_active("launched", "user:1").await.unwrap());
    live.disable("launched", None).await.unwrap();
    until_async("a running process to reload the override", async || {
        !watching.is_active("launched", "user:1").await.unwrap()
    })
    .await;
    assert!(stopped.is_active("launched", "user:1").await.unwrap());
    drop((live, watching));
    other.shutdown().await.unwrap();
    witness.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let db = sqlite();
    let seen = seen();
    let harness = serving(&db.url).plugin(Dependent::new(&seen, Outcome::Fail));
    let error = harness.boot().await.err().expect("the dependent fails");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        EXIT_PATH,
        "rollback runs the shared exit path while flags stay readable"
    );
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let db = sqlite();
    let seen = seen();
    let config = ConfigLoader::testing()
        .with_override("database.url", db.url.as_str())
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    let dependent = Dependent::new(&seen, Outcome::Hang);
    let entered = dependent.entered.clone();
    manager.register(seaorm()).unwrap();
    manager.register(declared()).unwrap();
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
    assert_eq!(*seen.lock().unwrap(), EXIT_PATH);
}
