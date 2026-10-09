//! 业务实现的 `Resident` trait 与运行期上下文 `ResidentCtx`。

use crate::metrics::ResidentMetrics;
use crate::ownership::OwnershipToken;
use crate::ResidentId;
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

pub(crate) type ResidentFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// `IDLE_TIMEOUT` 的「未声明」标记：`#[resident]` 省略 `idle` 时写入这个值，
/// 运行期改用进程级 `residents.idle_timeout`。取 `Duration::MAX` 是因为它不
/// 可能是任何真实的空闲超时（约 584 亿年）。
pub const IDLE_TIMEOUT_UNSET: Duration = Duration::MAX;

/// 一个实体实际生效的空闲超时。声明里写了 `idle` 就以声明为准；省略时回退到
/// 进程级 `residents.idle_timeout`，这是该配置项唯一的消费点。
pub(crate) fn effective_idle_timeout<R: Resident>(process_default: Duration) -> Duration {
    if R::IDLE_TIMEOUT == IDLE_TIMEOUT_UNSET {
        process_default
    } else {
        R::IDLE_TIMEOUT
    }
}

/// 一次激活为何被停用；业务在 [`Resident::deactivate`] 里据此决定是否落盘。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeactivateReason {
    /// 超过 `IDLE_TIMEOUT` 没有调用。
    Idle,
    /// 归属迁移到其他进程，或收到释放请求。
    Relocated,
    /// 业务调用 `ResidentRef::stop` 或 `ctx.stop()`。
    Stopped,
    /// plugin drain 或 shutdown。
    Shutdown,
    /// 业务用 `ctx.supersede()` 报告持久层 CAS 失败。
    Superseded,
}

/// 业务实现的有状态长期实体。同一实体的消息处理严格串行执行。
/// `#[resident]` 补齐常量与消息分派并注册声明，每种消息由一个标了 `#[handles]` 的 [`Handles`](crate::Handles) 实现处理；
/// 调用方经 [`ResidentRef`](crate::ResidentRef) 按 id 调用，失败原因见 [`ResidentRef::call`](crate::ResidentRef::call)。
/// ```no_run
/// use kxed_core::{AppCtx, AppErr};
/// use kxed_resident::{handles, resident, AppCtxResidents, Handles, Resident, ResidentCtx, ResidentId};
/// use serde::{Deserialize, Serialize};
///
/// struct Counter {
///     value: u64,
/// }
///
/// #[derive(Serialize, Deserialize)]
/// struct Add(u64);
///
/// #[derive(Serialize, Deserialize)]
/// struct Get;
///
/// #[resident(namespace = "demo.counter", max_call = 64, max_reply = 64, idle = "5m")]
/// impl Resident for Counter {
///     async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
///         Ok(Counter { value: 0 })
///     }
/// }
///
/// #[handles]
/// impl Handles<Add> for Counter {
///     type Reply = u64;
///
///     async fn handle(&mut self, Add(amount): Add, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
///         self.value += amount;
///         Ok(self.value)
///     }
/// }
///
/// #[handles]
/// impl Handles<Get> for Counter {
///     type Reply = u64;
///
///     async fn handle(&mut self, _: Get, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
///         Ok(self.value)
///     }
/// }
///
/// async fn add(ctx: &AppCtx, name: &str, amount: u64) -> Result<u64, Box<dyn std::error::Error>> {
///     let counter = ctx.resident::<Counter>(ResidentId::new(name)?)?;
///     Ok(counter.call(Add(amount)).await?)
/// }
/// # fn main() {}
/// ```
pub trait Resident: Sized + Send + 'static {
    /// wire 上的调用，`#[resident]` 生成为消息键加消息体；`Sync` 让远端发送跨 await 借用它时调用 future 仍是 `Send`。
    #[doc(hidden)]
    type Call: Serialize + DeserializeOwned + Send + Sync + 'static;
    #[doc(hidden)]
    type Reply: Serialize + DeserializeOwned + Send + Sync + 'static;
    /// 业务错误类型；需要 `Clone` 以便在重定向失败时原样返回给调用方。
    type Error: Serialize + DeserializeOwned + Clone + Send + 'static;

    /// 全局唯一 ASCII 命名空间，参与放置 key digest；改名等于换一类实体。
    const NAMESPACE: &'static str;
    /// `NAMESPACE` 派生的 64 位键，wire 帧按它找到实体类型。
    const KEY: u64;
    /// 声明版本；owner 侧版本不匹配时调用方收到 `NotRegistered`。
    const VERSION: u32;
    /// `Call` 编码后的字节上限，超过直接在调用方本地拒绝。
    const MAX_ENCODED_CALL_BYTES: usize;
    /// `Reply` 与业务错误编码后的字节上限；handler 执行后超过时调用方收到 `ReplyUndeliverable`。
    const MAX_ENCODED_REPLY_BYTES: usize;
    /// 超过该时长没有调用即停用；`Duration::ZERO` 表示常驻直到迁移或 drain，
    /// [`IDLE_TIMEOUT_UNSET`] 表示改用进程级 `residents.idle_timeout`。
    const IDLE_TIMEOUT: Duration;

    /// owner 进程上的周期回调间隔；`Duration::ZERO`（默认）表示不需要 tick。
    const TICK_INTERVAL: Duration = Duration::ZERO;

    /// 在 owner 进程上从业务存储重建状态；框架不会跨进程搬运内存状态。
    fn activate(ctx: &ResidentCtx) -> impl Future<Output = Result<Self, Self::Error>> + Send;

    /// 把一次调用分派给对应的 `Handles<M>`，由 `#[resident]` 生成；`&mut self` 的独占性由「每实体一个 task 一个 inbox」保证。
    #[doc(hidden)]
    fn handle(
        &mut self,
        call: Self::Call,
        ctx: &ResidentCtx,
    ) -> impl Future<Output = Result<Self::Reply, Self::Error>> + Send;

    /// 入站帧进 mailbox 之前的核对：本机登记了这种消息且消息体能解码。`#[resident]` 生成。
    #[doc(hidden)]
    fn accepts(_call: &Self::Call) -> bool {
        true
    }

    /// 周期回调。与 `handle` 走同一个 actor loop，因此天然独占 `&mut self`，
    /// 不会与调用并发；失去归属或进入 deactivate 后立刻不再触发。
    fn tick(&mut self, ctx: &ResidentCtx) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let _ = ctx;
        async { Ok(()) }
    }

    /// 停用前的收尾；默认什么都不做。
    fn deactivate(&mut self, reason: DeactivateReason) -> impl Future<Output = ()> + Send {
        let _ = reason;
        async {}
    }
}

