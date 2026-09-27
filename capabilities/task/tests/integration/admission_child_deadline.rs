use crate::support;

use kxed_task::{
    task, ChildKey, MapContext, MapEmitError, MapTask, NormalTask, TaskContext, TaskFuture,
    TaskOptions, TaskService, TaskSettings,
};
use std::future::Future;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use std::task::{Context, Waker};
use std::time::Duration;
use tokio::sync::Notify;

static CONTEXT: Mutex<Option<MapContext<BoundaryChild>>> = Mutex::new(None);
static CONTEXT_READY: Notify = Notify::const_new();
static CHILD_STARTED: Notify = Notify::const_new();
static CHILD_COMPLETED: Notify = Notify::const_new();
static RELEASE: Notify = Notify::const_new();
static LAST_COMPLETED: AtomicU8 = AtomicU8::new(0);

#[task(mode = "normal", output = u8, error = String, max_input = 64, max_result = 64, kind = 64_127)]
struct BoundaryChild(u8);

impl NormalTask for BoundaryChild {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u8, String>> {
        Box::pin(async move {
            if self.0 == 0 {
                CHILD_STARTED.notify_one();
                RELEASE.notified().await;
            }
            LAST_COMPLETED.store(self.0, Ordering::Relaxed);
            CHILD_COMPLETED.notify_one();
            Ok(self.0)
        })
    }
}

#[task(mode = "map", child = BoundaryChild, error = String, max_input = 64, max_result = 512, kind = 64_128)]
struct OpenMap;

impl MapTask for OpenMap {
    type Child = BoundaryChild;

    fn map(self, context: MapContext<Self::Child>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            *CONTEXT.lock().unwrap() = Some(context);
            CONTEXT_READY.notify_one();
            std::future::pending().await
        })
    }
}

#[tokio::test(start_paused = true)]
async fn an_expired_emit_cannot_add_a_child_when_payload_capacity_is_released() {
    let mut settings = TaskSettings::default();
    settings.admission_deadline = Duration::from_secs(1);
    settings.graph_child_payload_bytes = 1;
    let service = TaskService::new(settings).unwrap();
    let root = OpenMap
        .submit(&service, TaskOptions::new(512).unwrap())
        .await
        .unwrap();
    CONTEXT_READY.notified().await;
    let context = CONTEXT.lock().unwrap().take().unwrap();
    context
        .emit(ChildKey::new("held").unwrap(), BoundaryChild(0))
        .await
        .unwrap();
    CHILD_STARTED.notified().await;
    let mut candidate = Box::pin(context.emit(ChildKey::new("expired").unwrap(), BoundaryChild(1)));
    assert!(candidate
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    tokio::time::advance(Duration::from_secs(2)).await;
    RELEASE.notify_one();
    CHILD_COMPLETED.notified().await;
    support::settle().await;
    let result = candidate.await;
    let timed_out = matches!(result, Err(MapEmitError::AdmissionTimeout));
    context
        .emit(ChildKey::new("recovery").unwrap(), BoundaryChild(2))
        .await
        .unwrap();
    CHILD_COMPLETED.notified().await;
    support::settle().await;
    root.cancel().await.unwrap();
    service.shutdown().await.unwrap();
    assert!(timed_out, "expired emit accepted another child: {result:?}");
    assert_eq!(LAST_COMPLETED.load(Ordering::Relaxed), 2);
}
