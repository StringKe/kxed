use kxed_core::plugin::{
    Plugin, PluginFuture, PluginHealth, PluginManager, PluginResult, PluginStart, PluginTasks,
};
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
async fn work_registered_in_the_drain_window_runs_until_admission_closes() {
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
