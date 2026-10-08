mod fencing;
mod handoff;

use super::service_support::{options, settings, settled, until, Probe, ProbeState};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_task::{
    InstanceTrigger, RemoteExecuteError, RemoteExecuteFuture, TaskAffinity, TaskOptions,
    TaskOutcome, TaskPlugin, TaskRoute, TaskRouteAdapter, TaskService,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Forward {
    destination: Arc<TaskService>,
    wire: Mutex<Option<Bytes>>,
}

impl TaskRouteAdapter for Forward {
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Affine
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        self.wire
            .lock()
            .unwrap()
            .get_or_insert_with(|| request.clone());
        let destination = self.destination.clone();
        Box::pin(async move {
            destination
                .accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

pub(super) struct ReceiverOnly;

impl TaskRouteAdapter for ReceiverOnly {
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Local
    }
    fn local_execution_allowed(&self) -> bool {
        false
    }
    fn execute_remote(
        &self,
        _: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        Box::pin(async { Err(RemoteExecuteError::NotAttempted) })
    }
}

async fn host(
    fixture: Option<&DatabaseFixture>,
    id: u32,
    adapter: Arc<dyn TaskRouteAdapter>,
) -> RunningPluginHarness {
    let mut plugin = TaskPlugin::new(settings()).with_adapter(adapter);
    if let Some(fixture) = fixture {
        plugin = plugin.with_storage(Arc::new(fixture.store.clone()));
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

fn affine_options() -> TaskOptions {
    options().with_affinity(TaskAffinity::new("room", &b"one"[..]).unwrap())
}

#[tokio::test]
async fn sql_claims_execute_locally_without_a_second_dispatch() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = host(None, 2, Arc::new(ReceiverOnly)).await;
    let remote = destination.require_state::<TaskService>().unwrap();
    let forward = Arc::new(Forward {
        destination: remote,
        wire: Mutex::new(None),
    });
    let mut source = host(Some(&fixture), 1, forward.clone()).await;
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
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    assert!(forward.wire.lock().unwrap().is_none());
    assert!(destination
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
async fn affine_execution_uses_the_remote_host_and_cannot_replay_a_terminal_lease() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = host(Some(&fixture), 2, Arc::new(ReceiverOnly)).await;
    let remote = destination.require_state::<TaskService>().unwrap();
    let forward = Arc::new(Forward {
        destination: remote.clone(),
        wire: Mutex::new(None),
    });
    let mut source = host(Some(&fixture), 1, forward.clone()).await;
    let service = source.require_state::<TaskService>().unwrap();
    let task = service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            affine_options(),
        )
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((2, 0))
    );
    let wire = forward.wire.lock().unwrap().clone().unwrap();
    let reply = remote.accept_remote_execution(wire).await.unwrap();
    assert!(matches!(
        kxed_task::decode_remote_reply(&reply),
        Some(kxed_task::RemoteExecuteReply::Aborted)
    ));
    assert!(source
        .require_state::<ProbeState>()
        .unwrap()
        .attempts
        .lock()
        .unwrap()
        .is_empty());
    assert_eq!(
        *destination
            .require_state::<ProbeState>()
            .unwrap()
            .attempts
            .lock()
            .unwrap(),
        vec![0]
    );
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}
