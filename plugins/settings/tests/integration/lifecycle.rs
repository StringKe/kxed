//! 依赖声明、就绪、回滚（start 失败与被取消）、两轮 drain 与 shutdown：依赖方在 start 与两轮 drain 里都能读设置；
//! 回滚不改已保存的值，停机释放设置句柄，运行中的其他进程靠重读读到新值。

use crate::support::{seaorm, serving, sqlite, until_async, Billing};
use kxed_core::plugin::{
    AppState, LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult,
    PluginRun, PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, ConfigLoader, ProcessTopology};
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_settings::{AppCtxSettings, SettingsPlugin};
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

    async fn read(&self, state: AppState, round: &str) -> PluginResult {
        let (billing, version) = AppCtx::new(state)
            .settings::<Billing>()
            .await
            .map_err(|error| error.to_string())?;
        self.seen
            .lock()
            .unwrap()
            .push(format!("{round}:{}@{version}", billing.trial_days));
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require::<SettingsPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.read(ctx.app_state(), "start").await?;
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
        self.read(ctx.app_state(), "begin_drain").await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.read(ctx.app_state(), "drain").await
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

const DEFAULT_PATH: [&str; 3] = ["start:14@0", "begin_drain:14@0", "drain:14@0"];
const SAVED_PATH: [&str; 3] = ["start:30@1", "begin_drain:30@1", "drain:30@1"];

async fn boot_error(harness: PluginHarness) -> String {
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed");
        }
        Err(error) => error.to_string(),
    }
}

/// 先在一个服务进程里保存 `trial_days = 30`，版本是 1。
async fn saved(url: &str) {
    let mut running = serving(url).boot().await.unwrap();
    let billing = Billing {
        trial_days: 30,
        ..Billing::default()
    };
    assert_eq!(running.app().save_settings(&billing, 0).await.unwrap(), 1);
    running.shutdown().await.unwrap();
}

async fn stored(url: &str) -> (Billing, i64) {
    let mut running = serving(url).boot().await.unwrap();
    let stored = running.app().settings::<Billing>().await.unwrap();
    running.shutdown().await.unwrap();
    stored
}

#[tokio::test]
async fn settings_require_the_seaorm_plugin() {
    let message = boot_error(PluginHarness::new().plugin(SettingsPlugin::new())).await;
    assert!(message.contains("requires missing plugin"), "{message}");
}

/// 应用的 Migrator 没有并入设置表时，服务进程启动失败并指出要加的迁移。
#[tokio::test]
async fn a_missing_table_fails_the_serving_start_and_names_the_migration() {
    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .plugin(SeaOrmPlugin::new())
        .plugin(SettingsPlugin::new());
    let message = boot_error(harness).await;
    assert!(
        message.contains("SettingsPlugin::migrations()"),
        "{message}"
    );
}

#[tokio::test]
async fn settings_stay_readable_through_both_drain_rounds_and_shutdown_releases_them() {
    let db = sqlite();
    let seen = seen();
    let mut running = serving(&db.url)
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<SettingsPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    let stopped = running.app().clone();
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), DEFAULT_PATH);

    // 停机释放了本 plugin 的 state；保存之前就在运行的另一个服务进程靠重读读到新值。
    assert!(stopped.settings::<Billing>().await.is_err());
    let mut writer = serving(&db.url).boot().await.unwrap();
    let mut witness = serving(&db.url).boot().await.unwrap();
    let watching = witness.app().clone();
    let billing = Billing {
        trial_days: 30,
        ..Billing::default()
    };
    writer.app().save_settings(&billing, 0).await.unwrap();
    until_async("a running process to reload the settings", async || {
        watching.settings::<Billing>().await.unwrap() == (billing.clone(), 1)
    })
    .await;
    writer.shutdown().await.unwrap();
    witness.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_without_touching_saved_values() {
    let db = sqlite();
    saved(&db.url).await;
    let seen = seen();
    let harness = serving(&db.url).plugin(Dependent::new(&seen, Outcome::Fail));
    let error = harness.boot().await.err().expect("the dependent fails");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        SAVED_PATH,
        "rollback runs the shared exit path while settings stay readable"
    );
    assert_eq!(stored(&db.url).await.1, 1);
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let db = sqlite();
    saved(&db.url).await;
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
    manager.register(SettingsPlugin::new()).unwrap();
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
    assert_eq!(*seen.lock().unwrap(), SAVED_PATH);
    assert_eq!(stored(&db.url).await.1, 1);
}
