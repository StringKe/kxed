use super::*;
use crate::{
    LocalTaskControlAdapter, TaskControlFanout, TaskControlFuture, TaskControlOp, TaskOwnerTag,
};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
struct Recorder(Mutex<Vec<Bytes>>);

impl TaskControlAdapter for Recorder {
    fn notify_storage(&self, wire: Bytes) {
        self.0.lock().unwrap().push(wire);
    }

    fn broadcast(&self, op: TaskControlOp, wire: Bytes, deadline: Duration) -> TaskControlFanout {
        LocalTaskControlAdapter.broadcast(op, wire, deadline)
    }

    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOp,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFuture {
        LocalTaskControlAdapter.send_to(target, op, wire, deadline)
    }
}

#[tokio::test]
async fn notifications_batch_at_capacity_without_blocking_local_completion_or_echoing() {
    let (sender, receiver) = Signals::new();
    let mut local = sender.settled.subscribe();
    sender.admitted();
    for i in 0..MAX_STORE_CLAIM_BATCH {
        let id = TaskId::from_bytes([i as u8; 16]);
        sender.settled(id);
        assert_eq!(local.recv().await.unwrap(), id);
    }
    let recorder = Arc::new(Recorder::default());
    let stop = CancellationToken::new();
    let forwarding = tokio::spawn(forward(receiver, recorder.clone(), stop.clone()));
    tokio::time::timeout(Duration::from_secs(1), async {
        while recorder.0.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    stop.cancel();
    forwarding.await.unwrap().unwrap();
    let frames = recorder.0.lock().unwrap().clone();
    assert_eq!(frames.len(), 1);
    assert!(frames[0].len() <= MAX_NOTIFICATION_BYTES);
    let (destination, mut outbound) = Signals::new();
    let mut completed = destination.settled.subscribe();
    destination.receive(&frames[0]).unwrap();
    tokio::time::timeout(Duration::from_millis(20), destination.admitted.notified())
        .await
        .unwrap();
    for i in 0..MAX_STORE_CLAIM_BATCH - 1 {
        assert_eq!(
            completed.recv().await.unwrap(),
            TaskId::from_bytes([i as u8; 16])
        );
    }
    assert!(completed.try_recv().is_err());
    assert!(outbound.try_recv().is_err());
}

#[tokio::test]
async fn malformed_and_oversized_notifications_do_not_wake_readers() {
    let (signals, _receiver) = Signals::new();
    let mut completed = signals.settled.subscribe();
    for wire in [
        vec![255],
        vec![0; MAX_NOTIFICATION_BYTES + 1],
        postcard::to_stdvec(&Notification {
            admitted: true,
            settled: vec![TaskId::from_bytes([1; 16]); MAX_STORE_CLAIM_BATCH + 1],
        })
        .unwrap(),
    ] {
        assert_eq!(signals.receive(&wire), Err(TaskSubmitError::Serialization));
    }
    assert!(completed.try_recv().is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), signals.admitted.notified())
            .await
            .is_err()
    );
}
