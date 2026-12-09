use crate::support;

use bytes::Bytes;
use kxed_core::audit::{within_actor, Actor};
use kxed_runtime::task::{
    CronOccurrence, CronOccurrenceCursor, CronSchedule, InstanceTrigger, RemoteExecuteError,
    RemoteExecuteFuture, RemoteExecuteReply, RemoteExecuteRequest, TaskAffinity, TaskId,
    TaskOrigin, TaskOutcome, TaskRoute, TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
};
use std::future::IntoFuture;
use std::sync::Arc;
use std::time::Duration;
use support::actor::{
    admin, mapped_as, view, ActorTree, ActorView, MapScope, WhoRuns, ACTOR_TREE_VIEWS,
};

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

    fn allows_local_execution(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn a_local_handler_runs_as_its_submitter_and_an_unscoped_submission_as_system() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();

    let scoped = within_actor(
        admin(),
        service.submit(WhoRuns).max_result(1_024).into_future(),
    )
    .await
    .unwrap();
    let unscoped = service.submit(WhoRuns).max_result(1_024).await.unwrap();

    assert_eq!(scoped.outcome().await.unwrap().as_ref(), &both(&admin()));
    assert_eq!(
        unscoped.outcome().await.unwrap().as_ref(),
        &both(&Actor::system())
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn map_reduce_stages_and_children_inherit_the_submitter() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    service.register_map_reduce::<ActorTree>().unwrap();

    let handle = within_actor(
        admin(),
        service
            .submit(ActorTree::default())
            .max_result(4_096)
            .into_future(),
    )
    .await
    .unwrap();

    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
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

    let handle = within_actor(
        admin(),
        service.submit(MapScope).max_result(1_024).into_future(),
    )
    .await
    .unwrap();

    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &mapped_as(&admin())
    );
    service.shutdown().await.unwrap();
}

async fn first_occurrence<T: TaskSpec>(
    handle: &kxed_runtime::task::CronHandle<T>,
) -> CronOccurrence<T> {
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
    let schedule = within_actor(admin(), service.schedule_cron(every_second, WhoRuns))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    let occurrence = first_occurrence(&schedule).await;

    assert_eq!(
        occurrence.handle().outcome().await.unwrap().as_ref(),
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

    let handle = within_actor(
        admin(),
        source.submit(WhoRuns).max_result(1_024).into_future(),
    )
    .await
    .unwrap();

    assert_eq!(handle.outcome().await.unwrap().as_ref(), &both(&admin()));
    source.shutdown().await.unwrap();
    dest.as_ref().shutdown().await.unwrap();
}

/// 帧里没有操作者时接收端按 `system` 执行，不沿用调用方的作用域。
#[tokio::test]
async fn a_frame_without_an_actor_runs_as_system() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    let request = RemoteExecuteRequest {
        kind: WhoRuns::KEY,
        name: WhoRuns::NAME.to_owned(),
        version: WhoRuns::VERSION,
        task_id: TaskId::from_bytes([6; 16]),
        attempt: 0,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_ms: None,
        idempotency_key: None,
        result_limit: 1_024,
        payload: support::payload(&WhoRuns),
        affinity: None,
        actor: None,
        attempt_deadline_unix_ms: None,
        trace: None,
        progress: None,
        request_id: None,
    };
    let frame = Bytes::from(postcard::to_allocvec(&request).unwrap());
    let reply = within_actor(admin(), service.accept_remote_execution(frame))
        .await
        .unwrap();

    let RemoteExecuteReply::Success(result) =
        postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap()
    else {
        panic!("a frame without an actor must still execute");
    };
    let system = view(&Actor::system());
    assert_eq!(
        support::read_payload::<(ActorView, ActorView)>(&result),
        (system.clone(), system)
    );
    service.shutdown().await.unwrap();
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct EchoRequestId;

impl TaskSpec for EchoRequestId {
    type Output = (Option<String>, Option<String>);
    type Error = String;
    const KEY: u64 = 46_199;
    const NAME: &'static str = "trace.echo_request_id";
    const VERSION: u32 = 1;
    const MODE: kxed_runtime::task::TaskMode = kxed_runtime::task::TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 1_024;
}

impl kxed_runtime::task::NormalTask for EchoRequestId {
    async fn run(self, ctx: &kxed_runtime::task::TaskCtx) -> Result<Self::Output, Self::Error> {
        let from_scope = kxed_core::audit::current_request_id();
        let from_app = ctx
            .as_ref()
            .request_context()
            .map(|req| req.request_id().to_owned());
        Ok((from_scope, from_app))
    }
}

#[tokio::test]
async fn local_and_remote_tasks_restore_request_id_scope_for_second_hop() {
    let local = TaskService::new(TaskSettings::default()).unwrap();
    local.register_normal::<EchoRequestId>().unwrap();

    let req_local = kxed_core::RequestContext::new(
        "req-task-local-hop",
        kxed_core::plugin::AppState::default(),
    );
    let handle = kxed_core::audit::within_request(
        req_local,
        local.submit(EchoRequestId).max_result(1_024).into_future(),
    )
    .await
    .unwrap();
    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded((
            Some("req-task-local-hop".to_owned()),
            Some("req-task-local-hop".to_owned()),
        ))
    );
    local.shutdown().await.unwrap();

    let worker = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    worker.register_normal::<EchoRequestId>().unwrap();
    let coordinator = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(RemoteOnly {
            dest: Arc::clone(&worker),
        }),
    )
    .unwrap();
    coordinator.register_normal::<EchoRequestId>().unwrap();

    let req_remote = kxed_core::RequestContext::new(
        "req-task-remote-hop",
        kxed_core::plugin::AppState::default(),
    );
    let remote_handle = kxed_core::audit::within_request(
        req_remote,
        coordinator
            .submit(EchoRequestId)
            .max_result(1_024)
            .into_future(),
    )
    .await
    .unwrap();
    assert_eq!(
        remote_handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded((
            Some("req-task-remote-hop".to_owned()),
            Some("req-task-remote-hop".to_owned()),
        ))
    );
    coordinator.shutdown().await.unwrap();
    worker.shutdown().await.unwrap();
}
