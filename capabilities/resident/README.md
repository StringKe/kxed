# kxed-resident

`kxed-resident` 是 kxed 的有状态长期实体（Resident）能力：进程集合里的每个 `(namespace, id)` 任一时刻至多在一个进程上处于激活状态（idle 后可以没有进程激活，放置面 degraded 时不激活新实体），归属由放置视图上的 Rendezvous Hashing（HRW）现算而不是被复制存储或 gossip 出去。`N=1` 时候选集恒为本机，激活与调用走本地快路径；`N>1` 时同一套 API 在放置视图变化时把归属迁给新的赢家。

业务只实现 `Resident` trait：`activate` 从业务存储重建状态，`handle` 串行处理调用并可选广播（经 facade 的 `ResidentCtxExt::jobs()`），`deactivate` 在被停用、被迁移或被抢占时做收尾。`ResidentCtx` 与 `ResidentRef` 的公开方法只暴露 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型，不泄漏 `NodeId`、`Dest`、`FabricHandle`、generation 或 owner 选择：放置、租约、接管门控和 HRW 全部是框架内部机制。

```rust
use kxed_resident::{DeactivateReason, Resident, ResidentCtx, ResidentFuture};
use serde::{Deserialize, Serialize};

#[derive(Default)]
struct Counter {
    value: u64,
}

#[derive(Serialize, Deserialize)]
enum CounterCall {
    Increment,
}

#[derive(Serialize, Deserialize)]
enum CounterReply {
    Value(u64),
}

#[derive(Clone, Serialize, Deserialize)]
struct CounterError(String);

impl Resident for Counter {
    type Call = CounterCall;
    type Reply = CounterReply;
    type Error = CounterError;

    const NAMESPACE: &'static str = "example.counter";
    const KIND: u16 = 1_000;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Self::Error>> {
        Box::pin(async { Ok(Counter::default()) })
    }

    fn handle<'a>(
        &'a mut self,
        call: Self::Call,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Self::Reply, Self::Error>> {
        Box::pin(async move {
            match call {
                CounterCall::Increment => {
                    self.value += 1;
                    Ok(CounterReply::Value(self.value))
                }
            }
        })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async {})
    }
}
```

`kxed` facade 通过 `#[kxed::resident(...)]` 宏声明并注册 `inventory::submit!`，默认 `KIND` 只由 `NAMESPACE` 派生，与类型所在 module 无关；直接依赖 `kxed-resident` 的调用方需要自行选择一个大于 `kxed_fabric::KIND_RESERVED`（31）的 `KIND` 常量。把 `IDLE_TIMEOUT` 写成 `IDLE_TIMEOUT_UNSET` 表示不在声明里定 idle，运行期改用进程级 `residents.idle_timeout`。

`ctx.fence()` 是给业务存储做 `WHERE fence <= $fence` 条件写的单调 token（同一次激活内不变，相等必须放行）：高 32 位是本次激活时刻的 unix 秒，低 32 位是同秒内自增。跨节点单调由前任在 release 应答里回报的 fence 高水位和至少 1 秒的接管窗口共同保证，前提是集群时钟偏斜小于一个接管窗口。

`N>1` 时放置只在参与进程看到同一份成员视图时有效：每个进程发布自己的视图指纹，与本机一致的成员数达到 `fabric.placement.quorum` 才放置，否则视图 degraded、新激活与接管一律 `Unavailable`。进程租约失效后视图恢复时，残留实例先以 `Relocated` 停用再续约；`Absent -> Activating` 只经过一个接管门控，新 owner 必须先取得全部前任的 release 结论。`call` 的 `Timeout` 与 `Interrupted` 是终局，`notify` 是 at-most-once 且只转发一跳。

`ResidentCallError::is_retryable()` 为 true 表示 handler 确定没有执行、原样重发可能成功（`Unavailable`、`Busy`、`Superseded`、`Closed`）；`may_have_executed()` 为 true 表示无法证明 handler 没有执行（`Business`、`Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic`）。HTTP handler 里对 `call` 的结果直接用 `?`：业务错误按 `E: Into<AppErr>` 透传，框架结局按固定表转成带 `resident_*` code 的 `AppErr`，只有 `is_retryable()` 的结局是 503。公开错误枚举都是 `#[non_exhaustive]`，crate 外 `match` 要带通配臂。`ResidentPlugin::start` 在没有任何 `#[resident]` 声明时立即空转，不 provide service、不 spawn task。完整合同见仓库 `docs/RESIDENT.md`。
