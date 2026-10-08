use super::routing::ReceiverOnly;
use super::service_support::{options, settings, settled, until, Probe, ProbeState, EVENT_LIMIT};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::testing::{geometric_midpoint, PluginHarness, RunningPluginHarness};
use kxed_task::{
    InstanceTrigger, LocalTaskControlAdapter, TaskControlAdapter, TaskControlFanout,
    TaskControlFuture, TaskControlOp, TaskOutcome, TaskOwnerTag, TaskPlugin, TaskService,
    TaskSettings,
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

/// 提示唤醒的工作在一个控制期限内完成，存储轮询要等满 `poll`；上界取两者的几何中点。
fn woken(poll: Duration) -> Duration {
    geometric_midpoint(settings().control_deadline(), poll)
}

fn host_settings(poll: Duration) -> TaskSettings {
    let mut settings = settings();
    settings.storage_poll_interval = Some(poll);
    settings.storage_lease_duration = Duration::from_secs(30);
    settings.scheduling_enabled = false;
    settings
}

async fn host(
    fixture: &DatabaseFixture,
    id: u32,
    link: Arc<Link>,
    poll: Duration,
) -> RunningPluginHarness {
    host_with(fixture, id, link, host_settings(poll)).await
}

async fn host_with(
    fixture: &DatabaseFixture,
    id: u32,
    link: Arc<Link>,
    settings: TaskSettings,
) -> RunningPluginHarness {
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
        woken(poll),
        until(|| !state.attempts.lock().unwrap().is_empty()),
    )
    .await
    .unwrap();
    let waiting = tokio::spawn(async move { settled(&task).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    state.gate.add_permits(1);
    let result = tokio::time::timeout(woken(poll), waiting)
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

/// 一条接纳提示只唤醒一个进程；它领满一批后把提示接力给下一个进程，积压不必等存储轮询才被第三个进程领到。
#[tokio::test]
async fn full_claims_relay_the_admission_hint_to_the_next_process() {
    let fixture = DatabaseFixture::new().await;
    let poll = Duration::from_secs(5);
    let links: Vec<Arc<Link>> = (0..3).map(|_| Arc::new(Link::default())).collect();
    let mut hosts = Vec::new();
    for (id, link) in (1..).zip(&links) {
        hosts.push(relay_host(&fixture, id, link.clone(), poll).await);
    }
    let services: Vec<_> = hosts
        .iter()
        .map(|host| host.require_state::<TaskService>().unwrap())
        .collect();
    for _ in 0..3 * RELAY_CONCURRENCY {
        let probe = Probe {
            wait: true,
            failures: 0,
        };
        services[0]
            .submit(probe, InstanceTrigger::Now, options())
            .await
            .unwrap();
    }
    let hint = links[0].captured.lock().unwrap().last().unwrap().clone();
    *links[1].destination.lock().unwrap() = Arc::downgrade(&services[2]);
    *links[2].destination.lock().unwrap() = Arc::downgrade(&services[1]);
    services[1].accept_storage_notification(&hint).unwrap();
    let states: Vec<_> = hosts
        .iter()
        .map(|host| host.require_state::<ProbeState>().unwrap())
        .collect();
    tokio::time::timeout(
        woken(poll),
        until(|| !states[2].attempts.lock().unwrap().is_empty()),
    )
    .await
    .expect("the relayed hint wakes the third process before its storage poll");
    assert_eq!(states[1].attempts.lock().unwrap().len(), RELAY_CONCURRENCY);
    for state in &states {
        state.gate.add_permits(3 * RELAY_CONCURRENCY);
    }
    for mut host in hosts {
        host.shutdown().await.unwrap();
    }
}

const RELAY_CONCURRENCY: usize = 4;

async fn relay_host(
    fixture: &DatabaseFixture,
    id: u32,
    link: Arc<Link>,
    poll: Duration,
) -> RunningPluginHarness {
    let mut settings = host_settings(poll);
    settings.running_concurrency = RELAY_CONCURRENCY;
    settings.graph_per_root_in_flight = RELAY_CONCURRENCY;
    host_with(fixture, id, link, settings).await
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
    let result = tokio::time::timeout(EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded((2, 0)));
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}
