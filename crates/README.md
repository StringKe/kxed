# 内核、传输层与应用主包（Crates）

本目录存放 kxed 的底层契约内核、过程宏、多实例传输层与应用主包（facade）。日常开发业务应用时只需依赖 `kxed` 主包；编写独立插件或底层扩展时按需依赖 `kxed-core`。

6 大核心运行时能力位于 [`crates/runtime/`](runtime/README.md)，30 个按 feature 选装的官方插件位于 [`crates/plugins/`](plugins/docs/README.md)，服务端驱动界面栈位于 [`crates/livecell/`](livecell/README.md)。

## 依赖方向

```mermaid
flowchart LR
    app["业务应用 / 示例"] -->|"日常开发"| facade["kxed 主包"]
    facade --> caps["运行时能力包 (kxed-runtime)"]
    app -->|"编写独立插件"| direct["kxed-core · 官方与第三方插件"]
```

## 子包职责一览

| 目录 | Package | 核心职责 |
| --- | --- | --- |
| [`kxed`](kxed/README.md) | `kxed` | 应用主包：导出 `App`、`Running`、`prelude`、协议 API 与官方插件重导出，完成默认能力装配 |
| [`core`](core/README.md) | `kxed-core` | 契约内核：配置仓库、`Plugin` 生命周期 SPI、HTTP / WebSocket 请求流水线、健康度与测试夹具 |
| [`runtime`](runtime/README.md) | `kxed-runtime` | 统一运行时：集群 Fabric 传输与成员发现、Procedure、Task、Event、Presence 与有状态 Resident |
| [`livecell`](livecell/README.md) | `kxed-livecell` | 服务端驱动界面栈：组件运行时引擎、SDUI 通用组件库与 Fly 多租户管理后台 |
| [`plugins`](plugins/docs/README.md) | `kxed-plugins` | 30 个按 Cargo feature 选装的官方插件集合（数据库、缓存、认证授权、搜索、对象存储、协议桥接等） |
| [`macros`](macros/README.md) | `kxed-macros` | 过程宏实现：`#[kxed::main]`、Procedure / Task / Event / Resident 属性宏及 `Validate`、`ConfigSection`、`CallFailure`、`Command` 派生宏 |
| [`duration`](duration/README.md) | `kxed-duration` | 时长与时刻文本编解码：供编译期宏属性与运行期配置共用 `1h 30m`、`500ms` 等对称解析与格式化 |
| [`i18n`](i18n/README.md) | `kxed-i18n` | 文案目录与语言协商核心：供 HTTP 与 Livecell 共用的 Fluent `.ftl` 翻译与 BCP 47 协商 |
| [`smoke`](smoke/README.md) | `kxed-smoke` | 真实子进程冒烟套件：验证信号停机、故障回滚、配置预检与 CLI 退出码（不对外发布） |

架构与组装边界：

- **默认装配与统一生命周期**：`kxed` 主包默认挂载 `kxed-runtime` 内的六大核心能力（见 [SPEC 第 3.1 节](../docs/SPEC.md#31-plugin-系统)），并在 `topic/` 与 `events/` 中基于 `kxed-runtime` 实现 `push` 与 `broadcast`；业务与官方插件通过 `App::plugin(..)` 接入同一张依赖图与逆序停机流程。
- **插件与性能门禁位置**：数据库、缓存、认证授权、检索与官方插件位于 [`crates/plugins/`](plugins/docs/README.md)，Livecell / SDUI / Fly 位于 [`crates/livecell/`](livecell/README.md)；全链路性能门禁位于 [`benchmark/`](../benchmark/README.md)。完整目录规范见 [`LAYOUT.md`](../docs/LAYOUT.md)。