/// 一次激活的停用请求，`activate` 与 active loop 的两个 ctx 共享同一份。ctx 可以被
/// 移进业务的后台任务，请求因此可能在 actor 空闲等待时到达，`wake` 负责把它叫醒。
#[derive(Default)]
pub(crate) struct ExitRequest {
    stop: AtomicBool,
    superseded: AtomicBool,
    wake: Notify,
}

/// `activate`、`handle` 与 `tick` 按引用拿到的运行期上下文，不暴露 `NodeId`、`Dest`、`FabricHandle`、generation 或 owner。
/// 要移进后台任务时 `clone`，克隆与原件共享同一次激活的停用请求。
#[derive(Clone)]
pub struct ResidentCtx {
    id: ResidentId,
    namespace: &'static str,
    fence: u64,
    exit: Arc<ExitRequest>,
    ownership: OwnershipToken,
    app: AppCtx,
    metrics: Arc<ResidentMetrics>,
}

impl ResidentCtx {
    pub(crate) fn new(
        id: ResidentId,
        namespace: &'static str,
        fence: u64,
        exit: Arc<ExitRequest>,
        ownership: OwnershipToken,
        state: AppState,
        metrics: Arc<ResidentMetrics>,
    ) -> Self {
        Self {
            id,
            namespace,
            fence,
            exit,
            ownership,
            app: AppCtx::new(state),
            metrics,
        }
    }

    /// 当前实体的标识。
    pub fn id(&self) -> &ResidentId {
        &self.id
    }

