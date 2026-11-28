//! 持久模式下的转发执行：执行方回送的进度由持有方经租约写入存储；推迟后再次领取转发时，执行帧不携带进度，执行方从租约核对快照中读回。

use super::{resume, runs, BackToCoordinator, Forward, ForwardFrom, Resume, COORDINATOR};
use crate::support::durable::{settings, settled, sqlite_url};
use bytes::Bytes;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_runtime::task::storage::{SqlTaskStore, SqlTaskStoreConfig};
use kxed_runtime::task::{
    RemoteExecuteError, RemoteExecuteFuture, TaskAffinity, TaskControlAdapter, TaskOutcome,
    TaskPlugin, TaskRoute, TaskRouteAdapter, TaskService,
};
use std::sync::Arc;
use std::time::Duration;

/// 执行方不领取共享存储里的记录，只接收转发来的执行。
struct ReceiverOnly;

impl TaskRouteAdapter for ReceiverOnly {
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Local
    }

    fn allows_local_execution(&self) -> bool {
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
    store: &SqlTaskStore,
    adapter: Arc<dyn TaskRouteAdapter>,
    control: Option<Arc<dyn TaskControlAdapter>>,
) -> (RunningPluginHarness, Arc<TaskService>) {
    let mut plugin = TaskPlugin::new(settings())
        .with_adapter(adapter)
        .with_storage(Arc::new(store.clone()));
    if let Some(control) = control {
        plugin = plugin.with_control_adapter(control);
    }
    let harness = PluginHarness::new().plugin(plugin).boot().await.unwrap();
    let service = harness.require_state::<TaskService>().unwrap();
    resume(&service);
    (harness, service)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_durable_forwarded_attempt_writes_progress_through_the_lease_and_reads_it_back() {
    let directory = tempfile::tempdir().unwrap();
    let store = SqlTaskStore::connect(
        &SqlTaskStoreConfig::default()
            .with_url(sqlite_url(&directory))
            .with_namespace(uuid::Uuid::new_v4().to_string()),
    )
    .await
    .unwrap();
    let control = Arc::new(BackToCoordinator::default());
    let (mut receiver, executor) =
        host(&store, Arc::new(ReceiverOnly), Some(control.clone())).await;
    let forward = Arc::new(ForwardFrom {
        executor,
        tag: COORDINATOR,
        mode: Forward::Affine,
        claims: true,
    });
    let (mut sender, coordinator) = host(&store, forward, None).await;
    assert!(control.coordinator.set((*coordinator).clone()).is_ok());

    let task = Resume {
        tag: 4,
        fail_after_snooze: false,
    };
    let handle = coordinator.submit(task).await.unwrap();
    assert_eq!(
        settled(&handle).await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(runs(4), [(0, None), (0, Some(7))]);
    sender.shutdown().await.unwrap();
    receiver.shutdown().await.unwrap();
}
