use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, NormalTask, RemoteExecuteError, RemoteExecuteFuture, TaskAffinity,
    TaskContext, TaskFailure, TaskFuture, TaskMode, TaskOptions, TaskOutcome, TaskRoute,
    TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

static LOCAL_RUNS: AtomicUsize = AtomicUsize::new(0);

/// 本机执行计数器：这一组用例要区分「远端跑过」与「coordinator 又在本机跑了
/// 一遍」，因此 handler 必须自己记账，而不是只看最终 outcome。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct CountedTask(u8);

impl TaskSpec for CountedTask {
    type Output = u8;
    type Error = String;
    const KIND: u16 = 41_701;
    const IDENTITY: &'static str = "test.remote-counted";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 128;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for CountedTask {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<u8, String>> {
        LOCAL_RUNS.fetch_add(1, Ordering::AcqRel);
        Box::pin(async move { Ok(self.0) })
    }
}

/// 远端已经应答，但字节解不开：滚动升级期两侧 `RemoteExecuteReply` 布局分叉
/// 就是这个形状。
struct UndecodableReplyAdapter;

impl TaskRouteAdapter for UndecodableReplyAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        _request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        Box::pin(async { Ok(Bytes::from_static(b"\xff\xff not a reply")) })
    }
}

/// 本机没有 execution 资格，也没有可达的 execution peer。
struct NoExecutorAdapter;

impl TaskRouteAdapter for NoExecutorAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        _request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        Box::pin(async { Err(RemoteExecuteError::NotAttempted) })
    }

    fn local_execution_allowed(&self) -> bool {
        false
    }
}

/// 收到应答本身就证明远端 handler 已经跑过。应答解不开时结果未知，
/// coordinator 绝不能在同一 attempt 内本机重跑一次副作用。
#[tokio::test]
async fn an_undecodable_reply_never_reruns_the_handler_locally() {
    LOCAL_RUNS.store(0, Ordering::Release);
    let service =
        TaskService::with_adapter(TaskSettings::default(), Arc::new(UndecodableReplyAdapter))
            .unwrap();
    service.register_normal::<CountedTask>().unwrap();

    let handle = service
        .submit(
            CountedTask(3),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::AttemptTimeout { attempt: 0 }),
        "结果未知必须交给 RetryPolicy 收尾，不能当成远端从未尝试"
    );
    assert_eq!(
        LOCAL_RUNS.load(Ordering::Acquire),
        0,
        "远端已应答的 attempt 不得在本机重跑"
    );
    service.shutdown().await.unwrap();
}

/// scheduling-only 进程即使选不到远端也不能把自己变成 executor：
/// 落成终态 `NoExecutor`，handler 一次都不跑。
#[tokio::test]
async fn a_process_without_execution_capability_never_falls_back_to_local() {
    LOCAL_RUNS.store(0, Ordering::Release);
    let service =
        TaskService::with_adapter(TaskSettings::default(), Arc::new(NoExecutorAdapter)).unwrap();
    service.register_normal::<CountedTask>().unwrap();

    let handle = service
        .submit(
            CountedTask(5),
            InstanceTrigger::Now,
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::NoExecutor)
    );
    assert_eq!(LOCAL_RUNS.load(Ordering::Acquire), 0);
    service.shutdown().await.unwrap();
}
