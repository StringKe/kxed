use kxed_core::plugin::{Plugin, PluginDeclaration, PluginManager, PluginResult, PluginRun};
use kxed_core::AppCtx;
use kxed_runtime::event::{
    encode_event_frame, event, on, payload_bytes, AppCtxEventFanout, Event, EventPlugin,
    EventService, Reject,
};
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, Notify};

static SERIAL: Mutex<()> = Mutex::const_new(());
static HANDLED: AtomicUsize = AtomicUsize::new(0);
static DROPPED: AtomicBool = AtomicBool::new(false);
static ENTERED: Notify = Notify::const_new();

#[event]
struct LifecycleEvent {
    held: bool,
}

struct HandlerResource;

impl Drop for HandlerResource {
    fn drop(&mut self) {
        DROPPED.store(true, Ordering::Release);
    }
}

#[on(LifecycleEvent)]
async fn observe(event: LifecycleEvent) {
    HANDLED.fetch_add(1, Ordering::AcqRel);
    if event.held {
        let _resource = HandlerResource;
        ENTERED.notify_one();
        std::future::pending::<()>().await;
    }
}

struct EmitBeforeStartupFailure {
    rejected: Arc<AtomicBool>,
    first_poll: bool,
}

fn rejects_local_and_remote(app: &AppCtx, service: &EventService) -> bool {
    let payload = payload_bytes(&LifecycleEvent { held: false }).unwrap();
    let frame = encode_event_frame(LifecycleEvent::NAME, &payload).unwrap();
    let local = app.emit_fanout(LifecycleEvent { held: false });
    let remote = service.accept(LifecycleEvent::NAME, frame);
    local == Err(Reject::Closed) && remote == Err(Reject::Closed)
}

impl Plugin for EmitBeforeStartupFailure {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<EventPlugin>();
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let service = ctx.require_state::<EventService>()?;
        let app = AppCtx::new(ctx.app_state());
        let rejected = self.rejected.clone();
        if self.first_poll {
            return ctx.spawn("startup-probe", async move {
                rejected.store(rejects_local_and_remote(&app, &service), Ordering::Release);
                Err("injected service startup failure".into())
            });
        }
        rejected.store(rejects_local_and_remote(&app, &service), Ordering::Release);
        ctx.spawn("startup-failure", async {
            Err("injected service startup failure".into())
        })
    }
}

async fn startup_rejection(first_poll: bool) {
    let _serial = SERIAL.lock().await;
    HANDLED.store(0, Ordering::Release);
    let rejected = Arc::new(AtomicBool::new(false));
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager
        .register(EmitBeforeStartupFailure {
            rejected: rejected.clone(),
            first_poll,
        })
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let startup = manager.ready().await;
    let effects = HANDLED.load(Ordering::Acquire);
    let cleanup = manager.shutdown().await;
    fabric.shutdown().await;
    assert!(
        startup.is_err(),
        "the injected startup failure must be observed"
    );
    assert!(
        rejected.load(Ordering::Acquire) && effects == 0,
        "uncommitted startup admitted an Event; rejected={}, effects={effects}, startup={startup:?}, cleanup={cleanup:?}",
        rejected.load(Ordering::Acquire)
    );
}

#[tokio::test]
async fn direct_plugin_assembly_cannot_deliver_an_event_before_startup_commits() {
    startup_rejection(false).await;
}

#[tokio::test]
async fn service_startup_poll_cannot_deliver_local_or_remote_events() {
    startup_rejection(true).await;
}

/// 正向对照：全图 Active 提交之后，同一套 direct assembly 必须恢复正常投递，证明拒绝只在启动屏障提交之前生效，不是把 EventService 永久锁死。
#[tokio::test]
async fn committed_direct_assembly_delivers_events_after_activation() {
    let _serial = SERIAL.lock().await;
    HANDLED.store(0, Ordering::Release);
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.boot().await.unwrap();
    let emitted = AppCtx::new(manager.app_state()).emit_fanout(LifecycleEvent { held: false });
    let handled = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let count = HANDLED.load(Ordering::Acquire);
            if count > 0 {
                return count;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("subscriber must observe the emitted event once the graph is active");
    let cleanup = manager.shutdown().await;
    fabric.shutdown().await;
    assert_eq!(emitted, Ok(()));
    assert_eq!(
        handled, 1,
        "activated service must deliver exactly one event to its subscriber"
    );
    assert!(
        cleanup.is_ok(),
        "shutdown after normal delivery must not fail: {cleanup:?}"
    );
}

#[tokio::test]
async fn event_shutdown_waits_for_a_cancelled_handler_to_release_its_resources() {
    let _serial = SERIAL.lock().await;
    DROPPED.store(false, Ordering::Release);
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(100));
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::default()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();
    let service = manager.app_state().require::<EventService>().unwrap();
    let app = AppCtx::new(manager.app_state());
    app.emit_fanout(LifecycleEvent { held: true }).unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, ENTERED.notified())
        .await
        .unwrap();
    assert!(service.metrics_snapshot().in_flight_bytes > 0);
    let cleanup = manager.shutdown().await;
    let released = DROPPED.load(Ordering::Acquire);
    let bytes = service.metrics_snapshot().in_flight_bytes;
    let rejected = app.emit_fanout(LifecycleEvent { held: false });
    fabric.shutdown().await;
    assert!(cleanup.is_err(), "the handler exceeded the drain window");
    assert!(
        released,
        "shutdown returned before the handler future was dropped"
    );
    assert_eq!(bytes, 0, "shutdown retained Event payload permits");
    assert_eq!(rejected, Err(Reject::Closed));
}
