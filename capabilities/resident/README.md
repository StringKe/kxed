# kxed-resident

`kxed-resident` 是 kxed 的有状态长期实体（Resident）能力：进程集合里的每个 `(name, id)` 任一时刻至多在一个进程上处于激活状态（idle 后可以没有进程激活，放置面 degraded 时不激活新实体），归属由放置视图上的 Rendezvous Hashing（HRW）现算而不是被复制存储或 gossip 出去。`N=1` 时候选集恒为本机，激活与调用走本地快路径；`N>1` 时同一套 API 在放置视图变化时把归属迁给新的赢家。

业务只实现 `Resident` trait，方法直接写成 `async fn`，trait 要求返回的 future 是 `Send`：`activate` 从业务存储重建状态，`handle` 串行处理调用并可选广播（直接调用 facade 的 `AppCtxPush`），`deactivate` 在被停用、被迁移或被抢占时做收尾；`ResidentCtx` 经 `AppCtxAccess` 读 `state`、`require_state` 与 `config`，写法与其他上下文相同。调用方写 `ctx.resident::<R>(id).call(message).await?`：取 `ResidentRef` 不会失败，id 为空或超长在调用时返回 400 `resident_invalid_id`，service 不在或已关闭时返回 `Closed`；运维命令的进程不承载 Resident 也不在集群里，句柄上的调用同样立即返回 `Closed`，要改服务进程里的状态就提交 Task。`ResidentCtx` 与 `ResidentRef` 的公开方法只暴露 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型，不泄漏 `NodeId`、`Dest`、`FabricHandle`、generation 或 owner 选择：放置、租约、接管门控和 HRW 全部是框架内部机制。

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

#[resident(idle = "5m")]
impl Resident for Counter {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Counter::default())
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {}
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

`#[resident(...)]` 补齐 `Call`、`Reply`、`NAME`、`KEY`、编码上限与消息分派，并经 `inventory::submit!` 注册声明。上例的名字是 `Counter`，`KEY` 是名字的 64 位 xxHash64；名字的缺省值与重名规则见 [SPEC 第 7.12 节](../../docs/SPEC.md#712-跨进程名字与改名)。`max_call`、`max_reply` 缺省为协议上限 `MAX_RESIDENT_MESSAGE_BYTES`，声明只用来收紧，取值见 [Resident 的声明](../../docs/RESIDENT.md#2-声明)。省略 `idle` 时 `IDLE_TIMEOUT` 是 `IDLE_TIMEOUT_UNSET`，运行期改用进程级 `residents.idle_timeout`。
`ctx.fence()` 是给业务存储做 `WHERE fence <= $fence` 条件写的单调 token（同一次激活内不变，相等必须放行）：高 32 位是本次激活时刻的 unix 秒，低 32 位是同秒内自增。跨节点单调由前任在 release 应答里回报的 fence 高水位和至少 1 秒的接管窗口共同保证，前提是集群时钟偏斜小于一个接管窗口。

`N>1` 时放置只在参与进程看到同一份成员视图时有效：每个进程发布自己的视图指纹，与本机一致的成员数达到 `fabric.placement.quorum` 才放置，否则视图 degraded、新激活与接管一律 `Unavailable`。进程租约失效后视图恢复时，残留实例先以 `Relocated` 停用再续约；`Absent -> Activating` 只经过一个接管门控，新 owner 必须先取得全部前任的 release 结论。`call` 的 `Timeout` 与 `Interrupted` 是终局，`notify` 是 at-most-once 且只转发一跳。

`ResidentCallError<E>` 的 `class()` 与 `may_have_executed()` 只有 `CallFailure` 一份实现，要求 `E: CallFailure`（`String` 这类业务错误先转成 `AppErr`）。`class()` 为 `NotExecuted` 表示 handler 确定没有执行、原样重发可能成功（`Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered`）；`Indeterminate` 表示无法证明 handler 没有执行（`Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic`）；`Business`、`TooLarge`、`Codec`、`InvalidId` 是 `Settled`；`Activate` 取业务错误自己的分类。HTTP handler 里对 `call` 的结果直接用 `?`：业务错误按 `E: Into<AppErr>` 透传，框架结局按固定表转成带 `resident_*` code 的 `AppErr`，只有 `NotExecuted` 的结局是 503。公开错误枚举都是 `#[non_exhaustive]`，crate 外 `match` 要带通配臂。`ResidentPlugin::start` 在没有任何 `#[resident]` 声明时立即空转，不 provide service、不 spawn task。完整合同见仓库 `docs/RESIDENT.md`。

注册了 Resident 的应用 binary 带 `resident list` 命令：`./app resident list` 列出声明的 Resident、消息类型与容量参数，不启动 plugin；全部命令见 [运维命令教程的命令表](../../docs/guide/09-commands.md#内建命令)。
