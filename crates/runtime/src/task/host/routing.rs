use crate::task::{IdempotencyKey, TaskAffinity, TaskId, TaskOrigin};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// 任务执行路由目标；不暴露底层节点标识，单进程下固定为 `Local`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRoute {
    Local,
    Remote,
    /// 按 `TaskAffinity` 选出的远端目标节点；若亲和目标为本机则直接返回 `Local`。
    Affine,
}

impl TaskRoute {
    /// 判断是否需经跨进程传输发送执行请求。
    pub const fn is_remote(self) -> bool {
        matches!(self, Self::Remote | Self::Affine)
    }
}

/// 跨进程任务帧净荷上限（底层单帧上限扣除协议头预留），声明期统一按此上限校验以保证单机与集群行为一致。
pub const MAX_REMOTE_ENCODED_BYTES: usize = 64 * 1024 - 1024;

/// `RemoteExecuteReply` 封装开销（1 字节判别式加变长长度前缀），声明期从净荷上限中扣除以防满额结果编码溢出。
pub const REPLY_ENVELOPE_OVERHEAD: usize = 8;

/// 最长审计操作者的编码：`Some` 标签、type 字符串、id 的 `Some` 标签与两字节长度前缀的 id 字符串。
pub const ACTOR_ENVELOPE_OVERHEAD: usize = 1
    + (1 + kxed_core::audit::MAX_ACTOR_TYPE_BYTES)
    + 1
    + (2 + kxed_core::audit::MAX_ACTOR_ID_BYTES);

/// 远端执行请求携带的 `request_id` 上限，与 HTTP `x-request-id` 准入上限一致。
pub(crate) const MAX_REMOTE_REQUEST_ID_BYTES: usize = 128;

/// 输入必须给声明名、上下文、亲和 key、审计操作者、attempt 期限、trace 上下文、进度标记、request_id 与持久租约留下完整帧空间。
pub const REQUEST_ENVELOPE_OVERHEAD: usize = 1
    + 10
    + (2 + 256)
    + 5
    + 16
    + 5
    + 32
    + 11
    + (1 + 2 + crate::task::MAX_IDEMPOTENCY_KEY_BYTES)
    + 5
    + 3
    + crate::task::AFFINITY_ENVELOPE_OVERHEAD
    + ACTOR_ENVELOPE_OVERHEAD
    + 11
    + (1 + kxed_core::trace::TRACE_CONTEXT_LEN)
    + (1 + 2 + MAX_REMOTE_REQUEST_ID_BYTES)
    + 60;

/// `TaskSpec::MAX_ENCODED_INPUT_BYTES`（`#[task(max_input)]`）能声明的最大值。
pub const MAX_TASK_INPUT_BYTES: usize = MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD;

/// `TaskSpec::MAX_ENCODED_RESULT_BYTES`（`#[task(max_result)]`）能声明的最大值。
pub const MAX_TASK_RESULT_BYTES: usize = MAX_REMOTE_ENCODED_BYTES - REPLY_ENVELOPE_OVERHEAD;

/// 跨进程执行请求信封，携带由协调进程确定的上下文参数与编码输入，供接收端重建 `TaskCtx` 并定位同名处理器。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteExecuteRequest {
    pub kind: u64,
    pub name: String,
    pub version: u32,
    pub task_id: TaskId,
    pub attempt: u32,
    pub origin: TaskOrigin,
    pub context_deadline_unix_ms: Option<u64>,
    pub idempotency_key: Option<IdempotencyKey>,
    pub result_limit: u32,
    pub payload: Bytes,
    /// 亲和路由键，由协调端选定目标节点后随帧传递。
    pub affinity: Option<TaskAffinity>,
    /// 提交任务的操作者身份，供远端处理器设置审计上下文。
    #[serde(with = "kxed_core::audit::actor_wire")]
    pub actor: Option<kxed_core::audit::Actor>,
    /// 单次尝试的绝对截止时刻（毫秒级 Unix 时间戳），接收端取其与上下文截止时刻中的较早者作为执行时限。
    pub attempt_deadline_unix_ms: Option<u64>,
    /// 协调端 `task.run` 的追踪上下文，供接收端挂载子 span。
    pub trace: Option<[u8; kxed_core::trace::TRACE_CONTEXT_LEN]>,
    /// 显式内存模式下最近一次 `ctx.checkpoint` 保存的进度；持久化模式为 `None`（由租约快照承载）。
    pub progress: Option<Bytes>,
    /// 发起请求的 `request_id`，供远端节点在执行期恢复 `within_request` 作用域与日志/出站透传。
    #[serde(default)]
    pub request_id: Option<String>,
}

/// 远端节点在启动处理器前拒绝准入的原因；处理器确定未运行，协调端可安全回落本机或重新选路。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteRejection {
    /// 远端节点就绪、结果、并发或队列配额已满。
    Busy,
    /// 远端节点已关闭内部准入。
    Closed,
    /// 远端节点未注册对应任务键的处理器。
    NoExecutor,
    /// 声明名称、版本、模式或容量上限与接收端不一致。
    SchemaMismatch,
}

