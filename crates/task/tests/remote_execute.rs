mod support;

use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, RemoteExecuteFuture, TaskLookupError, TaskOptions, TaskOutcome, TaskRoute,
    TaskRouteAdapter, TaskService, TaskSettings, TaskSubmitError,
};
use std::sync::Arc;
use std::time::Duration;
use support::graph::{ChildBehavior, GraphChild, MapPlan};
use support::EchoTask;

struct ForwardAdapter {
    dest: Arc<TaskService>,
}

impl TaskRouteAdapter for ForwardAdapter {
    fn route(&self) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(&self, request: Bytes, _deadline: Duration) -> RemoteExecuteFuture {
        let dest = self.dest.clone();
        Box::pin(async move { dest.accept_remote_execution(request).await })
    }
}

#[tokio::test]
async fn remote_adapter_keeps_coordinator_on_the_admitter() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<EchoTask>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<EchoTask>().unwrap();
    let handle = source
        .submit(
            EchoTask(vec![9, 8, 7]),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![9, 8, 7])
    );
    assert!(matches!(
        dest.lookup::<EchoTask>(handle.id()),
        Err(TaskLookupError::NotFound)
    ));
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

struct DeadAdapter;

impl TaskRouteAdapter for DeadAdapter {
    fn route(&self) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(&self, _request: Bytes, _deadline: Duration) -> RemoteExecuteFuture {
        Box::pin(async { Err(TaskSubmitError::NoExecutor) })
    }
}

#[tokio::test]
async fn failed_remote_handoff_settles_lost() {
    let service =
        TaskService::with_adapter(TaskSettings::default(), Arc::new(DeadAdapter)).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(
            EchoTask(vec![1]),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(handle.result().await.unwrap().as_ref(), &TaskOutcome::Lost);
    service.shutdown().await.unwrap();
}

fn map_plan(value: u8) -> MapPlan {
    MapPlan {
        children: vec![("one".to_owned(), ChildBehavior::Ok(value))],
        seal: true,
        fail_mapper: false,
    }
}

#[tokio::test]
async fn remote_map_child_runs_on_destination() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<GraphChild>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(ForwardAdapter { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<GraphChild>().unwrap();
    source.register_map::<MapPlan>().unwrap();
    let handle = source
        .submit(
            map_plan(7),
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(kxed_task::MapReport {
            accepted: 1,
            succeeded: 1,
            failed: 0,
            cancelled: 0,
            deadline_exceeded: 0,
            lost: 0,
            attempts: 1,
        })
    );
    assert!(matches!(
        dest.lookup::<MapPlan>(handle.id()),
        Err(TaskLookupError::NotFound)
    ));
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

#[tokio::test]
async fn failed_remote_map_child_counts_lost() {
    let service =
        TaskService::with_adapter(TaskSettings::default(), Arc::new(DeadAdapter)).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    let handle = service
        .submit(
            map_plan(1),
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(kxed_task::TaskFailure::Children {
            report: kxed_task::MapReport {
                accepted: 1,
                succeeded: 0,
                failed: 0,
                cancelled: 0,
                deadline_exceeded: 0,
                lost: 1,
                attempts: 1,
            }
        })
    );
    service.shutdown().await.unwrap();
}
