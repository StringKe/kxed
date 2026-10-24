use crate::{IdempotencyKey, TaskAffinity, TaskId, TaskOrigin};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// N=1 只返回本机 route；Remote 与 Affine 都不携带 NodeId，避免业务 API 选择执行面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRoute {
    Local,
    Remote,
    /// 按 `TaskAffinity` 算出的进程执行。adapter 已判定该进程不是本机；
    /// 是本机时 adapter 直接返回 `Local`。
    Affine,
}

impl TaskRoute {
    /// Remote 与 Affine 走同一条跨进程发送路径，只有目标的选法不同。
    pub const fn is_remote(self) -> bool {
        matches!(self, Self::Remote | Self::Affine)
    }
}

/// 跨进程 Task frame 的净荷上限：Fabric 单帧 payload 上限减去 wire header 预留。
/// 声明期按它 fail-closed，保证同一份 handler 在 N=1 与 N>1 下都能跑完，
/// 而不是 N=1 成功、N>1 因为帧超限落成终态。
pub const MAX_REMOTE_ENCODED_BYTES: usize = 64 * 1024 - 1024;

/// `RemoteExecuteReply` 把结果字节再包一层：1 字节判别式加最多 varint 长度前缀。
/// 声明期从 `MAX_REMOTE_ENCODED_BYTES` 里扣掉它，满额结果才不会在远端编码时超帧。
pub const REPLY_ENVELOPE_OVERHEAD: usize = 8;

/// 最长审计操作者的编码：`Some` 标签、type 字符串、id 的 `Some` 标签与两字节长度前缀的 id 字符串。
pub const ACTOR_ENVELOPE_OVERHEAD: usize = 1
    + (1 + kxed_core::audit::MAX_ACTOR_TYPE_BYTES)
    + 1
    + (2 + kxed_core::audit::MAX_ACTOR_ID_BYTES);

/// 输入必须给声明名、上下文、亲和 key、审计操作者、attempt 期限、trace 上下文、进度标记与持久租约留下完整帧空间。
pub const REQUEST_ENVELOPE_OVERHEAD: usize = 1
    + 10
    + (2 + 256)
    + 5
    + 16
    + 5
    + 32
    + 11
    + (1 + 2 + crate::MAX_IDEMPOTENCY_KEY_BYTES)
    + 5
    + 3
    + crate::AFFINITY_ENVELOPE_OVERHEAD
    + ACTOR_ENVELOPE_OVERHEAD
    + 11
    + (1 + kxed_core::trace::TRACE_CONTEXT_LEN)
    + 60;

/// `TaskSpec::MAX_ENCODED_INPUT_BYTES`（`#[task(max_input)]`）能声明的最大值。
pub const MAX_TASK_INPUT_BYTES: usize = MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD;

/// `TaskSpec::MAX_ENCODED_RESULT_BYTES`（`#[task(max_result)]`）能声明的最大值。
pub const MAX_TASK_RESULT_BYTES: usize = MAX_REMOTE_ENCODED_BYTES - REPLY_ENVELOPE_OVERHEAD;

/// 远端执行请求携带完整的执行上下文：TaskId、attempt、origin、context deadline 与
/// 幂等 key 由 coordinator 决定，远端只负责按这些值重建 `TaskCtx`；
/// `name` 是声明名，让远端找到同名 handler，`payload` 是按字段名编码的业务输入。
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
    /// 落点由 coordinator 选定，远端只把它放回 `TaskCtx`。
    pub affinity: Option<TaskAffinity>,
    /// 提交者随帧传输，远端 handler 以它为审计操作者；授权 identity 与 request scope 不传输。
    #[serde(with = "kxed_core::audit::actor_wire")]
    pub actor: Option<kxed_core::audit::Actor>,
    /// 本次 attempt 的绝对期限（unix millis）。接收端预算取它与 context deadline 中较早的一个。
    pub attempt_deadline_unix_ms: Option<u64>,
    /// coordinator 上 `task.run` 的 trace 上下文（`TraceContext::to_bytes`），接收端以它为父节点建 span。
    pub trace: Option<[u8; kxed_core::trace::TRACE_CONTEXT_LEN]>,
    /// 显式内存模式下这条记录最近一次 `ctx.checkpoint` 的进度；持久模式为 `None`，接收端从租约快照读回。
    pub progress: Option<Bytes>,
}

