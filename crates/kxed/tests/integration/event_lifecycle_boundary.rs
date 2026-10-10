use kxed::app::AppCtxAccess as _;
use kxed::error::Reject;
use kxed::event::AppCtxEvents as _;
use kxed::plugin::{Plugin, PluginResult, PluginRun, PluginStop};
use kxed::{event, on, App, AppCtx};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::{Mutex, Notify};

static SERIAL: Mutex<()> = Mutex::const_new(());
static HANDLED: AtomicUsize = AtomicUsize::new(0);
static ENTERED: Notify = Notify::const_new();
static RELEASE: Notify = Notify::const_new();
static HANDLER_RELEASED: AtomicBool = AtomicBool::new(false);
static DEPENDENCY_CLOSED: AtomicBool = AtomicBool::new(false);
static USED_CLOSED_DEPENDENCY: AtomicBool = AtomicBool::new(false);

#[event]
struct LifecycleEvent {
    held: bool,
}

struct HandlerResource;

impl Drop for HandlerResource {
    fn drop(&mut self) {
        HANDLER_RELEASED.store(true, Ordering::Release);
    }
}

#[on(LifecycleEvent)]
async fn observe(event: LifecycleEvent) {
    HANDLED.fetch_add(1, Ordering::AcqRel);
    if event.held {
        let _resource = HandlerResource;
        ENTERED.notify_one();
        RELEASE.notified().await;
        USED_CLOSED_DEPENDENCY.store(DEPENDENCY_CLOSED.load(Ordering::Acquire), Ordering::Release);
    }
}

struct EmitBeforeStartupFailure(Arc<AtomicBool>);

impl Plugin for EmitBeforeStartupFailure {
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let emitted = AppCtx::new(ctx.app_state())
            .emit(LifecycleEvent { held: false })
            .await;
        let closed = emitted.is_err_and(|error| error.reject() == Some(Reject::Closed));
        self.0.store(closed, Ordering::Release);
        ctx.spawn("startup-failure", async {
            Err("injected service startup failure".into())
        })
    }
}

#[tokio::test]
async fn facade_does_not_deliver_an_event_from_a_startup_that_will_fail() {
    let _serial = SERIAL.lock().await;
    HANDLED.store(0, Ordering::Release);
    let rejected = Arc::new(AtomicBool::new(false));
    let startup = App::new()
        .config(crate::ephemeral::config())
        .plugin(EmitBeforeStartupFailure(rejected.clone()))
        .start()
        .await;
    if let Ok(running) = startup {
        let cleanup = running.shutdown().await;
        panic!("the injected startup failure was not observed; cleanup={cleanup:?}");
    }
    assert!(rejected.load(Ordering::Acquire));
    assert_eq!(HANDLED.load(Ordering::Acquire), 0);
}

struct BusinessDependency(Arc<AtomicBool>);

#[tokio::test]
async fn an_event_accepted_just_after_app_start_is_drained_by_immediate_shutdown() {
    let _serial = SERIAL.lock().await;
    HANDLED.store(0, Ordering::Release);
    let running = App::new()
        .config(crate::ephemeral::config())
        .start()
        .await
        .unwrap();
    running
        .app()
        .emit(LifecycleEvent { held: false })
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    assert_eq!(HANDLED.load(Ordering::Acquire), 1);
}

impl Plugin for BusinessDependency {
    async fn drain(&mut self, _: PluginStop) -> PluginResult {
        RELEASE.notify_one();
        Ok(())
    }

    async fn shutdown(&mut self, _: PluginStop) -> PluginResult {
        self.0
            .store(HANDLER_RELEASED.load(Ordering::Acquire), Ordering::Release);
        DEPENDENCY_CLOSED.store(true, Ordering::Release);
        Ok(())
    }
}

#[tokio::test]
async fn facade_finishes_an_accepted_event_before_releasing_business_resources() {
    let _serial = SERIAL.lock().await;
    HANDLER_RELEASED.store(false, Ordering::Release);
    DEPENDENCY_CLOSED.store(false, Ordering::Release);
    USED_CLOSED_DEPENDENCY.store(false, Ordering::Release);
    let released_before_dependency = Arc::new(AtomicBool::new(false));
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(BusinessDependency(released_before_dependency.clone()))
        .start()
        .await
        .unwrap();
    let ctx = running.app().clone();
    ctx.emit(LifecycleEvent { held: true }).await.unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, ENTERED.notified())
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    assert!(released_before_dependency.load(Ordering::Acquire));
    assert!(!USED_CLOSED_DEPENDENCY.load(Ordering::Acquire));
    assert!(DEPENDENCY_CLOSED.load(Ordering::Acquire));
    let closed = ctx
        .emit(LifecycleEvent { held: false })
        .await
        .expect_err("emit after shutdown");
    assert_eq!(closed.reject(), Some(Reject::Closed));
}
