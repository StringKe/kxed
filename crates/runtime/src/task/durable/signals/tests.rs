use super::*;
use crate::task::{
    LocalTaskControlAdapter, TaskControlFanout, TaskControlFuture, TaskControlOperation,
    TaskOwnerTag,
};
use futures_util::FutureExt;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
struct Recorder(Mutex<Vec<Bytes>>);

impl TaskControlAdapter for Recorder {
    fn notify_storage(&self, wire: Bytes) {
        self.0.lock().unwrap().push(wire);
    }

    fn broadcast(
        &self,
        op: TaskControlOperation,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFanout {
        LocalTaskControlAdapter.broadcast(op, wire, deadline)
    }

    fn send_to(
        &self,
        target: TaskOwnerTag,
        op: TaskControlOperation,
        wire: Bytes,
        deadline: Duration,
    ) -> TaskControlFuture {
        LocalTaskControlAdapter.send_to(target, op, wire, deadline)
    }
}

async fn woken(notify: &Notify) -> bool {
    tokio::time::timeout(Duration::from_millis(20), notify.notified())
        .await
        .is_ok()
}

#[tokio::test]
async fn notifications_batch_at_capacity_without_blocking_local_completion_or_echoing() {
    let (sender, receiver) = Signals::new();
    sender.admitted(TaskMode::Normal);
    for i in 0..MAX_STORE_CLAIM_BATCH {
        let id = TaskId::from_bytes([i as u8; 16]);
        let mut local = sender.subscribe(id);
        sender.settled(id);
        local.changed().await;
    }
    let recorder = Arc::new(Recorder::default());
    let stop = CancellationToken::new();
    let forwarding = tokio::spawn(forward(receiver, recorder.clone(), stop.clone()));
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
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
    let mut completed: Vec<_> = (0..MAX_STORE_CLAIM_BATCH)
        .map(|i| destination.subscribe(TaskId::from_bytes([i as u8; 16])))
        .collect();
    destination.receive(&frames[0]).unwrap();
    assert!(woken(&destination.admitted[0]).await);
    assert!(!woken(&destination.admitted[1]).await);
    for reader in &mut completed[..MAX_STORE_CLAIM_BATCH - 1] {
        reader.changed().await;
        assert!(reader.changed().now_or_never().is_none());
    }
    assert!(
        completed
            .last_mut()
            .unwrap()
            .changed()
            .now_or_never()
            .is_none()
    );
    assert!(outbound.try_recv().is_err());
}

#[tokio::test]
async fn signals_buffered_when_producers_finish_are_forwarded_before_returning() {
    let (signals, receiver) = Signals::new();
    let id = TaskId::from_bytes([5; 16]);
    signals.settled(id);
    let recorder = Arc::new(Recorder::default());
    let producers_done = CancellationToken::new();
    producers_done.cancel();
    forward(receiver, recorder.clone(), producers_done)
        .await
        .unwrap();
    let frames = recorder.0.lock().unwrap().clone();
    assert_eq!(frames.len(), 1);
    let (destination, _) = Signals::new();
    let mut completed = destination.subscribe(id);
    destination.receive(&frames[0]).unwrap();
    assert!(completed.changed().now_or_never().is_some());
}

#[tokio::test]
async fn malformed_and_oversized_notifications_do_not_wake_readers() {
    let (signals, _receiver) = Signals::new();
    let mut completed = signals.subscribe(TaskId::from_bytes([1; 16]));
    for wire in [
        vec![255],
        vec![0; MAX_NOTIFICATION_BYTES + 1],
        postcard::to_stdvec(&Notification {
            admitted: true,
            settled: vec![TaskId::from_bytes([1; 16]); MAX_STORE_CLAIM_BATCH + 1],
            lanes: 0b11,
        })
        .unwrap(),
    ] {
        assert_eq!(signals.receive(&wire), Err(TaskSubmitError::Serialization));
    }
    assert!(completed.changed().now_or_never().is_none());
    for admitted in &signals.admitted {
        assert!(!woken(admitted).await);
    }
}

#[tokio::test]
async fn admissions_wake_only_their_claim_lane_and_frames_without_lanes_wake_all() {
    let (signals, _receiver) = Signals::new();
    signals.admitted(TaskMode::MapReduce);
    assert!(woken(&signals.admitted[lane(TaskMode::MapReduce)]).await);
    assert!(!woken(&signals.admitted[lane(TaskMode::Normal)]).await);
    let graph = Notification {
        admitted: true,
        settled: Vec::new(),
        lanes: 1 << lane(TaskMode::Map),
    };
    signals
        .receive(&postcard::to_stdvec(&graph).unwrap())
        .unwrap();
    assert!(woken(&signals.admitted[lane(TaskMode::Map)]).await);
    assert!(!woken(&signals.admitted[lane(TaskMode::Normal)]).await);

    let unlaned = Notification {
        admitted: true,
        settled: vec![TaskId::from_bytes([3; 16])],
        lanes: 0,
    };
    let mut completed = signals.subscribe(TaskId::from_bytes([3; 16]));
    signals
        .receive(&postcard::to_stdvec(&unlaned).unwrap())
        .unwrap();
    completed.changed().await;
    for admitted in &signals.admitted {
        assert!(woken(admitted).await);
    }
}

#[tokio::test]
async fn relays_forward_the_lane_hint_without_waking_local_claims() {
    let (signals, mut outbound) = Signals::new();
    signals.relay(lane(TaskMode::MapReduce));
    for admitted in &signals.admitted {
        assert!(!woken(admitted).await);
    }
    let recorder = Arc::new(Recorder::default());
    let producers_done = CancellationToken::new();
    producers_done.cancel();
    assert!(matches!(outbound.try_recv(), Ok(Signal::Admitted(1))));
    signals.relay(lane(TaskMode::MapReduce));
    forward(outbound, recorder.clone(), producers_done)
        .await
        .unwrap();
    let frames = recorder.0.lock().unwrap().clone();
    assert_eq!(frames.len(), 1);
    let (destination, _) = Signals::new();
    destination.receive(&frames[0]).unwrap();
    assert!(woken(&destination.admitted[lane(TaskMode::MapReduce)]).await);
    assert!(!woken(&destination.admitted[lane(TaskMode::Normal)]).await);
}

#[tokio::test]
async fn admissions_due_later_do_not_wake_claims() {
    let (signals, mut outbound) = Signals::new();
    let now = crate::task::durable::envelope::unix_ms(std::time::SystemTime::now()).unwrap();
    signals.admitted_due(TaskMode::Normal, now + 60_000);
    assert!(!woken(&signals.admitted[lane(TaskMode::Normal)]).await);
    assert!(outbound.try_recv().is_err());
    signals.admitted_due(TaskMode::Normal, now);
    assert!(woken(&signals.admitted[lane(TaskMode::Normal)]).await);
    assert!(outbound.try_recv().is_ok());
}

#[tokio::test]
async fn completion_wakes_only_matching_readers_and_retains_in_flight_notifications() {
    let (signals, _) = Signals::new();
    let id = TaskId::from_bytes([1; 16]);
    let mut first = signals.subscribe(id);
    let mut second = signals.subscribe(id);
    let mut unrelated = signals.subscribe(TaskId::from_bytes([2; 16]));
    assert!(first.changed().now_or_never().is_none());
    signals.settled(id);
    signals.settled(id);
    first.changed().await;
    second.changed().await;
    assert!(first.changed().now_or_never().is_none());
    assert!(second.changed().now_or_never().is_none());
    assert!(unrelated.changed().now_or_never().is_none());
    drop(first);
    signals.settled(id);
    second.changed().await;
    drop(second);
    signals.settled(id);
    let mut replacement = signals.subscribe(id);
    assert!(replacement.changed().now_or_never().is_none());
    signals.settled(id);
    replacement.changed().await;
}
