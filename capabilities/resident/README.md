# Resident 能力（`kxed-resident`）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-resident` 提供按业务 ID 在全集群单实例串行执行的有状态常驻实体（Resident）：如游戏房间、实时协作文档或账户内存账本。在 `kxed` 主包中已默认装配本能力，直接通过 `use kxed::prelude::*;` 即可用 `#[resident]` 声明并用 `ctx.resident::<R>(id).call(msg).await?` 跨进程透明调用。

深入合同见 [RESIDENT 合同与放置实现](docs/RESIDENT.md) 与 [有状态实体教程](../../docs/guide/06-residents.md)。

## 快速上手

业务应用直接使用主包 `kxed = "0.0.1-alpha"` 即可（注册了 Resident 的应用二进制自带离线命令 `./app resident list`，见 [运维命令教程](../../docs/guide/09-commands.md#内建命令)）。单独依赖底层 crate 时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-resident = "0.0.1-alpha"
```

业务实体实现 `Resident` 生命周期与 `Handles<M>` 消息处理器（直接写 `async fn`）：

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
```

## 核心入口

| 入口 | 作用 |
| --- | --- |
| `#[resident]`、`#[handles]`、`Resident`、`Handles` | 声明实体的激活恢复（`activate`）、周期回调（`tick`）、停用收尾（`deactivate`）与各类消息处理签名 |
| `AppCtxResidents`（`ctx.resident::<R>(id)`）、`ResidentRef` | 获取实体引用，发起请求响应（`call` / `call_until`）、单向通知（`notify`）或本机停用（`stop`） |
| `ResidentCtx`、`OwnershipToken` | 读取进程状态与配置、获取存储防脑裂令牌 `fence()`、主动让出归属 `supersede()` 及监听失效信号 `ownership()` |
| `ResidentPlugin`、`ResidentService` | 管理 HRW 放置视图、quorum 租约、崩溃接管握手与停机排空；无声明时零开销空转 |

## 放置、存储 Fence 与错误分类

- **声明与调用约束**：跨进程名字与改名规则见 [SPEC 第 7.12 节](../../docs/SPEC.md#712-跨进程名字与改名)，`max_call` 与 `max_reply` 默认取 `MAX_RESIDENT_MESSAGE_BYTES`（见 [Resident 的声明](docs/RESIDENT.md#2-声明)），`idle` 默认取 `residents.idle_timeout`；空或超长 ID 返回 400 `resident_invalid_id`，命令进程内调用直接返回 `Closed`。
- **单调 `fence()` 防迟到覆盖**：`ctx.fence()` 返回单次激活内恒定、跨激活严格递增的 64 位整数（高 32 位为激活秒数，低 32 位同秒自增），外部 SQL 执行 `WHERE fence <= $fence` 条件写即可拦截旧实例的网络迟到写入。
- **HRW 放置与接管门控**：`N=1` 走本机内存快路径；`N>1` 下按 Rendezvous Hashing（HRW）计算唯一归属节点，仅在一致成员数满足 `fabric.placement.quorum` 时激活，迁移重激活前通过接管门控确认前任已释放。
- **`CallFailure` 错误分类**：`ResidentCallError<E>`（`#[non_exhaustive]`，要求 `E: CallFailure`）将 `Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered` 归为可安全重发的 `NotExecuted`（HTTP 503）；`Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` 归为 `Indeterminate`；`Business`、`TooLarge`、`Codec`、`InvalidId` 归为 `Settled`；`Activate` 沿用业务错误分类。

## 本地验证

```bash
cargo test --locked -p kxed-resident
cargo doc --locked -p kxed-resident --no-deps
```
