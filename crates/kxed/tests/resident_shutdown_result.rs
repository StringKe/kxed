use kxed::plugin::{Plugin, PluginFuture, PluginStart};
use kxed::{
    App, ConfigLoader, Resident, ResidentCtx, ResidentFuture, ResidentId, ResidentService,
    RuntimeConfig,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Default)]
struct Observed {
    started: Arc<Notify>,
    release: Arc<Notify>,
    dropped: Arc<AtomicBool>,
}

struct StatePlugin(Observed);

impl Plugin for StatePlugin {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(self.0.clone())?;
            Ok(())
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit;

struct DropSignal(Arc<AtomicBool>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct HeldResident(Arc<Observed>);

#[kxed::resident(
    namespace = "kxed.tests.shutdown-result",
    call = Unit,
    reply = Unit,
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
    version = 1,
)]
impl Resident for HeldResident {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async move {
            ctx.state::<Observed>()
                .map(Self)
                .map_err(|error| error.to_string())
        })
    }

    fn handle<'a>(
        &'a mut self,
        _: Unit,
        _: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, String>> {
        Box::pin(async move {
            let _guard = DropSignal(self.0.dropped.clone());
            self.0.started.notify_one();
            self.0.release.notified().await;
            Ok(Unit)
        })
    }
}

fn runtime_config() -> RuntimeConfig {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("server.public.enabled", false)
        .unwrap();
    for (key, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("residents.call_timeout", "30s"),
        ("residents.deactivate_timeout", "100ms"),
    ] {
        loader = loader.with_override(key, value).unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap()).unwrap()
}

#[tokio::test]
async fn shutdown_reports_resident_cleanup_failure_if_a_handler_still_owns_resources() {
    let observed = Observed::default();
    let running = App::new()
        .runtime_config(runtime_config())
        .plugin(StatePlugin(observed.clone()))
        .start()
        .await
        .unwrap();
    let service = running.state::<ResidentService>().unwrap();
    let context = running.app_ctx();
    let resident = service.of::<HeldResident>(ResidentId::new("held").unwrap());
    let call = tokio::spawn(async move { resident.call(Unit).await });
    tokio::time::timeout(Duration::from_secs(2), observed.started.notified())
        .await
        .unwrap();

    let shutdown = tokio::time::timeout(Duration::from_secs(16), running.shutdown())
        .await
        .unwrap();
    let released_at_return = observed.dropped.load(Ordering::Acquire);
    let active_at_return = service.active();
    let state_released_at_return = context.state::<Observed>().is_none();
    observed.release.notify_one();
    let _call = tokio::time::timeout(Duration::from_secs(2), call)
        .await
        .unwrap()
        .unwrap();
    assert!(service.wait_drained(Duration::from_secs(2)).await);
    assert!(
        state_released_at_return,
        "a drain error must not skip the remaining lifecycle cleanup"
    );

    if !released_at_return || active_at_return != 0 {
        assert!(
            shutdown.as_ref().is_err_and(|error| error.to_string().contains("resident drain")),
            "released_at_return={released_at_return}, active_at_return={active_at_return}, shutdown={shutdown:?}"
        );
    }
}
