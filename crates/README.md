# crates

这里是 kxed framework kernel 与 facade 的源码树。`kxed` 是官方默认组合与便利 facade；各 capability package 也可以被应用和第三方 plugin 直接依赖、组合或替换。

## 依赖方向

```text
application / examples
        |-- convenience -> kxed facade -> default capabilities
        `-- direct -> kxed-core / capability crates
                      official / third-party plugins
```

Fabric 是 N=1 与 N>1 共同使用的底层 substrate，不是 N>1 专用模式，也不是 Plugin。N=1 的本机操作走 bounded mailbox；增加相同 binary 后，Fabric 才为显式跨进程操作建立私网 session。`FabricKernel` 在 Plugin lifecycle 前启动，在全部 Plugin 停止后最后关闭。

## Package 职责

| 目录 | Package | 所有权 |
|---|---|---|
| `core` | `kxed-core` | Config Repository、Plugin SPI、request pipeline、health、lifecycle 与测试 harness |
| `kxed` | `kxed` | 应用 facade、App、Running、私有默认 assembly、协议 API、官方 Plugin re-export 与 prelude |
| `fabric` | `kxed-fabric` | bounded mailbox、membership、session、codec、credit、ask/ack、shutdown substrate 与 HRW/Pinned 放置候选集、quorum 判定内核 |
| `event` | `kxed-event` | typed Event registry、bounded fan-out 和 Event lifecycle |
| `task` | `kxed-task` | 唯一 Task capability：registry、trigger、queue、Cron（owner 判定经 `CronPlacement` SPI 由 facade 注入）、Map、result 与 drain |
| `presence` | `kxed-presence` | uid route、connection binding、canonical owner 收敛与 outbound sink |
| `resident` | `kxed-resident` | 有状态长期实体的声明、HRW 放置、进程级租约、接管门控与跨进程 call/notify |
| `macros` | `kxed-macros` | `task`、`dispatch`、`event`、`on`、`local` 和 `resident` macros |
| `smoke` | `kxed-smoke` | facade HTTP runtime smoke 与 axum 对照 binary |

目录名通常等于 package 名去掉 `kxed-`；facade 的目录和 package 都叫 `kxed`。

topic membership、`push` 与 `broadcast` 在 facade 的 `topic/` 与 `events.rs` 上实现，只消费 `kxed-presence` 的 uid route 与 sink。

facade 私有默认 assembly 始终把 Presence、Event、Resident、Task、runtime view、Mailbox 和 Transport 注册到同一个 PluginManager。typed config 只改变 execution、scheduling 和公开连接 capability；所有已链接的声明仍统一校验。HTTP、WebSocket、业务 TCP 与业务 UDP 属于 Transport Plugin。业务与官方 Plugin 也通过 `App::plugin(...)` 进入同一 dependency graph、readiness、managed task 和逆序 shutdown。

官方 `auth`、`authz`、`cache`、`redis`、`seaorm`、`security` 与 `session` integration plugin，以及 Server-Driven UI framework `livewire`（组件 runtime `kxed-livewire` 与 schema 层 `kxed-livewire-sdui`，非 integration plugin）实现在顶层 [`plugins/`](../plugins)。应用既可以直接依赖这些独立 package，也可以通过 `kxed` features（如 `livewire`）和 `kxed::plugins::*` 便利 re-export 使用。

当前产品性能门禁位于顶层 [`benchmark/`](../benchmark/README.md)，直接链接当前代码并共享根 `Cargo.lock`。完整职责、约束与验证见 [`LAYOUT.md`](../docs/LAYOUT.md)、[`SPEC.md`](../docs/SPEC.md) 和 [`BENCH.md`](../docs/BENCH.md)。
