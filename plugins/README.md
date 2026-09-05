# plugins

这里是独立发布的官方 package。判据是不进默认 assembly：应用要么直接依赖它，要么打开对应的 `kxed` facade feature 才会得到它。

它们与 [`capabilities/`](../capabilities/README.md) 的四个 capability 走完全相同的 lifecycle：同一个 `PluginManager`、同一份 dependency graph、同一套 readiness 与逆序 shutdown。区别只在选择时机，不在机制。

每个 package 都可以脱离 `kxed` facade 单独依赖、与第三方 plugin 组合或整体替换。

## Package 职责

| 目录 | Package | facade feature | 所有权 |
|---|---|---|---|
| `auth` | `kxed-plugin-auth` | `auth` | 基于 `jsonwebtoken` 与 RustCrypto Argon2 的 authentication |
| `authz` | `kxed-plugin-authz` | `authz` | 基于 Casbin cached domain RBAC 的 authorization：default deny、deny override 与 HTTP authorization stage |
| `cache` | `kxed-plugin-cache` | `cache` | 基于 Moka 的有界本地 cache，容量与 expiry 由 typed 配置控制 |
| `redis` | `kxed-plugin-redis` | `redis` | 基于 Fred 的 Redis 与 Valkey 客户端：pool、timeout、reconnect、health probe 与 shutdown |
| `seaorm` | `kxed-plugin-seaorm` | `seaorm-postgres` / `seaorm-mysql` / `seaorm-sqlite` | SeaORM connection pool 的 startup、health probe 与 graceful close |
| `security` | `kxed-plugin-security` | `security` | Tower HTTP 组件：body limit、timeout、CORS、sensitive header、security response header、有界 rate limit，同时覆盖 HTTP 与独立 WebSocket graph |
| `session` | `kxed-plugin-session` | `session-memory` / `session-redis` | Tower Sessions 接入 lifecycle 与 `HttpStage::Session` |
| `livewire/engine` | `kxed-livewire` | `livewire` | SDUI 组件 runtime：component lifecycle、类型化 HTML 构建、版本化 wire protocol、字段值存储、session notification、topic push、资产三层解析、内嵌 browser assets |
| `livewire/sdui` | `kxed-livewire-sdui` | `livewire-sdui` | SDUI schema 层：`Schema` 契约、字段与编辑器、布局、动作、表格、只读详情、仪表盘、通知、面板骨架与导航、Resource 契约、账户域与 `ElementKind` 主题槽位 |

`redis` 与 `seaorm` 的 feature 有多个变体，分别选择 TLS 后端与数据库驱动，完整列表见 `crates/kxed/Cargo.toml`。

## livewire 是 framework 不是 integration plugin

其余七个 package 是把成熟生态库接进 kxed lifecycle 的 integration plugin。`kxed-livewire` 与 `kxed-livewire-sdui` 不是：它们组成一个独立的 Server-Driven UI framework，UI 结构、内容和行为由服务端 Rust 定义，浏览器只做 morph 与事件回传。

两层的依赖方向是 `kxed-livewire` <- `kxed-livewire-sdui`。runtime 层不认识任何字段或布局类型。只写自有 HTML 的应用可以只依赖 runtime 层。

facade feature `livewire` 只选 runtime，`livewire-sdui` 隐含 `livewire` 并追加 schema 层。

## 依赖方向

```text
kxed-core <- 官方与第三方 plugin
官方 plugin <- optional facade feature
```

官方 plugin 至多依赖 `kxed-core`、成熟生态库与官方 plugin 的前向依赖，绝不反向依赖 `kxed` 或 `kxed-fabric`。`kxed-livewire` 连 `kxed-core` 都不依赖。

完整所有权表见 [`LAYOUT.md`](../docs/LAYOUT.md)，livewire 的边界与 browser 工具链见 [`LIVEWIRE.md`](../docs/LIVEWIRE.md)。
