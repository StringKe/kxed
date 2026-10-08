use crate::support;

use bytes::Bytes;
use kxed_task::{
    IdempotencyKey, InstanceTrigger, RemoteExecuteError, RemoteExecuteFuture, RemoteExecuteReply,
    RemoteExecuteRequest, RetryPolicy, TaskAffinity, TaskId, TaskOptions, TaskOptionsError,
    TaskOrigin, TaskOutcome, TaskRoute, TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
    MAX_AFFINITY_KEY_BYTES, MAX_AFFINITY_NAMESPACE_BYTES,
};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{settle, EchoTask, FlakyTask, GateTask};

const NAMESPACE: &str = "kxed.room";
const ROOM: &[u8] = b"room-42";

type SeenRoute = Option<(String, Vec<u8>)>;

/// 记录每次选路收到的 affinity。断言只看 adapter 观测到的值，不读实现内部状态。
#[derive(Default)]
struct RecordingAdapter {
    seen: Mutex<Vec<SeenRoute>>,
}

impl RecordingAdapter {
    fn seen(&self) -> Vec<SeenRoute> {
        self.seen
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }
}

impl TaskRouteAdapter for RecordingAdapter {
    fn route(&self, affinity: Option<&TaskAffinity>) -> TaskRoute {
        self.seen
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(affinity.map(|value| (value.namespace().to_owned(), value.key().to_vec())));
        TaskRoute::Local
    }

    fn execute_remote(
        &self,
        _request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        Box::pin(async { Err(RemoteExecuteError::NotAttempted) })
    }
}

fn room_affinity() -> TaskAffinity {
    TaskAffinity::new(NAMESPACE, ROOM).unwrap()
}

fn expected_route() -> SeenRoute {
    Some((NAMESPACE.to_owned(), ROOM.to_vec()))
}

#[test]
fn affinity_rejects_declarations_outside_its_bounds() {
    let key = b"room-secret-4242".to_vec();
    assert_eq!(
        TaskAffinity::new("", key.clone()),
        Err(TaskOptionsError::InvalidAffinityNamespace)
    );
    assert_eq!(
        TaskAffinity::new("房间", key.clone()),
        Err(TaskOptionsError::InvalidAffinityNamespace)
    );
    assert_eq!(
        TaskAffinity::new(long_namespace(), key),
        Err(TaskOptionsError::InvalidAffinityNamespace)
    );
    assert_eq!(
        TaskAffinity::new(NAMESPACE, Vec::new()),
        Err(TaskOptionsError::EmptyAffinityKey)
    );
    assert_eq!(
        TaskAffinity::new(NAMESPACE, vec![7_u8; MAX_AFFINITY_KEY_BYTES + 1]),
        Err(TaskOptionsError::AffinityKeyTooLong)
    );
}

static EXACT_NAMESPACE: [u8; MAX_AFFINITY_NAMESPACE_BYTES] = [b'n'; MAX_AFFINITY_NAMESPACE_BYTES];

/// 上限按字节计：两字节字符拼满 256 字节仍被接纳，截断成半个字符则按 UTF-8 拒绝。
#[test]
fn affinity_accepts_exactly_its_byte_bounds_and_rejects_invalid_utf8() {
    let namespace = std::str::from_utf8(&EXACT_NAMESPACE).unwrap();
    let key = "é".repeat(MAX_AFFINITY_KEY_BYTES / 2);
    assert_eq!(key.len(), MAX_AFFINITY_KEY_BYTES);
    let affinity = TaskAffinity::new(namespace, key.clone()).unwrap();
    assert_eq!(affinity.namespace().len(), MAX_AFFINITY_NAMESPACE_BYTES);
    assert_eq!(affinity.key_str(), key);

    let mut split = key.into_bytes();
    split.pop();
    assert_eq!(
        TaskAffinity::new(NAMESPACE, split),
        Err(TaskOptionsError::AffinityKeyNotUtf8)
    );
    assert_eq!(
        TaskAffinity::new(NAMESPACE, vec![0xff_u8; MAX_AFFINITY_KEY_BYTES]),
        Err(TaskOptionsError::AffinityKeyNotUtf8)
    );
}

static LONG_NAMESPACE: [u8; MAX_AFFINITY_NAMESPACE_BYTES + 1] =
    [b'n'; MAX_AFFINITY_NAMESPACE_BYTES + 1];

fn long_namespace() -> &'static str {
    std::str::from_utf8(&LONG_NAMESPACE).unwrap()
}

/// 亲和 key 是业务实体 id：越界错误只能说明违反了哪一条边界，
/// 把 key 内容拼进消息等于在日志和跨进程错误里公开它。
#[test]
fn affinity_errors_do_not_echo_the_key() {
    let mut key = Vec::new();
    while key.len() <= MAX_AFFINITY_KEY_BYTES {
        key.extend_from_slice(b"room-secret-4242");
    }
    let error = TaskAffinity::new(NAMESPACE, key).unwrap_err();
    let message = format!("{error}");
    assert!(!message.contains("room-secret-4242"), "{message}");
}

