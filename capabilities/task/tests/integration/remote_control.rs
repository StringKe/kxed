use crate::support;

use kxed_task::{
    CancelOutcome, InstanceTrigger, NormalTask, ResultReadError, TaskContext, TaskControlError,
    TaskControlOp, TaskFuture, TaskId, TaskLookupError, TaskMode, TaskOutcome, TaskOwnerTag,
    TaskService, TaskSettings, TaskSpec, TaskStatus, TaskStatusError,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::adapters::{peer, Follower, INDETERMINATE, NOT_DELIVERED, REACHABLE};
use support::{options, wait_for, EchoTask, GateTask, PanicTask};

const OWNER: TaskOwnerTag = TaskOwnerTag::from_bytes([1; 16]);
const SPARE: TaskOwnerTag = TaskOwnerTag::from_bytes([2; 16]);

fn blocked(id: u64) -> GateTask {
    GateTask {
        id,
        padding: Vec::new(),
        cooperative: false,
    }
}

#[tokio::test]
async fn a_non_coordinator_reads_status_result_and_cancel_through_the_same_api() {
    let owner = TaskService::new(TaskSettings::default()).unwrap();
    owner.register_normal::<GateTask>().unwrap();
    let local = owner
        .submit(blocked(9_101), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&local, TaskStatus::Running).await;
    let follower = Follower::new(vec![peer(OWNER, &owner)]);

    let remote = follower.lookup::<GateTask>(local.id()).await.unwrap();
    assert_eq!(remote.id(), local.id());
    assert_eq!(remote.status().await.unwrap(), TaskStatus::Running);
    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(
        local.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    // cancel 幂等：重发只是再读一次同一个终态，不产生第二次取消。
    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(
        remote.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );

    follower.service.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn remote_result_long_polls_until_terminal_without_busy_looping() {
    let owner = TaskService::new(TaskSettings::default()).unwrap();
    owner.register_normal::<DelayTask>().unwrap();
    let local = owner
        .submit(
            DelayTask { millis: 200 },
            InstanceTrigger::Now,
            options(128),
        )
        .await
        .unwrap();
    let follower = Follower::new(vec![peer(OWNER, &owner)]);

    let remote = follower.lookup::<DelayTask>(local.id()).await.unwrap();
    assert_eq!(
        remote.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(200)
    );
    // owner 侧挂在 entry 的变更通知上等到终态，调用方不靠轮询逼近结果。
    let asks = follower.counts.get(TaskControlOp::Result);
    assert!(asks <= 2, "{asks} result asks");

    follower.service.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn lookup_distinguishes_not_found_from_owner_unavailable() {
    let owner = TaskService::new(TaskSettings::default()).unwrap();
    owner.register_normal::<GateTask>().unwrap();
    let follower = Follower::new(vec![peer(OWNER, &owner)]);
    let absent = TaskId::from_bytes([9; 16]);

    let missing = follower.lookup::<GateTask>(absent).await.unwrap_err();
    assert_eq!(missing, TaskLookupError::NotFound);
    follower.reach(INDETERMINATE);
    let unreachable = follower.lookup::<GateTask>(absent).await.unwrap_err();
    assert_eq!(unreachable, TaskLookupError::OwnerUnavailable);

    follower.reach(REACHABLE);
    let local = owner
        .submit(blocked(9_102), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&local, TaskStatus::Running).await;
    let remote = follower.lookup::<GateTask>(local.id()).await.unwrap();
    follower.reach(INDETERMINATE);

    let status = remote.status().await.unwrap_err();
    assert_eq!(status, TaskStatusError::OwnerUnavailable);
    let result = remote.result().await.unwrap_err();
    assert_eq!(result, ResultReadError::OwnerUnavailable);
    let cancel = remote.cancel().await.unwrap_err();
    assert_eq!(cancel, TaskControlError::OwnerUnavailable);
    // 三次失败都没有伪造结局，也没有在别的进程上重放这次控制请求。
    assert_eq!(local.status().await.unwrap(), TaskStatus::Running);

    follower.reach(REACHABLE);
    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    follower.service.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn lookup_rejects_type_and_schema_mismatch_across_processes() {
    let owner = TaskService::new(TaskSettings::default()).unwrap();
    owner.register_normal::<EchoTask>().unwrap();
    owner.register_normal::<SchemaV1>().unwrap();
    let echo = owner
        .submit(EchoTask(vec![4]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    let versioned = owner
        .submit(SchemaV1, InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    let follower = Follower::new(vec![peer(OWNER, &owner)]);

    let wrong_type = follower.lookup::<PanicTask>(echo.id()).await.unwrap_err();
    assert_eq!(
        wrong_type,
        TaskLookupError::TypeMismatch {
            expected_kind: PanicTask::KIND,
            actual_kind: EchoTask::KIND,
        }
    );
    let id = versioned.id();
    let wrong_version = follower.lookup::<SchemaV2>(id).await.unwrap_err();
    assert_eq!(
        wrong_version,
        TaskLookupError::SchemaMismatch {
            expected_identity: SchemaV2::IDENTITY,
            expected_version: 2,
            actual_identity: SchemaV1::IDENTITY.to_owned(),
            actual_version: 1,
        }
    );

    follower.service.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn remote_reads_report_not_found_once_owner_retention_clears_the_record() {
    let mut settings = TaskSettings::default();
    settings.result_ttl = Duration::from_millis(80);
    let owner = TaskService::new(settings).unwrap();
    owner.register_normal::<EchoTask>().unwrap();
    let local = owner
        .submit(EchoTask(vec![5]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    assert!(local.result().await.is_ok());
    let follower = Follower::new(vec![peer(OWNER, &owner)]);
    let id = local.id();
    let remote = follower.lookup::<EchoTask>(id).await.unwrap();
    let spare = follower.lookup::<EchoTask>(id).await.unwrap();
    let first = remote.result().await.unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    while follower.lookup::<EchoTask>(id).await.is_ok() {
        assert!(Instant::now() < deadline, "owner retention never cleared");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // 台账清空之后没读过结果的 handle 只能报「查无记录」；owner 自己的 handle
    // 仍握着那条记录，所以报「结果过期」。两者不是同一个结局。
    assert_eq!(spare.result().await, Err(ResultReadError::NotFound));
    assert_eq!(local.result().await, Err(ResultReadError::ResultExpired));
    assert_eq!(remote.status().await, Err(TaskStatusError::NotFound));
    // 已经交出去的终态归调用方：多个 waiter 共享同一个 `Arc`，对端清理不反悔。
    assert!(Arc::ptr_eq(&first, &remote.result().await.unwrap()));

    follower.service.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_bounded_fanout_asks_each_member_once() {
    let owner = TaskService::new(TaskSettings::default()).unwrap();
    owner.register_normal::<GateTask>().unwrap();
    let bystander = TaskService::new(TaskSettings::default()).unwrap();
    let local = owner
        .submit(blocked(9_103), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&local, TaskStatus::Running).await;
    let peers = vec![peer(OWNER, &owner), peer(SPARE, &bystander)];
    let follower = Follower::new(peers);

    let remote = follower.lookup::<GateTask>(local.id()).await.unwrap();
    assert_eq!(follower.counts.get(TaskControlOp::Status), 2);
    // owner 已经解析出来，后续控制请求只打单目标，不再扇出。
    assert_eq!(remote.status().await.unwrap(), TaskStatus::Running);
    assert_eq!(follower.counts.get(TaskControlOp::Status), 3);

    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    follower.service.shutdown().await.unwrap();
    bystander.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_task_outliving_the_control_deadline_still_returns_its_outcome() {
    let owner = TaskService::new(TaskSettings::default()).unwrap();
    owner.register_normal::<DelayTask>().unwrap();
    let local = owner
        .submit(
            DelayTask { millis: 900 },
            InstanceTrigger::Now,
            options(128),
        )
        .await
        .unwrap();
    let mut settings = TaskSettings::default();
    settings.control_deadline = Duration::from_millis(300);
    let follower = Follower::with_settings(settings, vec![peer(OWNER, &owner)]);

    let remote = follower.lookup::<DelayTask>(local.id()).await.unwrap();
    assert_eq!(
        remote.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(900)
    );
    // owner 的等待预算短于调用方期限，每一轮 `Pending` 都赶在期限前回到调用方，
    // 几轮之后拿到真实结局，而不是把「还没结束」读成 owner 不可达。
    let asks = follower.counts.get(TaskControlOp::Result);
    assert!((3..=6).contains(&asks), "{asks} result asks");

    follower.service.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_undelivered_control_request_never_becomes_a_task_outcome() {
    let owner = TaskService::new(TaskSettings::default()).unwrap();
    owner.register_normal::<GateTask>().unwrap();
    let local = owner
        .submit(blocked(9_104), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    wait_for(&local, TaskStatus::Running).await;
    let follower = Follower::new(vec![peer(OWNER, &owner)]);
    let remote = follower.lookup::<GateTask>(local.id()).await.unwrap();
    let id = local.id();

    follower.reach(NOT_DELIVERED);
    // 一帧都没发出去，同样只能报 owner 不可达：没投递不等于记录不存在。
    assert_eq!(
        remote.status().await,
        Err(TaskStatusError::OwnerUnavailable)
    );
    let result = remote.result().await.unwrap_err();
    assert_eq!(result, ResultReadError::OwnerUnavailable);
    let cancel = remote.cancel().await.unwrap_err();
    assert_eq!(cancel, TaskControlError::OwnerUnavailable);
    let lookup = follower.lookup::<GateTask>(id).await.unwrap_err();
    assert_eq!(lookup, TaskLookupError::OwnerUnavailable);
    assert_eq!(local.status().await.unwrap(), TaskStatus::Running);

    follower.reach(REACHABLE);
    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    follower.service.shutdown().await.unwrap();
    owner.shutdown().await.unwrap();
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DelayTask {
    millis: u64,
}

impl TaskSpec for DelayTask {
    type Output = u64;
    type Error = String;

    const KIND: u16 = 41_501;
    const IDENTITY: &'static str = "test.remote-delay";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for DelayTask {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(self.millis)).await;
            Ok(self.millis)
        })
    }
}

/// 同一个 kind 与 identity 上的两个 VERSION：owner 只登记 V1，非 coordinator
/// 进程按 V2 查找必须被拒，而不是把 V1 的字节按 V2 解码。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SchemaV1;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SchemaV2;

impl TaskSpec for SchemaV1 {
    type Output = u8;
    type Error = String;

    const KIND: u16 = 41_502;
    const IDENTITY: &'static str = "test.remote-schema";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for SchemaV1 {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<u8, String>> {
        Box::pin(async move { Ok(1) })
    }
}

impl TaskSpec for SchemaV2 {
    type Output = u8;
    type Error = String;

    const KIND: u16 = 41_502;
    const IDENTITY: &'static str = "test.remote-schema";
    const VERSION: u32 = 2;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}
