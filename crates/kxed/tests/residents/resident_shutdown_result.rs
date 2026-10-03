use kxed::plugin::{Plugin, PluginFuture, PluginStart};
use kxed::{
    App, ConfigLoader, DeactivateReason, Resident, ResidentCtx, ResidentFuture, ResidentId,
    ResidentService, RuntimeConfig,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// 长于 `deactivate_timeout` 加 drain grace，短于 `call_timeout`。
const SLOW_HANDLE: Duration = Duration::from_millis(2_500);

#[derive(Clone, Default)]
struct Observed {
    started: Arc<Notify>,
    release: Arc<Notify>,
    dropped: Arc<AtomicBool>,
    deactivated: Arc<Mutex<Option<DeactivateReason>>>,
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
                .ok_or_else(|| "Observed state was not provided".to_owned())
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

struct SlowResident(Arc<Observed>);

#[kxed::resident(
    namespace = "kxed.tests.shutdown-slow-handle",
    call = Unit,
    reply = Unit,
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
    version = 1,
)]
impl Resident for SlowResident {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async move {
            ctx.state::<Observed>()
                .map(Self)
                .ok_or_else(|| "Observed state was not provided".to_owned())
        })
    }

    fn handle<'a>(
        &'a mut self,
        _: Unit,
        _: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, String>> {
        Box::pin(async move {
            self.0.started.notify_one();
            tokio::time::sleep(SLOW_HANDLE).await;
            Ok(Unit)
        })
    }

    fn deactivate<'a>(&'a mut self, reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async move {
            *self.0.deactivated.lock().unwrap() = Some(reason);
        })
    }
}

fn runtime_config(call_timeout: &str) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("server.public.enabled", false)
        .unwrap();
    for (key, value) in [
        ("server.http.bind", "127.0.0.1:0"),
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("residents.call_timeout", call_timeout),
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
        .runtime_config(runtime_config("30s"))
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

/// drain 开始时正在执行的 handle 在 `call_timeout` 内结束，实体必须随后走完
/// `deactivate`，而不是在收尾预算耗尽后被 abort、状态不落盘。
#[tokio::test]
async fn drain_lets_an_in_flight_handle_finish_and_deactivate() {
    let observed = Observed::default();
    let running = App::new()
        .runtime_config(runtime_config("5s"))
        .plugin(StatePlugin(observed.clone()))
        .start()
        .await
        .unwrap();
    let service = running.state::<ResidentService>().unwrap();
    let resident = service.of::<SlowResident>(ResidentId::new("slow").unwrap());
    let call = tokio::spawn(async move { resident.call(Unit).await });
    tokio::time::timeout(Duration::from_secs(2), observed.started.notified())
        .await
        .unwrap();

    tokio::time::timeout(Duration::from_secs(16), running.shutdown())
        .await
        .unwrap()
        .expect("drain covers the in-flight handle");

    assert_eq!(
        *observed.deactivated.lock().unwrap(),
        Some(DeactivateReason::Shutdown)
    );
    assert_eq!(service.active(), 0);
    assert!(
        call.await.unwrap().is_ok(),
        "the in-flight call gets its reply"
    );
}
