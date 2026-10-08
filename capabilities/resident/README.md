# kxed-resident

`kxed-resident` 是 kxed 的有状态长期实体（Resident）能力：进程集合里的每个 `(namespace, id)` 任一时刻至多在一个进程上处于激活状态（idle 后可以没有进程激活，放置面 degraded 时不激活新实体），归属由放置视图上的 Rendezvous Hashing（HRW）现算而不是被复制存储或 gossip 出去。`N=1` 时候选集恒为本机，激活与调用走本地快路径；`N>1` 时同一套 API 在放置视图变化时把归属迁给新的赢家。

业务只实现 `Resident` trait，方法直接写成 `async fn`，trait 要求返回的 future 是 `Send`：`activate` 从业务存储重建状态，`handle` 串行处理调用并可选广播（经 `ctx.app()` 上 facade 的 `AppCtxPush`），`deactivate` 在被停用、被迁移或被抢占时做收尾。调用方经 `AppCtxResidents::resident::<R>(id)` 从 `AppCtx` 取 `ResidentRef`，service 不在或已关闭时返回 `ResidentError::Closed`。`ResidentCtx` 与 `ResidentRef` 的公开方法只暴露 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型，不泄漏 `NodeId`、`Dest`、`FabricHandle`、generation 或 owner 选择：放置、租约、接管门控和 HRW 全部是框架内部机制。

```rust
use kxed_core::AppErr;
use kxed_resident::{handles, resident, DeactivateReason, Handles, Resident, ResidentCtx};
use serde::{Deserialize, Serialize};

#[derive(Default)]
struct Counter {
    value: u64,
}

#[derive(Serialize, Deserialize)]
struct Increment;

#[resident(namespace = "example.counter", max_call = 64, max_reply = 64, idle = "5m")]
impl Resident for Counter {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Counter::default())
    }

    async fn deactivate(&mut self, _reason: DeactivateReason) {}
}

#[handles]
impl Handles<Increment> for Counter {
    type Reply = u64;

    async fn handle(&mut self, _: Increment, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.value += 1;
        Ok(self.value)
    }
}
# fn main() {}
```

`#[resident(...)]` 补齐 `Call`、`Reply`、`KEY`、`VERSION`、编码上限与消息分派，并经 `inventory::submit!` 注册声明；`KEY` 是 `NAMESPACE` 的 64 位 xxHash64，与类型所在 module 无关，撞车由注册表在启动期拒绝。省略 `idle` 时 `IDLE_TIMEOUT` 是 `IDLE_TIMEOUT_UNSET`，运行期改用进程级 `residents.idle_timeout`。

`ctx.fence()` 是给业务存储做 `WHERE fence <= $fence` 条件写的单调 token（同一次激活内不变，相等必须放行）：高 32 位是本次激活时刻的 unix 秒，低 32 位是同秒内自增。跨节点单调由前任在 release 应答里回报的 fence 高水位和至少 1 秒的接管窗口共同保证，前提是集群时钟偏斜小于一个接管窗口。

`N>1` 时放置只在参与进程看到同一份成员视图时有效：每个进程发布自己的视图指纹，与本机一致的成员数达到 `fabric.placement.quorum` 才放置，否则视图 degraded、新激活与接管一律 `Unavailable`。进程租约失效后视图恢复时，残留实例先以 `Relocated` 停用再续约；`Absent -> Activating` 只经过一个接管门控，新 owner 必须先取得全部前任的 release 结论。`call` 的 `Timeout` 与 `Interrupted` 是终局，`notify` 是 at-most-once 且只转发一跳。

`ResidentCallError<E>` 的 `is_retryable()` 与 `may_have_executed()` 只有 `CallFailure` 一份实现，要求 `E: CallFailure`（`String` 这类业务错误先转成 `AppErr`）。`is_retryable()` 为 true 表示 handler 确定没有执行、原样重发可能成功（`Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered`）；`may_have_executed()` 为 true 表示无法证明 handler 没有执行（`Business`、`Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic`）；`Activate` 取业务错误自己的分类。HTTP handler 里对 `call` 的结果直接用 `?`：业务错误按 `E: Into<AppErr>` 透传，框架结局按固定表转成带 `resident_*` code 的 `AppErr`，只有 `is_retryable()` 的结局是 503。公开错误枚举都是 `#[non_exhaustive]`，crate 外 `match` 要带通配臂。`ResidentPlugin::start` 在没有任何 `#[resident]` 声明时立即空转，不 provide service、不 spawn task。完整合同见仓库 `docs/RESIDENT.md`。
