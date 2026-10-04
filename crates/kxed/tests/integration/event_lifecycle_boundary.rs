use kxed::plugin::{Plugin, PluginDrain, PluginFuture, PluginReady, PluginShutdown};
use kxed::{event, on, App, AppCtx, AppCtxEvents, Reject, RuntimeConfig};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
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
    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let emitted = AppCtx::new(ctx.app_state()).emit(LifecycleEvent { held: false });
            self.0
                .store(emitted == Err(Reject::Closed), Ordering::Release);
            ctx.spawn("startup-failure", async {
                Err("injected service startup failure".into())
            })
        })
    }
}

#[tokio::test]
async fn facade_does_not_deliver_an_event_from_a_startup_that_will_fail() {
    let _serial = SERIAL.lock().await;
    HANDLED.store(0, Ordering::Release);
    let rejected = Arc::new(AtomicBool::new(false));
    let startup = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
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
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    running
        .app_ctx()
        .emit(LifecycleEvent { held: false })
        .unwrap();
    running.shutdown().await.unwrap();
    assert_eq!(HANDLED.load(Ordering::Acquire), 1);
}

impl Plugin for BusinessDependency {
    fn drain<'a>(&'a mut self, _: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async {
            RELEASE.notify_one();
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0
                .store(HANDLER_RELEASED.load(Ordering::Acquire), Ordering::Release);
            DEPENDENCY_CLOSED.store(true, Ordering::Release);
            Ok(())
        })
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
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .plugin(BusinessDependency(released_before_dependency.clone()))
        .start()
        .await
        .unwrap();
    let ctx = running.app_ctx();
    ctx.emit(LifecycleEvent { held: true }).unwrap();
    tokio::time::timeout(Duration::from_secs(2), ENTERED.notified())
        .await
        .unwrap();
    running.shutdown().await.unwrap();
    assert!(released_before_dependency.load(Ordering::Acquire));
    assert!(!USED_CLOSED_DEPENDENCY.load(Ordering::Acquire));
    assert!(DEPENDENCY_CLOSED.load(Ordering::Acquire));
    assert_eq!(
        ctx.emit(LifecycleEvent { held: false }),
        Err(Reject::Closed)
    );
}
