# capabilities

这里是 kxed 默认 assembly 必装的 capability Plugin。判据有两条：package 实现 `kxed_core::Plugin`，并且 facade 的私有默认 assembly 无条件注册它，不受 feature 控制。

四个 package 与 optional plugin 走完全相同的 lifecycle：同一个 `PluginManager`、同一份 dependency graph、同一套 readiness 与逆序 shutdown。区别只在选择时机，不在机制。typed config 只改变 execution、scheduling 和公开连接 capability，不改变是否注册。

## Package 职责

| 目录 | Package | 所有权 |
|---|---|---|
| [task](task/README.md) | `kxed-task` | Task、Cron、Map、MapReduce 的接纳、执行、持久状态、恢复与退出；存储由应用配置 |
| `event` | `kxed-event` | typed Event registry、bounded fan-out 和 Event lifecycle |
| `presence` | `kxed-presence` | uid route、connection binding、canonical owner 收敛与 outbound sink |
| `resident` | `kxed-resident` | 有状态长期实体的声明、HRW 放置、进程级租约、接管门控与跨进程 call/notify |

## 依赖方向

```text
kxed-core + kxed-macros <- kxed-task
kxed-core + kxed-fabric + kxed-macros <- kxed-event / kxed-resident
kxed-core + kxed-fabric <- kxed-presence
```

`kxed-task` 不依赖 `kxed-fabric`。Task 的 Fabric 接线经 `kxed-core` SPI（`capabilities/task/src/host/routing.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入，给 `capabilities/task/Cargo.toml` 添加 `kxed-fabric` 是被禁止的。

capability crate 一律不反向依赖 facade `kxed`。应用可以绕过 facade 直接依赖单个 package，自行组合或替换。

契约内核与 facade 在 [`crates/`](../crates/README.md)，optional facade feature 选入的官方 plugin 在 [`plugins/`](../plugins)。完整所有权表见 [`LAYOUT.md`](../docs/LAYOUT.md)。

Task 的存储、租约、计划与图恢复见 [存储协议](task/STORAGE.md)。显式内存模式的 Cron 放置通过 facade 注入 `CronPlacement`，持久 Cron 通过共享存储事务协调。
