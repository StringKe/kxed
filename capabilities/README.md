# 内置能力包（Capabilities）

本目录存放 `kxed` 主包默认无条件装配的五个核心内置能力 crate。日常开发应用时直接依赖 `kxed` 并引入 `use kxed::prelude::*;` 即可使用全部五项能力，无需单独添加子包依赖或开启额外 feature。

五个能力包均实现 `kxed_core::Plugin`，与 [`plugins/`](../plugins/README.md) 下的可选插件共用同一个 `PluginManager`、同一张拓扑依赖图、同一套 `/readyz` 就绪门控与逆序优雅停机流程。

## 五大内置能力一览

| 目录 | Package | 一句话用途 | 主参考文档 |
| --- | --- | --- | --- |
| [`procedure`](procedure/README.md) | `kxed-procedure` | 用 `#[query]`、`#[mutation]`、`#[subscription]` 声明类型化业务接口，统一经过 8 步安全流水线并同时暴露 REST、`/_rpc` 与 `/_rpc/ws` | [Procedure 参考](../docs/PROCEDURE.md) |
| [`task`](task/README.md) | `kxed-task` | 持久后台任务（`Normal`、`Map`、`MapReduce`）与 `Cron` 周期调度，内置重试、死信、队列限流与事务内提交 | [TASK 合同](task/docs/TASK.md)、[存储协议](task/docs/STORAGE.md)、[Redis 存储](task/docs/REDIS.md) |
| [`event`](event/README.md) | `kxed-event` | 服务端领域事件 `#[event]` 与 `#[on]` 订阅，支持本机单次、全进程广播与 `durable` 持久投递 | [EVENT 合同](event/docs/EVENT.md) |
| [`resident`](resident/README.md) | `kxed-resident` | 按业务 ID 在集群内单实例串行执行的有状态常驻实体，内置 HRW 放置、quorum 接管门控与存储 `fence` | [RESIDENT 合同](resident/docs/RESIDENT.md) |
| [`presence`](presence/README.md) | `kxed-presence` | 在线连接与用户 `Uid` 路由表、在线状态查询、房间成员汇总与实时进出元数据同步 | [PRESENCE 合同](presence/docs/PRESENCE.md) |

## 分层与依赖方向

```mermaid
flowchart LR
    core["kxed-core"] --> procedure["kxed-procedure"]
    macros["kxed-macros"] --> procedure
    core --> task["kxed-task"]
    macros --> task
    core --> event["kxed-event"]
    fabric["kxed-fabric"] --> event
    macros --> event
    core --> resident["kxed-resident"]
    fabric --> resident
    macros --> resident
    core --> presence["kxed-presence"]
    fabric --> presence
    macros --> presence
```

| 层级 | 位置 | 职责与依赖边界 |
| --- | --- | --- |
| 契约内核 | [`crates/core`](../crates/core/README.md) | 定义 `Plugin`、`AppCtx`、`AppErr`、`CallFailure`、配置仓库与底层 SPI，不依赖任何能力包或 `kxed-fabric` |
| 集群传输层 | [`crates/fabric`](../crates/fabric/README.md) | 提供 gossip 成员发现、加密 TCP 会话网格、HRW 放置视图与有界 `tell` / `ask` 通道，仅依赖 `kxed-core` |
| 内置能力层 | `capabilities/*` | 各自独立实现业务状态机与 `Plugin` 生命周期，可由 `PluginManager` 单独组装，严禁反向依赖 `kxed` 主包 |
| 应用主包 | [`crates/kxed`](../crates/kxed/README.md) | 默认挂载五个能力包并完成跨能力接线（如为 `kxed-task` 注入 `TaskRouteAdapter`、将 `durable` 事件投递为持久任务） |

`kxed-task` 不依赖 `kxed-fabric`：持久模式下多进程直接通过共享数据库或 Redis 原子协调；亲和转发、跨进程控制查询与显式内存模式下的 `CronPlacement` 均经 `capabilities/task/src/host/routing.rs` 的 SPI 由上层注入。完整架构见 [仓库布局](../docs/LAYOUT.md)。