/// 跨进程执行应答信封。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RemoteExecuteReply {
    Success(Bytes),
    Business(Bytes),
    Reduce(Bytes),
    ResultTooLarge,
    Codec,
    Panic,
    Rejected(RemoteRejection),
    /// 处理器已启动但因超时或任务中止未能产出结果，不可视为未执行。
    Aborted,
    /// 处理器因接收端停机或首次核验租约失败而中断；持久任务不扣减重试次数并将记录归还存储。
    Interrupted,
    /// 接收端无法解码输入载荷，处理器未运行，按 `NotExecuted` 交由 `RetryPolicy` 处置。
    InputUnreadable,
    /// 处理器调用 `ctx.snooze_for` 后返回 `Ok`，由协调端按指定时长推迟当前尝试。
    Snoozed(Duration),
}

/// 解码远端执行应答字节，供宿主路由层按拒绝原因决定是否切换目标重试。
pub fn decode_remote_reply(bytes: &[u8]) -> Option<RemoteExecuteReply> {
    crate::task::codec::decode_bounded(bytes).ok()
}

/// 跨进程执行传输与路由层的错误分类，供协调端决定当前尝试的结算方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteExecuteError {
    /// 请求确定未送达远端处理器，可在同一尝试内回落本机执行。
    NotAttempted,
    /// 请求已发出但结局未知，交由 `RetryPolicy` 裁决。
    Indeterminate,
    /// 远端处理器发生 panic。
    Panic,
    /// 本机不具备执行资格且集群内无可达执行节点。
    NoExecutor,
    /// 亲和目标节点不可达或拒绝执行；保持亲和约束不改投其他节点，交由 `RetryPolicy` 重试。
    AffinityUnavailable,
    /// 原亲和节点已进入排空拒收且剔除该节点后重算的亲和目标落在本机，可在当前尝试内直接本机执行。
    LocalOwner,
}

pub type RemoteExecuteFuture =
    Pin<Box<dyn Future<Output = Result<Bytes, RemoteExecuteError>> + Send>>;

/// 跨进程任务执行选路与转发 SPI。
pub trait TaskRouteAdapter: Send + Sync {
    /// 计算任务执行路由：`None` 按常规负载选路，`Some` 按 HRW 亲和算法选路（目标为本机或放置视图不可用时返回 `Local`）。
    fn route(&self, affinity: Option<&TaskAffinity>) -> TaskRoute;

    /// 将编码后的执行请求发送至远端节点；指定 `affinity` 时严格投向亲和目标（目标已排空关闭时剔除重算）。
    fn execute_remote(
        &self,
        request: Bytes,
        deadline: Duration,
        affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture;

    /// 当前进程是否具备在本机执行 NormalTask 的资格；仅负责调度的节点返回 `false`。
    fn allows_local_execution(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LocalTaskAdapter;

impl TaskRouteAdapter for LocalTaskAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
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

#[derive(Clone)]
pub struct InstalledTaskAdapter {
    inner: Arc<dyn TaskRouteAdapter>,
}

impl InstalledTaskAdapter {
    pub fn new(adapter: Arc<dyn TaskRouteAdapter>) -> Self {
        Self { inner: adapter }
    }

    pub fn local() -> Self {
        Self::new(Arc::new(LocalTaskAdapter))
    }

    pub fn inner(&self) -> Arc<dyn TaskRouteAdapter> {
        self.inner.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        decode_remote_reply, LocalTaskAdapter, RemoteExecuteReply, RemoteRejection, TaskRoute,
        TaskRouteAdapter,
    };
    use crate::task::TaskAffinity;
    use bytes::Bytes;

    #[test]
    fn n1_adapter_never_exposes_a_remote_identity() {
        let affinity = TaskAffinity::new("room", &b"r-1"[..]).unwrap();
        assert_eq!(LocalTaskAdapter.route(None), TaskRoute::Local);
        assert_eq!(LocalTaskAdapter.route(Some(&affinity)), TaskRoute::Local);
    }

    fn reply() -> impl proptest::strategy::Strategy<Value = RemoteExecuteReply> {
        use proptest::prelude::*;
        let bytes = || proptest::collection::vec(any::<u8>(), 0..2048).prop_map(Bytes::from);
        let rejection = proptest::sample::select(vec![
            RemoteRejection::Busy,
            RemoteRejection::Closed,
            RemoteRejection::NoExecutor,
            RemoteRejection::SchemaMismatch,
        ]);
        prop_oneof![
            bytes().prop_map(RemoteExecuteReply::Success),
            bytes().prop_map(RemoteExecuteReply::Business),
            bytes().prop_map(RemoteExecuteReply::Reduce),
            rejection.prop_map(RemoteExecuteReply::Rejected),
            any::<u64>()
                .prop_map(|ms| RemoteExecuteReply::Snoozed(std::time::Duration::from_millis(ms))),
            proptest::sample::select(vec![
                RemoteExecuteReply::ResultTooLarge,
                RemoteExecuteReply::Codec,
                RemoteExecuteReply::Panic,
                RemoteExecuteReply::Aborted,
                RemoteExecuteReply::Interrupted,
                RemoteExecuteReply::InputUnreadable
            ]),
        ]
    }

    proptest::proptest! {
        #[test]
        fn replies_reencode_to_the_same_bytes_and_reject_trailing_bytes(reply in reply()) {
            let wire = postcard::to_stdvec(&reply).unwrap();
            let decoded = decode_remote_reply(&wire).unwrap();
            proptest::prop_assert_eq!(postcard::to_stdvec(&decoded).unwrap(), wire.clone());
            let mut extended = wire;
            extended.push(0);
            proptest::prop_assert!(decode_remote_reply(&extended).is_none());
        }

        #[test]
        fn arbitrary_reply_bytes_never_panic(wire in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096)) {
            let _ = decode_remote_reply(&wire);
        }
    }
}
