use kxed_core::plugin::{
    Plugin, PluginDrain, PluginFuture, PluginHealth, PluginManager, PluginResult, PluginStart,
    PluginTasks,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Worker;

impl Plugin for Worker {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(ctx.tasks()?)?;
            ctx.provide(ctx.health())?;
            Ok(())
        })
    }
}

async fn runs_work(tasks: &PluginTasks) -> bool {
    let (done, finished) = tokio::sync::oneshot::channel();
    let spawned = tasks.spawn("probe", async move {
        let _ = done.send(());
        PluginResult::Ok(())
    });
    spawned.is_ok()
        && tokio::time::timeout(Duration::from_secs(1), finished)
            .await
            .is_ok()
}

async fn runs_blocking(tasks: &PluginTasks) -> bool {
    match tasks.spawn_blocking("probe-blocking", || 7) {
        Ok(work) => matches!(
            tokio::time::timeout(Duration::from_secs(1), work).await,
            Ok(Ok(7))
        ),
        Err(_) => false,
    }
}

#[tokio::test]
async fn work_admission_survives_readiness_changes_until_the_plugin_fails() {
    let mut manager = PluginManager::new();
    manager.register(Worker).unwrap();
    manager.boot().await.unwrap();
    let tasks = manager.app_state().require::<PluginTasks>().unwrap();
    let health = manager.app_state().require::<PluginHealth>().unwrap();

    health.not_ready_soft("dependency probe failed once");
    assert!(manager.readiness().is_ready());
    assert!(runs_work(&tasks).await);
    assert!(runs_blocking(&tasks).await);

    health.not_ready("dependency is down");
    assert!(!manager.readiness().is_ready());
    assert!(runs_work(&tasks).await);
    assert!(runs_blocking(&tasks).await);

    health.ready();
    assert!(manager.readiness().is_ready());
    health.fail("plugin cannot continue");
    assert!(!runs_work(&tasks).await);
    assert!(!runs_blocking(&tasks).await);
    let _ = manager.shutdown().await;
}

#[tokio::test]
async fn work_registered_after_shutdown_begins_runs_until_the_plugin_drains() {
    let mut manager = PluginManager::new();
    manager.register(Worker).unwrap();
    manager.boot().await.unwrap();
    let tasks = manager.app_state().require::<PluginTasks>().unwrap();

    manager.begin_shutdown();
    assert!(runs_work(&tasks).await);
    assert!(runs_blocking(&tasks).await);
    manager.shutdown().await.unwrap();
    assert!(!runs_work(&tasks).await);
    assert!(!runs_blocking(&tasks).await);
}

type Admissions = Arc<Mutex<Vec<(&'static str, Result<(), String>)>>>;

/// 在自己的 begin_drain 与 drain 里各登记一次 work，记下准入结果。
#[derive(Default)]
struct DrainingWorker {
    tasks: Option<PluginTasks>,
    seen: Admissions,
}

impl DrainingWorker {
    fn try_spawn(&self, phase: &'static str) {
        let tasks = self.tasks.as_ref().unwrap();
        let work = tasks.spawn("probe", async { PluginResult::Ok(()) });
        let blocking = tasks.spawn_blocking("probe-blocking", || ());
        let result = match (work, blocking) {
            (Ok(_), Ok(_)) => Ok(()),
            (Err(error), _) | (_, Err(error)) => Err(error.to_string()),
        };
        self.seen.lock().unwrap().push((phase, result));
    }
}

impl Plugin for DrainingWorker {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            self.tasks = Some(ctx.tasks()?);
            Ok(())
        })
    }

    fn begin_drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        self.try_spawn("begin_drain");
        Box::pin(async { Ok(()) })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        self.try_spawn("drain");
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn work_is_rejected_once_the_plugin_enters_its_own_drain() {
    let worker = DrainingWorker::default();
    let seen = worker.seen.clone();
    let mut manager = PluginManager::new();
    manager.register(worker).unwrap();
    manager.boot().await.unwrap();
    manager.shutdown().await.unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(seen[0], ("begin_drain", Ok(())));
    assert_eq!(seen[1].0, "drain");
    let rejected = seen[1].1.as_ref().unwrap_err();
    assert!(
        rejected.contains("is no longer accepting managed tasks"),
        "{rejected}"
    );
}
