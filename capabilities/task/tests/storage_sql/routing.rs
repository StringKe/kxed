use super::service_support::{options, settings, Probe, ProbeState};
use super::support::DatabaseFixture;
use bytes::Bytes;
use kxed_core::testing::PluginHarness;
use kxed_task::{
    InstanceTrigger, RemoteExecuteError, RemoteExecuteFuture, TaskAffinity, TaskOutcome,
    TaskPlugin, TaskRoute, TaskRouteAdapter, TaskService,
};
use std::sync::Arc;
use std::time::Duration;

struct Forward(Arc<TaskService>);

impl TaskRouteAdapter for Forward {
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let destination = self.0.clone();
        Box::pin(async move {
            destination
                .accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)
        })
    }
}

#[tokio::test]
async fn a_stored_task_uses_the_existing_route_adapter_and_execution_host_state() {
    let fixture = DatabaseFixture::new().await;
    let mut destination = PluginHarness::new()
        .state(ProbeState::new(2))
        .plugin(TaskPlugin::new(settings()))
        .boot()
        .await
        .unwrap();
    let remote = destination.require_state::<TaskService>().unwrap();
    remote.register_normal::<Probe>().unwrap();
    let mut source = PluginHarness::new()
        .state(ProbeState::new(1))
        .plugin(
            TaskPlugin::new(settings())
                .with_storage(Arc::new(fixture.store.clone()))
                .with_adapter(Arc::new(Forward(remote))),
        )
        .boot()
        .await
        .unwrap();
    let service = source.require_state::<TaskService>().unwrap();
    service.register_normal::<Probe>().unwrap();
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
        tokio::time::timeout(Duration::from_secs(5), task.result())
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((2, 0))
    );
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
