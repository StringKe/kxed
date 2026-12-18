use super::read_state;
use crate::support::{declared, seaorm, serving, sqlite, start_error};
use kxed_core::plugin::{
    AppState, LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult,
    PluginRun, PluginStop,
};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::settings::SettingsPlugin;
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
        let value = read_state(state).await?;
        self.seen.lock().unwrap().push(format!("{round}:{value}"));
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

pub async fn assert_requires_seaorm() {
    let message = start_error(PluginHarness::new().plugin(declared()))
        .await
        .to_string();
    assert!(message.contains("requires missing plugin"), "{message}");
}

pub async fn assert_missing_table() {
    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .plugin(SeaOrmPlugin::new())
        .plugin(declared());
    let message = start_error(harness).await.to_string();
    assert!(
        message.contains("SettingsPlugin::migrations()"),
        "{message}"
    );
}

pub async fn shutdown_with_snapshot<T>(
    url: &str,
    expected: [&str; 3],
    snapshot: impl FnOnce(&RunningPluginHarness) -> T,
) -> T {
    let seen = Seen::default();
    let mut running = serving(url)
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<SettingsPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    let stopped = snapshot(&running);
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), expected);
    stopped
}

pub async fn assert_start_rollback(url: &str, expected: [&str; 3], reason: &str) {
    let seen = Seen::default();
    let harness = serving(url).plugin(Dependent::new(&seen, Outcome::Fail));
    let error = harness.boot().await.err().expect("the dependent fails");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(*seen.lock().unwrap(), expected, "{reason}");
}

pub async fn assert_cancelled_boot(url: &str, expected: [&str; 3]) {
    let seen = Seen::default();
    let config = ConfigLoader::testing()
        .with_override("database.url", url)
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
    assert_eq!(*seen.lock().unwrap(), expected);
}
