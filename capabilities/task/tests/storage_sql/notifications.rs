use super::routing::ReceiverOnly;
use super::service_support::{options, settings, settled, until, Probe, ProbeState};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_task::{
    InstanceTrigger, LocalTaskControlAdapter, TaskControlAdapter, TaskControlFanout,
    TaskControlFuture, TaskControlOp, TaskOutcome, TaskOwnerTag, TaskPlugin, TaskService,
};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

#[derive(Default)]
struct Link {
    destination: Mutex<Weak<TaskService>>,
    captured: Mutex<Vec<Bytes>>,
}

impl TaskControlAdapter for Link {
    fn notify_storage(&self, wire: Bytes) {
        self.captured.lock().unwrap().push(wire.clone());
        if let Some(destination) = self.destination.lock().unwrap().upgrade() {
            destination.accept_storage_notification(&wire).unwrap();
        }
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

async fn host(
    fixture: &DatabaseFixture,
    id: u32,
    link: Arc<Link>,
    poll: Duration,
) -> RunningPluginHarness {
    let mut settings = settings();
    settings.storage_poll_interval = poll;
    settings.storage_lease_duration = Duration::from_secs(30);
    settings.scheduling_enabled = false;
    let mut plugin = TaskPlugin::new(settings)
        .with_storage(Arc::new(fixture.store.clone()))
        .with_control_adapter(link);
    if id == 1 {
        plugin = plugin.with_adapter(Arc::new(ReceiverOnly));
    }
    let harness = PluginHarness::new()
        .state(ProbeState::new(id))
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    harness
        .require_state::<TaskService>()
        .unwrap()
        .register_normal::<Probe>()
        .unwrap();
    harness
}

#[tokio::test]
async fn storage_notifications_wake_remote_claims_and_result_readers_without_becoming_results() {
    let fixture = DatabaseFixture::new().await;
    let source_link = Arc::new(Link::default());
    let destination_link = Arc::new(Link::default());
    let poll = Duration::from_secs(5);
    let mut source = host(&fixture, 1, source_link.clone(), poll).await;
    let mut destination = host(&fixture, 2, destination_link.clone(), poll).await;
    let submitter = source.require_state::<TaskService>().unwrap();
    let executor = destination.require_state::<TaskService>().unwrap();
    *source_link.destination.lock().unwrap() = Arc::downgrade(&executor);
    *destination_link.destination.lock().unwrap() = Arc::downgrade(&submitter);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let task = submitter
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    let state = destination.require_state::<ProbeState>().unwrap();
    tokio::time::timeout(
        Duration::from_secs(1),
        until(|| !state.attempts.lock().unwrap().is_empty()),
    )
    .await
    .unwrap();
    let waiting = tokio::spawn(async move { settled(&task).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    state.gate.add_permits(1);
    let result = tokio::time::timeout(Duration::from_secs(1), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    let settled = destination_link
        .captured
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    submitter.accept_storage_notification(&settled).unwrap();
    submitter.accept_storage_notification(&settled).unwrap();
    assert_eq!(*state.attempts.lock().unwrap(), vec![0]);
    assert!(source
        .require_state::<ProbeState>()
        .unwrap()
        .attempts
        .lock()
        .unwrap()
        .is_empty());
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}

#[tokio::test]
async fn dropped_storage_notifications_fall_back_to_shared_state_polling() {
    let fixture = DatabaseFixture::new().await;
    let poll = Duration::from_millis(30);
    let mut source = host(&fixture, 1, Arc::new(Link::default()), poll).await;
    let mut destination = host(&fixture, 2, Arc::new(Link::default()), poll).await;
    let service = source.require_state::<TaskService>().unwrap();
    let task = service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}
