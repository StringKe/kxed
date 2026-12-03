//! 有状态常驻实体的 `Resident` 契约与运行期上下文 `ResidentCtx`。

use crate::resident::metrics::ResidentMetrics;
use crate::resident::ownership::OwnershipToken;
use crate::resident::ResidentId;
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

/// `#[resident]` 省略 `idle` 参数时写入的哨兵值，指示运行期回退使用进程级 `residents.idle_timeout`。
pub const IDLE_TIMEOUT_UNSET: Duration = Duration::MAX;

/// 解析实体实际生效的空闲超时：优先采用类型声明值，为 [`IDLE_TIMEOUT_UNSET`] 时采用进程默认配置。
pub(crate) fn effective_idle_timeout<R: Resident>(process_default: Duration) -> Duration {
    if R::IDLE_TIMEOUT == IDLE_TIMEOUT_UNSET {
        process_default
    } else {
        R::IDLE_TIMEOUT
    }
}

/// 实体实例退出激活态的原因，供 [`Resident::deactivate`] 决定状态持久化与清理策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeactivateReason {
    /// 连续超过空闲超时未收到调用。
    Idle,
    /// 放置归属迁移至其他节点，或收到前任释放握手请求。
    Relocated,
    /// 业务显式调用 [`crate::resident::ResidentRef::stop`] 或 [`ResidentCtx::stop`]。
    Stopped,
    /// 宿主插件进入排空或停机阶段。
    Shutdown,
    /// 业务调用 [`ResidentCtx::supersede`] 报告外部存储乐观锁冲突。
    Superseded,
    /// 消息处理回调因超时取消或发生 panic，内存状态可能不完整，不应直接覆写持久层。
    Interrupted,
}

/// 按标识单活驻留、串行处理消息的有状态业务实体。
/// 通过 `#[resident]` 声明实体元数据并为每种消息实现带 `#[handles]` 的 [`Handles`](crate::resident::Handles)，调用方经 [`ResidentRef`](crate::resident::ResidentRef) 按标识发起本地或跨节点调用。
/// ```no_run
/// use kxed_core::{AppCtx, AppErr};
/// use kxed_runtime::resident::{handles, resident, AppCtxResidents, Handles, Resident, ResidentCtx};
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
/// #[resident(name = "demo.counter", idle = "5m")]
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
/// async fn add(ctx: &AppCtx, name: &str, amount: u64) -> Result<u64, AppErr> {
///     Ok(ctx.resident::<Counter>(name).call(Add(amount)).await?)
/// }
/// # fn main() {}
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` 不是 Resident（未实现 `Resident`）",
    label = "在类型上标注 `#[resident]` 并实现至少一个 `#[handles]` 方法",
    note = "Resident 实体需标记 `#[resident]`（或 `#[resident(name = \"...\")]`）并在 `App` 上托管"
)]
pub trait Resident: Sized + Send + 'static {
    /// 跨节点调用载荷类型，由 `#[resident]` 生成。
    #[doc(hidden)]
    type Call: Serialize + DeserializeOwned + Send + Sync + 'static;
    #[doc(hidden)]
    type Reply: Serialize + DeserializeOwned + Send + Sync + 'static;
    /// 业务错误类型，需满足序列化与 `Clone` 以支持跨节点传递。
    type Error: Serialize + DeserializeOwned + Clone + Send + 'static;

    /// 全局唯一的稳定类型名称，参与计算放置哈希摘要与类型键。
    const NAME: &'static str;
    /// 由 `NAME` 派生的 64 位路由键。
    const KEY: u64;
    /// 单次调用编码后的最大字节数，超限时在调用方本地直接拒绝。
    const MAX_ENCODED_CALL_BYTES: usize;
    /// 单次应答或业务错误编码后的最大字节数，超限时返回 [`crate::resident::ResidentCallError::ReplyUndeliverable`]。
    const MAX_ENCODED_REPLY_BYTES: usize;
    /// 实体空闲停用阈值：`Duration::ZERO` 表示常驻，[`IDLE_TIMEOUT_UNSET`] 表示继承 `residents.idle_timeout`。
    const IDLE_TIMEOUT: Duration;

    /// 激活期间的周期回调间隔；默认 `Duration::ZERO` 表示禁用周期回调。
    const TICK_INTERVAL: Duration = Duration::ZERO;

    /// 在归属节点上初始化或从外部存储加载实体状态。
    fn activate(ctx: &ResidentCtx) -> impl Future<Output = Result<Self, Self::Error>> + Send;

    /// 将单条调用分派给对应的 `Handles<M>` 实现，由 `#[resident]` 自动生成。
    #[doc(hidden)]
    fn handle(
        &mut self,
        call: Self::Call,
        ctx: &ResidentCtx,
    ) -> impl Future<Output = Result<Self::Reply, Self::Error>> + Send;

    /// 入站消息入队前的注册与解码预检，由 `#[resident]` 自动生成。
    #[doc(hidden)]
    fn accepts(_call: &Self::Call) -> bool {
        true
    }

    /// 串行运行在实体主循环中的周期回调，与消息处理互斥执行；失去归属或开始停用后停止触发。
    fn tick(&mut self, ctx: &ResidentCtx) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let _ = ctx;
        async { Ok(()) }
    }

    /// 实体停用前的清理与刷盘钩子；持久化写入应结合 [`ResidentCtx::fence`] 执行条件更新以隔离滞后写入。
    fn deactivate(
        &mut self,
        reason: DeactivateReason,
        ctx: &ResidentCtx,
    ) -> impl Future<Output = ()> + Send {
        let _ = (reason, ctx);
        async {}
    }
}

