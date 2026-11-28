use super::wire::TaskStatusReply;
use crate::task::{
    InstalledTaskAdapter, LocalCronPlacement, TaskControlAdapter, TaskControlFanout,
    TaskControlFuture, TaskControlOperation, TaskControlUnreachable, TaskId, TaskOwnerTag,
    TaskService, TaskSettings, TaskStatus,
};
use bytes::Bytes;
use futures_util::stream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "task-sqlite")]
mod exclusive;
mod queue;

const STUCK: TaskOwnerTag = TaskOwnerTag::from_bytes([1; 16]);
const OWNER: TaskOwnerTag = TaskOwnerTag::from_bytes([2; 16]);

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct StuckThenFound {
    stuck_dropped: Arc<AtomicBool>,
}

impl TaskControlAdapter for StuckThenFound {
    fn broadcast(
        &self,
        _op: TaskControlOperation,
        _wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFanout {
        let flag = DropFlag(self.stuck_dropped.clone());
        let stuck = stream::once(async move {
            let _flag = flag;
            tokio::time::sleep(deadline).await;
            (STUCK, Err(TaskControlUnreachable::Indeterminate))
        });
        let found = stream::once(async {
            let reply = TaskStatusReply::Found(TaskStatus::Running);
            (OWNER, Ok(Bytes::from(postcard::to_stdvec(&reply).unwrap())))
        });
        Box::pin(stream::select(stuck, found))
    }

    fn send_to(
        &self,
        _target: TaskOwnerTag,
        _op: TaskControlOperation,
        _wire: Bytes,
        _deadline: Duration,
    ) -> TaskControlFuture {
        Box::pin(async { Err(TaskControlUnreachable::NotDelivered) })
    }
}

#[tokio::test(start_paused = true)]
async fn lookup_returns_on_the_first_found_without_waiting_for_a_stuck_member() {
    let settings = TaskSettings {
        control_timeout: Some(Duration::from_secs(3)),
        ..TaskSettings::default()
    };
    let deadline = settings.control_timeout();
    let stuck_dropped = Arc::new(AtomicBool::new(false));
    let adapter = StuckThenFound {
        stuck_dropped: stuck_dropped.clone(),
    };
    let service = TaskService::with_adapters(
        settings,
        InstalledTaskAdapter::local().inner(),
        Arc::new(LocalCronPlacement),
        Arc::new(adapter),
    )
    .unwrap();

    let started = tokio::time::Instant::now();
    let handle = service
        .lookup_remote::<LookupProbe>(TaskId::from_bytes([7; 16]))
        .await
        .unwrap();
    assert!(started.elapsed() < deadline / 2, "{:?}", started.elapsed());
    assert_eq!(handle.id(), TaskId::from_bytes([7; 16]));
    assert!(stuck_dropped.load(Ordering::Acquire));
    service.shutdown().await.unwrap();
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct LookupProbe;

impl crate::task::TaskSpec for LookupProbe {
    type Output = ();
    type Error = String;
    const KEY: u64 = 45_211;
    const NAME: &'static str = "test.control-lookup-probe";
    const VERSION: u32 = 1;
    const MODE: crate::task::TaskMode = crate::task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 64;
}
