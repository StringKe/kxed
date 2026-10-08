use crate::support;

use bytes::Bytes;
use kxed_core::audit::{as_actor, Actor};
use kxed_task::{
    CronOccurrence, CronOccurrenceCursor, CronSchedule, InstanceTrigger, RemoteExecuteError,
    RemoteExecuteFuture, RemoteExecuteReply, RemoteExecuteRequest, TaskAffinity, TaskId,
    TaskOptions, TaskOrigin, TaskOutcome, TaskRoute, TaskRouteAdapter, TaskService, TaskSettings,
    TaskSpec,
};
use std::sync::Arc;
use std::time::Duration;
use support::actor::{
    admin, mapped_as, view, ActorTree, ActorView, MapScope, WhoRuns, ACTOR_TREE_VIEWS,
};

fn options() -> TaskOptions {
    TaskOptions::default().with_max_result(1_024)
}

fn both(actor: &Actor) -> TaskOutcome<(ActorView, ActorView), String> {
    TaskOutcome::Succeeded((view(actor), view(actor)))
}

/// 只转发到另一个 `TaskService`，并禁止回落本机：成功结果因此只可能来自远端执行。
struct RemoteOnly {
    dest: Arc<TaskService>,
}

impl TaskRouteAdapter for RemoteOnly {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let dest = self.dest.clone();
        Box::pin(async move {
            dest.accept_remote_execution(request)
                .await
                .map_err(|_| RemoteExecuteError::Indeterminate)
        })
    }

    fn local_execution_allowed(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn a_local_handler_runs_as_its_submitter_and_an_unscoped_submission_as_system() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();

    let scoped = as_actor(
        admin(),
        service.submit(WhoRuns, InstanceTrigger::Now, options()),
    )
    .await
    .unwrap();
    let unscoped = service
        .submit(WhoRuns, InstanceTrigger::Now, options())
        .await
        .unwrap();

    assert_eq!(scoped.result().await.unwrap().as_ref(), &both(&admin()));
    assert_eq!(
        unscoped.result().await.unwrap().as_ref(),
        &both(&Actor::system())
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn map_reduce_stages_and_children_inherit_the_submitter() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    service.register_map_reduce::<ActorTree>().unwrap();

    let handle = as_actor(
        admin(),
        service.submit(
            ActorTree::default(),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(4_096),
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![view(&admin()); ACTOR_TREE_VIEWS])
    );
    service.shutdown().await.unwrap();
}

/// Map 与 MapReduce 的 mapper 由两个 runner 分别包装作用域，MapReduce 用例覆盖不到这里。
#[tokio::test]
async fn a_map_mapper_runs_as_the_submitter() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    service.register_map::<MapScope>().unwrap();

    let handle = as_actor(
        admin(),
        service.submit(MapScope, InstanceTrigger::Now, options()),
    )
    .await
    .unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &mapped_as(&admin())
    );
    service.shutdown().await.unwrap();
}

async fn first_occurrence<T: TaskSpec>(handle: &kxed_task::CronHandle<T>) -> CronOccurrence<T> {
    for _ in 0..128 {
        let mut occurrences = handle
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap();
        if !occurrences.is_empty() {
            return occurrences.remove(0);
        }
        tokio::task::yield_now().await;
    }
    panic!("Cron schedule did not publish an occurrence");
}

#[tokio::test(start_paused = true)]
async fn a_cron_occurrence_runs_as_cron_rather_than_its_registrant() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    let every_second = CronSchedule::parse("* * * * * * *").unwrap();
    let schedule = as_actor(
        admin(),
        service.schedule_cron(WhoRuns, every_second, options()),
    )
    .await
    .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    let occurrence = first_occurrence(&schedule).await;

    assert_eq!(
        occurrence.handle().result().await.unwrap().as_ref(),
        &both(&Actor::cron())
    );
    schedule.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_remote_handler_runs_as_the_submitter_carried_by_the_frame() {
    let dest = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    dest.register_normal::<WhoRuns>().unwrap();
    let source = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(RemoteOnly { dest: dest.clone() }),
    )
    .unwrap();
    source.register_normal::<WhoRuns>().unwrap();

    let handle = as_actor(
        admin(),
        source.submit(WhoRuns, InstanceTrigger::Now, options()),
    )
    .await
    .unwrap();

    assert_eq!(handle.result().await.unwrap().as_ref(), &both(&admin()));
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

/// 升级窗口内旧 coordinator 的帧没有操作者尾字段；接收端按 `system` 执行，不沿用调用方的作用域。
#[tokio::test]
async fn a_frame_without_an_actor_runs_as_system() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    let request = RemoteExecuteRequest {
        kind: WhoRuns::KEY,
        identity: WhoRuns::IDENTITY.to_owned(),
        version: WhoRuns::VERSION,
        task_id: TaskId::from_bytes([6; 16]),
        attempt: 0,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: None,
        idempotency_key: None,
        result_limit: 1_024,
        payload: Bytes::from(postcard::to_allocvec(&WhoRuns).unwrap()),
        affinity: None,
        actor: None,
        attempt_deadline_unix_millis: None,
        trace: None,
    };
    let mut legacy = postcard::to_allocvec(&request).unwrap();
    assert_eq!(legacy.pop(), Some(0));
    assert_eq!(legacy.pop(), Some(0));

    let reply = as_actor(
        admin(),
        service.accept_remote_execution(Bytes::from(legacy)),
    )
    .await
    .unwrap();

    let RemoteExecuteReply::Success(result) =
        postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap()
    else {
        panic!("a legacy frame must still execute");
    };
    let system = view(&Actor::system());
    assert_eq!(
        postcard::from_bytes::<(ActorView, ActorView)>(&result).unwrap(),
        (system.clone(), system)
    );
    service.shutdown().await.unwrap();
}
