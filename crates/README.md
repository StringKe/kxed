# crates

这里是 kxed 的契约内核与 facade。判据是不实现 `Plugin`：`kxed-core` 定义 Plugin SPI 与 pipeline 合同，`kxed-fabric` 是 N=1 与 N>1 共用的执行 substrate，`kxed-macros` 只做声明展开，`kxed` 是默认 assembly 与 re-export 的 facade。

默认 assembly 必装的 capability Plugin 在 [`capabilities/`](../capabilities/README.md)，optional facade feature 选入的官方 plugin 在 [`plugins/`](../plugins/README.md)。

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
| `macros` | `kxed-macros` | `task`、`dispatch`、`event`、`on`、`resident` 和 `handles` macros |
| `smoke` | `kxed-smoke` | facade HTTP runtime 的真实进程 smoke binary 与其进程测试 |

目录名通常等于 package 名去掉 `kxed-`；facade 的目录和 package 都叫 `kxed`。

topic membership、`push` 与 `broadcast` 在 facade 的 `topic/` 与 `events.rs` 上实现，只消费 `kxed-presence` 的 uid route 与 sink。

facade 私有默认 assembly 始终把 Presence、Event、Resident、Task、runtime view、Mailbox 和 Transport 注册到同一个 PluginManager。typed config 只改变 execution、scheduling 和公开连接 capability；所有已链接的声明仍统一校验。HTTP、WebSocket、业务 TCP 与业务 UDP 属于 Transport Plugin。业务与官方 Plugin 也通过 `App::plugin(...)` 进入同一 dependency graph、readiness、managed task 和逆序 shutdown。

官方 `auth`、`authz`、`cache`、`redis`、`seaorm`、`search`、`security`、`session` 与 `templates` integration plugin，以及 Server-Driven UI framework `livecell`（组件 runtime `kxed-livecell`、基础组件 `kxed-livecell-sdui`、应用层 `kxed-livecell-fly` 与 host adapter `kxed-plugin-livecell`）实现在顶层 [`plugins/`](../plugins/README.md)。应用既可以直接依赖这些独立 package，也可以通过 `kxed` features（如 `livecell`）和 `kxed::plugins::*` 便利 re-export 使用。

当前产品性能门禁位于顶层 [`benchmark/`](../benchmark/README.md)，直接链接当前代码并共享根 `Cargo.lock`。完整职责、约束与验证见 [`LAYOUT.md`](../docs/LAYOUT.md)、[`SPEC.md`](../docs/SPEC.md) 和 [`BENCH.md`](../docs/BENCH.md)。