/// 远端在执行 handler 之前拒绝这次请求的原因。全部四种都表示 handler 一次也没有
/// 运行过，coordinator 因此可以安全地回落本机执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteRejection {
    /// 远端本地 Task admission 没有在预算内拿到 ready/result/running 额度。
    Busy,
    /// 远端已经停止接纳内部工作。
    Closed,
    /// 远端没有这个 kind 的 runner。
    NoExecutor,
    /// 声明名、version、mode 或输入、结果容量不符合接收端声明。
    SchemaMismatch,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RemoteExecuteReply {
    Success(Bytes),
    Business(Bytes),
    Reduce(Bytes),
    ResultTooLarge,
    Codec,
    Panic,
    Rejected(RemoteRejection),
    /// handler 已经开始执行但没有产出结果：远端兜底时限到期或 handler task 被
    /// runtime abort。与 `Rejected` 相反，coordinator 不能把它当成「从未尝试」。
    Aborted,
    /// handler 被接收端停机打断，或接收端首次核对租约时存储不可用而没有开始。持久任务的
    /// coordinator 不计这次 attempt，把记录放回存储。
    Interrupted,
    /// 接收端解不开输入，handler 没有运行；coordinator 按 `NotExecuted` 交给 `RetryPolicy`。
    InputUnreadable,
    /// handler 调了 `ctx.snooze_for` 后返回 `Ok`：输出丢弃，coordinator 按这个时长推迟同一 attempt。
    Snoozed(Duration),
}

/// 远端应答字节的解码入口。`kxed-task` 拥有这条 wire 的编解码，facade 需要
/// 按拒绝原因换目标重试时用它读结局，而不是自己复制一份 postcard 约定。
pub fn decode_remote_reply(bytes: &[u8]) -> Option<RemoteExecuteReply> {
    crate::codec::decode_bounded(bytes).ok()
}

/// 远端执行的失败分类。coordinator 用它决定这次 attempt 怎么收尾，
/// 各取值互斥且都不是终态 `Lost`：`Lost` 只留给成员状态确认 coordinator
/// generation 已退休的情形，而 coordinator 就是本进程。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteExecuteError {
    /// 请求确定没有到达远端 handler：同一 attempt 内回落本机执行是安全的。
    NotAttempted,
    /// 请求已经交给传输层但结果未知：不能重放，交给 `RetryPolicy`。
    Indeterminate,
    /// 远端 handler panic。
    Panic,
    /// 本进程没有 execution 资格，且没有可达的 execution peer：回落本机执行会
    /// 让一个声明为 scheduling-only 的进程照样跑业务 handler，因此直接终局失败。
    NoExecutor,
    /// 亲和目标算得出来但本轮打不通。改投最闲节点等于亲和无效且无声，回落本机
    /// 同样把实体状态留在别的进程，因此这一 attempt 直接失败交给 `RetryPolicy`。
    AffinityUnavailable,
    /// 亲和目标以 Closed 拒收（已退出新工作），剔除它重算的亲和判据落在本机：
    /// handler 没在远端跑过，同一 attempt 内本机执行就是按亲和执行。
    LocalOwner,
}

pub type RemoteExecuteFuture =
    Pin<Box<dyn Future<Output = Result<Bytes, RemoteExecuteError>> + Send>>;

pub trait TaskRouteAdapter: Send + Sync {
    /// `None` 的判据与亲和引入之前完全一致；`Some` 时按与 Resident 相同的 HRW
    /// 判据算目标，算出本机或放置面不可用都返回 `Local`，算出别的进程返回 `Affine`。
    /// 放置面不可用不算失败：Task 自己有重试与 ledger，退化本机比整条链失败好。
    fn route(&self, affinity: Option<&TaskAffinity>) -> TaskRoute;

    /// `affinity` 按值传：`RemoteExecuteFuture` 是 `'static`，借用活不过去。
    /// `Some` 时必须发给亲和判据算出的那个节点，打不通就在同一目标上重试，耗尽后返回
    /// `AffinityUnavailable`，绝不改投最闲节点；目标确认已退出新工作时按剔除它的判据重算。
    fn execute_remote(
        &self,
        request: Bytes,
        deadline: Duration,
        affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture;

    /// 本进程是否有资格在同一 attempt 内回落本机执行 Normal handler。
    /// 返回 `false` 时远端确定未执行也不回落，落成终态 `NoExecutor`：
    /// scheduling-only 进程不能因为选路失败就把自己变成 executor。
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
    use crate::TaskAffinity;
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