/// 单次激活内由主循环与派生后台任务共享的停用信号。
#[derive(Default)]
pub(crate) struct ExitRequest {
    stop: AtomicBool,
    superseded: AtomicBool,
    wake: Notify,
}

/// 传入 `activate`、`handle`、`tick` 与 `deactivate` 的实体运行期上下文；克隆实例共享同一次激活的生命周期控制信号。
#[derive(Clone)]
pub struct ResidentCtx {
    id: ResidentId,
    name: &'static str,
    fence: u64,
    exit: Arc<ExitRequest>,
    ownership: OwnershipToken,
    app: AppCtx,
    metrics: Arc<ResidentMetrics>,
}

impl ResidentCtx {
    pub(crate) fn new(
        id: ResidentId,
        name: &'static str,
        fence: u64,
        exit: Arc<ExitRequest>,
        ownership: OwnershipToken,
        state: AppState,
        metrics: Arc<ResidentMetrics>,
    ) -> Self {
        Self {
            id,
            name,
            fence,
            exit,
            ownership,
            app: AppCtx::new(state),
            metrics,
        }
    }

    /// 当前实体实例的稳定标识。
    pub fn id(&self) -> &ResidentId {
        &self.id
    }

    /// 当前实体类型的 [`Resident::NAME`]。
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// 单调递增的 64 位抢占围栏令牌（高 32 位为激活 unix 秒，低 32 位为秒内序号），供外部存储执行 `WHERE fence <= $fence` 条件写以防止脑裂覆盖。
    /// 跨节点接管通过释放握手吸收前任高水位，免握手路径通过接管静默窗口推进秒基数；单调性要求集群节点间时钟偏斜小于一个接管窗口。
    pub fn fence(&self) -> u64 {
        self.fence
    }

    /// 返回本次激活的归属失效令牌，供 `activate` 派生的后台任务监听归属丧失并立即中止外部副作用。
    pub fn ownership(&self) -> OwnershipToken {
        self.ownership.clone()
    }

    /// 请求主动停用当前实例；正在执行的回调返回后以 [`DeactivateReason::Stopped`] 进入停用流程，后续调用将重新激活。
    pub fn stop(&self) {
        self.exit.stop.store(true, Ordering::Release);
        self.exit.wake.notify_one();
    }

    /// 标记当前激活已被更高围栏抢占；实例以 [`DeactivateReason::Superseded`] 停用，邮箱内排队调用返回 [`crate::resident::ResidentCallError::Superseded`]。
    pub fn supersede(&self) {
        if !self.exit.superseded.swap(true, Ordering::AcqRel) {
            self.metrics.record_supersede();
        }
        self.exit.wake.notify_one();
    }

    /// 当前实例是否已收到主动停用请求。
    pub fn is_stopping(&self) -> bool {
        self.exit.stop.load(Ordering::Acquire)
    }

    pub(crate) fn superseded(&self) -> bool {
        self.exit.superseded.load(Ordering::Acquire)
    }

    pub(crate) fn exit_requested(&self) -> &Notify {
        &self.exit.wake
    }
}

/// 暴露宿主进程的 [`AppCtx`] 以访问应用状态与配置；该上下文不携带单次调用方的请求身份。
impl AsRef<AppCtx> for ResidentCtx {
    fn as_ref(&self) -> &AppCtx {
        &self.app
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resident::ownership::OwnershipGuard;
    use kxed_core::{AppCtxAccess, ConfigLoader, ConfigSection};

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
        assert_eq!(active.name(), "chat.room");
        assert_eq!(active.fence(), 7);
        assert!(!active.is_stopping());
        detached.stop();
        assert!(active.is_stopping());
        active.exit_requested().notified().await;
        assert!(!active.superseded());
        assert_eq!(metrics.snapshot(0, 0, 0, 0).supersede_total, 0);
        detached.supersede();
        assert!(active.superseded());
        active.exit_requested().notified().await;
        assert_eq!(metrics.snapshot(0, 0, 0, 0).supersede_total, 1);
        detached.supersede();
        assert_eq!(metrics.snapshot(0, 0, 0, 0).supersede_total, 1);
    }

    #[derive(serde::Deserialize)]
    struct RoomConfig {
        capacity: usize,
    }

    impl ConfigSection for RoomConfig {
        const NAMESPACE: &'static str = "resident_contract_room";

        fn defaults() -> serde_json::Value {
            serde_json::json!({"capacity": 8})
        }
    }

    #[test]
    fn reads_state_and_config_like_any_other_context_without_a_request_identity() {
        let repository = ConfigLoader::testing().load().expect("config");
        let ctx = ResidentCtx::new(
            ResidentId::new("room-1").expect("valid id"),
            "chat.room",
            1,
            Arc::new(ExitRequest::default()),
            OwnershipGuard::new().token(),
            AppState::with_framework_state(repository).expect("state"),
            Arc::new(ResidentMetrics::default()),
        );
        assert_eq!(ctx.config::<RoomConfig>().expect("section").capacity, 8);
        assert!(ctx.state::<u64>().is_none());
        assert_eq!(
            ctx.require_state::<u64>().unwrap_err().code(),
            Some("state_not_registered")
        );
        assert!(ctx.app().identity().is_none());
    }
}