    /// 当前实体的 `Resident::NAMESPACE`。
    pub fn namespace(&self) -> &'static str {
        self.namespace
    }

    /// 结构化抢占 token，供外部存储做 `UPDATE ... SET fence = $fence ... WHERE fence <= $fence` 的 CAS 乐观锁防脑裂（同一次激活内 fence 不变，相等必须放行）：高 32 位为本次激活时刻的 unix 秒，低 32 位为同一秒内的自增序列。
    /// 跨节点接管与进程内重新激活都严格递增：接管方经 `KIND_RESIDENT_RELEASE` 应答吸收前任高水位，未经握手的放行路径靠 takeover window 抬高秒基数。
    /// 因此单调性以「集群时钟偏斜小于一个 takeover window」为前提。
    pub fn fence(&self) -> u64 {
        self.fence
    }

    /// 本次激活的归属失效信号；`activate` 里 spawn 的读循环拿不到
    /// `deactivate`，只能靠它知道自己已不再是 owner。框架无法代劳：这些连接、
    /// 定时器与任务由业务持有，框架没有句柄，断连必须写在这个信号上。
    pub fn ownership(&self) -> OwnershipToken {
        self.ownership.clone()
    }

    /// 主动请求停用；当前 handle 结束后进入 Yielding，下一次调用重新 activate。
    pub fn stop(&self) {
        self.exit.stop.store(true, Ordering::Release);
        self.exit.wake.notify_one();
    }

    /// 业务发现自己的 CAS 被抢占时调用；本次激活会以 `Superseded` 停用，
    /// 排队等待中的调用会得到 `ResidentCallError::Superseded`。
    pub fn supersede(&self) {
        if !self.exit.superseded.swap(true, Ordering::AcqRel) {
            self.metrics.record_superseded();
        }
        self.exit.wake.notify_one();
    }

    /// 所在进程的应用上下文，不带调用方的请求身份；取依赖与跨能力出站调用都从这里发起。
    pub fn app(&self) -> &AppCtx {
        &self.app
    }

    /// 与 HTTP handler 同一写法；结论与 `ctx.app()` 上的同名方法相同。
    pub fn state<S: Send + Sync + 'static>(&self) -> Option<Arc<S>> {
        self.app.state::<S>()
    }

    /// 缺失时返回 500 并写出缺少的类型名，与 [`AppCtx::require_state`] 相同。
    #[track_caller]
    pub fn require_state<S: Send + Sync + 'static>(&self) -> Result<Arc<S>, kxed_core::AppErr> {
        self.app.require_state::<S>()
    }

    /// 是否已经请求停用。
    pub fn stopping(&self) -> bool {
        self.exit.stop.load(Ordering::Acquire)
    }

    /// 供 `actor.rs` 的运行循环在每次 `handle` 返回后检查是否需要转入
    /// `Superseded` 停用；不对业务公开，业务只应通过 `supersede()` 触发。
    pub(crate) fn superseded(&self) -> bool {
        self.exit.superseded.load(Ordering::Acquire)
    }

    pub(crate) fn exit_requested(&self) -> &Notify {
        &self.exit.wake
    }
}

impl AsRef<AppCtx> for ResidentCtx {
    fn as_ref(&self) -> &AppCtx {
        &self.app
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::OwnershipGuard;

    fn ctx(exit: &Arc<ExitRequest>, metrics: &Arc<ResidentMetrics>) -> ResidentCtx {
        ResidentCtx::new(
            ResidentId::new("room-1").expect("valid id"),
            "chat.room",
            7,
            exit.clone(),
            OwnershipGuard::new().token(),
            AppState::default(),
            metrics.clone(),
        )
    }

    #[tokio::test]
    async fn stop_and_supersede_reach_the_other_ctx_of_the_same_activation() {
        let exit = Arc::new(ExitRequest::default());
        let metrics = Arc::new(ResidentMetrics::default());
        let detached = ctx(&exit, &metrics);
        let active = ctx(&exit, &metrics);
        assert_eq!(active.id().as_str(), "room-1");
        assert_eq!(active.namespace(), "chat.room");
        assert_eq!(active.fence(), 7);
        assert!(!active.stopping());
        detached.stop();
        assert!(active.stopping());
        active.exit_requested().notified().await;
        assert!(!active.superseded());
        assert_eq!(metrics.snapshot(0, 0, 0, 0).superseded_total, 0);
        detached.supersede();
        assert!(active.superseded());
        active.exit_requested().notified().await;
        assert_eq!(metrics.snapshot(0, 0, 0, 0).superseded_total, 1);
        detached.supersede();
        assert_eq!(metrics.snapshot(0, 0, 0, 0).superseded_total, 1);
    }

    #[test]
    fn state_is_none_for_a_type_that_was_not_provided() {
        let ctx = ResidentCtx::new(
            ResidentId::new("room-1").expect("valid id"),
            "chat.room",
            1,
            Arc::new(ExitRequest::default()),
            OwnershipGuard::new().token(),
            AppState::default(),
            Arc::new(ResidentMetrics::default()),
        );
        assert!(ctx.app().state::<u64>().is_none());
        assert!(ctx.app().identity().is_none());
    }
}