#[tokio::test(start_paused = true)]
async fn routing_without_a_declared_affinity_still_sees_none() {
    let adapter = Arc::new(RecordingAdapter::default());
    let service = TaskService::with_adapter(TaskSettings::default(), adapter.clone()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let handle = service
        .submit(
            EchoTask(vec![1, 2, 3]),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(128),
        )
        .await
        .unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1, 2, 3])
    );
    assert_eq!(adapter.seen(), vec![None]);
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_declared_affinity_reaches_the_adapter_byte_exact() {
    let adapter = Arc::new(RecordingAdapter::default());
    let service = TaskService::with_adapter(TaskSettings::default(), adapter.clone()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let handle = service
        .submit(
            EchoTask(vec![4, 5]),
            InstanceTrigger::Now,
            TaskOptions::default()
                .with_max_result(128)
                .with_affinity(room_affinity()),
        )
        .await
        .unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![4, 5])
    );
    assert_eq!(adapter.seen(), vec![expected_route()]);
    service.shutdown().await.unwrap();
}

/// 重试换个进程执行等于把实体状态又散回集群：第二次 attempt 的选路必须带着
/// 同一个 affinity，而不是退化成无亲和。
#[tokio::test(start_paused = true)]
async fn a_retried_attempt_keeps_the_same_affinity() {
    let adapter = Arc::new(RecordingAdapter::default());
    let service = TaskService::with_adapter(TaskSettings::default(), adapter.clone()).unwrap();
    service.register_normal::<FlakyTask>().unwrap();
    let options = TaskOptions::default()
        .with_max_result(128)
        .with_retry(
            RetryPolicy::fixed(3, Duration::from_secs(1))
                .unwrap()
                .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
                .unwrap(),
        )
        .with_idempotency_key(IdempotencyKey::new("affinity-retry").unwrap())
        .with_affinity(room_affinity());

    let handle = service
        .submit(FlakyTask { fail_before: 2 }, InstanceTrigger::Now, options)
        .await
        .unwrap();
    settle().await;
    tokio::time::advance(Duration::from_millis(1_250)).await;
    settle().await;
    tokio::time::advance(Duration::from_millis(1_250)).await;

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(2)
    );
    assert_eq!(
        adapter.seen(),
        vec![expected_route(), expected_route(), expected_route()]
    );
    service.shutdown().await.unwrap();
}

#[test]
fn a_remote_request_round_trips_its_affinity() {
    let request = RemoteExecuteRequest {
        kind: EchoTask::KEY,
        identity: EchoTask::IDENTITY.to_owned(),
        version: EchoTask::VERSION,
        task_id: TaskId::from_bytes([5; 16]),
        attempt: 1,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: Some(1_700_000_000_000),
        idempotency_key: Some(IdempotencyKey::new("affinity-wire").unwrap()),
        result_limit: 128,
        payload: Bytes::from_static(b"payload"),
        affinity: Some(room_affinity()),
        actor: None,
        attempt_deadline_unix_millis: None,
        trace: None,
    };

    let wire = postcard::to_allocvec(&request).unwrap();
    let decoded: RemoteExecuteRequest = postcard::from_bytes(&wire).unwrap();

    assert_eq!(decoded.affinity.as_ref(), Some(&room_affinity()));
    assert_eq!(decoded.affinity.unwrap().key().as_ref(), ROOM);
    assert_eq!(decoded.payload.as_ref(), b"payload");
}

/// 滚动升级期旧 coordinator 发来的帧没有 affinity 尾字段；整批判成
/// `Serialization` 会让升级窗口内的远端执行全部失败。
#[tokio::test]
async fn an_inbound_frame_without_affinity_still_executes() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    let task = GateTask {
        id: 9_600,
        padding: Vec::new(),
        cooperative: false,
    };
    let legacy = LegacyRequest {
        kind: GateTask::KEY,
        identity: GateTask::IDENTITY.to_owned(),
        version: GateTask::VERSION,
        task_id: TaskId::from_bytes([6; 16]),
        attempt: 0,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: None,
        idempotency_key: None,
        result_limit: 128,
        payload: Bytes::from(postcard::to_allocvec(&task).unwrap()),
    };
    let wire = Bytes::from(postcard::to_allocvec(&legacy).unwrap());

    let executor = service.clone();
    let running = tokio::spawn(async move { executor.accept_remote_execution(wire).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    support::gate(9_600).notify_waiters();

    let reply = running.await.unwrap().unwrap();
    assert!(matches!(
        postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap(),
        RemoteExecuteReply::Success(_)
    ));
    service.as_ref().shutdown().await.unwrap();
}

/// affinity 之前的 `RemoteExecuteRequest` 布局，用来生成真实的旧帧字节。
#[derive(Serialize)]
struct LegacyRequest {
    kind: u64,
    identity: String,
    version: u32,
    task_id: TaskId,
    attempt: u32,
    origin: TaskOrigin,
    context_deadline_unix_millis: Option<u64>,
    idempotency_key: Option<IdempotencyKey>,
    result_limit: u32,
    payload: Bytes,
}
