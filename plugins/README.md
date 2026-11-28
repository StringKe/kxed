# 官方插件总表

官方插件默认不编入二进制。应用按需在 `Cargo.toml` 中开启主包 `kxed` 的对应 feature，并在 `App` 上调用 `.plugin(..)` 显式注册。

## 快速接入

在 `Cargo.toml` 开启所需能力对应的主包 feature：

```toml
[dependencies]
kxed = { version = "0.0.1-alpha", features = [
    "security",
    "session",
    "auth",
    "seaorm-sqlite",
    "cache",
] }
```

在 `src/main.rs` 注册插件并在业务契约中直接取用句柄：

<!-- 不编译：应用侧经 kxed 主包组合官方插件示例 -->
```rust,ignore
use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::cache::CachePlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::prelude::*;

#[query(name = "profile.me", get = "/api/me")]
async fn me(ctx: &AppCtx) -> Result<String, AppErr> {
    let who = ctx.require_identity().await?;
    Ok(who.subject().to_owned())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
        .plugin(CachePlugin::new())
        .run()
        .await
}
```

Integration Plugin 接入统一的拓扑依赖、就绪探针（readiness）与优雅退出生命周期；Livecell 的引擎、SDUI 组件与 Fly 后台则是独立库，经宿主适配层挂入应用。

## Integration Plugin

| 包 | facade feature | 用途 |
| --- | --- | --- |
| [kxed-plugin-auth](auth/README.md) | `auth`、`auth-session`、`auth-sqlite/postgres/mysql` | 服务端可撤销 token 与 cookie session、内建账户表、两步验证、可选 JWT 与有界 Argon2id |
| [kxed-plugin-authz](authz/README.md) | `authz` | 按 guard 隔离的多租户路径级 RBAC，支持 default deny 与 deny 优先覆盖 |
| [kxed-plugin-cache](cache/README.md) | `cache`、`cache-redis` | 统一 `Cache` 句柄，支持 Moka 进程内缓存或 Redis 集群共享缓存、标签失效、有序集合与互斥锁 |
| [kxed-plugin-consensus](consensus/README.md) | `consensus` | 复制状态机与 Raft 共识插件，支持单机直通与多节点 Raft 集群、顺序追加 WAL、快照压缩、ReadIndex 线性一致读与平滑切主 |
| [kxed-plugin-device-lease](device-lease/README.md) | `device-lease` | 单账号多端排他操作权租约，支持获取、续期与抢占踢下线 |
| [kxed-plugin-draw](draw/README.md) | `draw` | 无状态公平随机工具库：操作系统随机源无偏洗牌、不放回抽取与 blake3 承诺揭示（commit-reveal） |
| [kxed-plugin-features](features/README.md) | `features`（驱动由 `seaorm-*` 选择） | 功能开关与灰度放量，支持按主体稳定分桶、数据库动态覆盖与路由门禁 |
| [kxed-plugin-http-client](http-client/README.md) | `http-client` | 受请求与任务剩余期限约束的出站 HTTP 连接池，内置 SSRF 防护、状态码映射与测试替身 `HttpFake` |
| [kxed-plugin-i18n](i18n/README.md) | `i18n` | HTTP 多语言协商与校验错误翻译；底层 Fluent 目录库 [kxed-i18n](i18n/catalog/README.md) 与 Livecell 共用 |
| [kxed-plugin-inspect](inspect/README.md) | `inspect` | 最近请求摘要、SQL 形状耗时与告警日志的进程内环形缓冲，支持运维端口查询、`POST /inspect/mcp` 自省与 Fly 面板展示 |
| [kxed-plugin-ip](ip/README.md) | `ip`、`ip-update` | 本地 MMDB 库的国家、地区与 ASN 查询、国家路由门禁，以及校验后原子热更新 |
| [kxed-plugin-ledger](ledger/README.md) | `ledger`、`ledger-sql` | 面向金融、游戏与虚拟币的 Sans-I/O 复式账本引擎、分片攒批运行时、多后端存储与局内子账本 |
| [kxed-plugin-notify](notify/README.md) | `notify`（驱动由 `seaorm-*` 选择） | 业务同事务站内信与 outbox 异步多通道投递，带租约抢占、死信队列与运维命令 |
| [kxed-plugin-object-store](object-store/README.md) | `object-store` | S3 兼容存储与本地目录客户端，支持流式上传、签名 URL、分段读写、多盘镜像与图片变体 |
| [kxed-plugin-openapi](openapi/README.md) | `openapi` | 自动导出对外 Procedure 的 OpenAPI 3.1 与 AsyncAPI 文档，可合入原生路由并挂载在线调试页 |
| [kxed-plugin-reliable-push](reliable-push/README.md) | `reliable-push`、`reliable-push-redis`、`cluster-backends` | `delivery = reliable` 订阅的序号分配与断线补发日志，支持内存或 Redis 后端 |
| [kxed-plugin-redis](redis/README.md) | `redis`、`redis-tls`、`redis-tls-ring`、`redis-sentinel`、`redis-replicas`、`redis-unix-sockets`、`cluster-backends` | Fred 连接池、超时控制、自动重连与健康探针，为 Session、Cache、限流与业务命令提供共享连接 |
| [kxed-plugin-rpc-java](rpc-java/README.md) | `rpc-java` | 注册 `./app rpc java` 子命令，从契约描述生成单文件 Java 21 类型化客户端 |
| [kxed-plugin-rpc-php](rpc-php/README.md) | `rpc-php` | 注册 `./app rpc php` 子命令，从契约描述生成单文件 PHP 8.2 PSR-18 客户端 |
| [kxed-plugin-rpc-ts](rpc-ts/README.md) | `rpc-ts` | 注册 `./app rpc ts` 子命令，从契约描述生成零依赖 TypeScript 客户端 `kxed-rpc.ts` |
| [kxed-plugin-rpc-grpc](rpc-grpc/README.md) | `rpc-grpc` | 为对外 Procedure 自动生成 protobuf 描述符并挂载动态编解码的 gRPC 服务 |
| [kxed-plugin-rpc-mcp](rpc-mcp/README.md) | `rpc-mcp` | 将对外查询与变更 Procedure 自动导出为 `POST /mcp` 上的 MCP 工具服务 |
| [kxed-plugin-seaorm](seaorm/README.md) | `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite`、`seaorm-migration`、`seaorm-time`、`seaorm-decimal`、`seaorm-object-store` | SeaORM 连接池、串行迁移、读写分离、事务重试、分页与附件列；过程宏 `#[audit]`、`#[tenant]`、`#[lock_version]` 由 [kxed-plugin-seaorm-macros](seaorm/macros/README.md) 提供 |
| [kxed-plugin-search](search/README.md) | `search`（外部引擎 `search-elasticsearch`、`search-opensearch`、`search-clickhouse`、`search-lake`、`search-meilisearch`、`search-typesense`） | 业务数据的全文检索、聚合分析与基于 outbox 的异步索引同步 |
| [kxed-plugin-security](security/README.md) | `security`、`security-redis` | Host 白名单、HTTPS 跳转、请求体上限、CORS、CSRF、WebSocket Origin 与全局/路由/主体限流 |
| [kxed-plugin-session](session/README.md) | `session`、`session-redis`（数据库存储由 `seaorm-*` 选择） | Cookie 会话管理、闪存回显、同步器 CSRF 令牌与会话并发锁，服务端仅存会话 ID 摘要 |
| [kxed-plugin-settings](settings/README.md) | `settings`（驱动由 `seaorm-*` 选择；同开 `livecell-fly` 带设置页） | 乐观锁持久化的运行期动态设置组与多进程定期刷新；派生宏由 [kxed-plugin-settings-macros](settings/macros/README.md) 提供 |
| [kxed-plugin-state-machine](state-machine/README.md) | `state-machine`、`state-machine-redis`（数据库存储由 `seaorm-*` 选择） | 扁平持久化业务状态机，支持 Guard、异步回调、CAS 并发控制、幂等重放、审计历史与可插拔存储适配器 |
| [kxed-plugin-templates](templates/README.md) | `templates`、`templates-autoreload` | MiniJinja 服务端 HTML 模板渲染、错误页定制与开发期热重载 |
| [kxed-plugin-livecell](livecell/plugin/README.md) | `livecell`、`livecell-sdui`、`livecell-fly`、`livecell-object-store` | Livecell 页面 HTTP/WebSocket 传输、跨节点转发、多语言、静态资产与 Fly 账户路由宿主 |

Feature 组合与激活规则：

- **自动隐含关系**：`authz` 隐含 `auth`；`session-redis`、`security-redis`、`cache-redis` 隐含 `redis`（`cache-redis` 另隐含 `cache`）；`auth-session` 与 `livecell-fly` 隐含 `session`。
- **集群后端一键开启**：`cluster-backends` 同时打开 `redis` 与 `task-redis`，并为已选入的 `session`、`cache`、`security`、`reliable-push` 启用 Redis 存储后端。
- **显式注册原则**：开启 Cargo feature 只编译代码，不会自动建连或挂载中间件，必须在 `App` 上调用 `.plugin(..)` 才会运行。完整定义见 [facade manifest](../crates/kxed/Cargo.toml)。

部分 feature 会引入底层密码学实现，供应链审计与构建环境按下表准备：

| facade feature | 密码学后端 | 说明 |
| --- | --- | --- |
| `auth`、`auth-session`、`authz`、`livecell-fly` | ring | 为 jsonwebtoken 安装 ring `CryptoProvider`，与 TLS 共用同一套实现，见 [Auth README](auth/README.md#feature-与密码学后端) |
| `redis-tls` | aws-lc-rs | Redis TLS 的 rustls provider；若全栈只保留 ring 请改用 `redis-tls-ring` |
| `redis-tls-ring` | ring | Redis TLS 的 ring provider；与 `redis-tls` 同时开启时优先使用 ring |
| `seaorm-*` | ring | 随 sea-orm 的数据库 TLS 依赖编入 |
| `tls` | aws-lc-rs | 进程内 HTTPS 终止的 rustls provider；与 `tls-ring` 同开时仍用 aws-lc-rs |
| `tls-ring` | ring | 进程内 HTTPS 终止只编入 ring |

Redis 插件在构造 TLS 配置时显式传入所选 provider，不抢占进程级默认 `CryptoProvider`，因此两套后端并存时启动不会 panic。

## Livecell 分层

| 包 | facade feature | 所有权 |
| --- | --- | --- |
| [kxed-livecell](livecell/engine/README.md) | `livecell` | 组件状态生命周期、HTML 渲染、字段状态存储、差分协议与浏览器端运行时 |
| [kxed-livecell-sdui](livecell/sdui/README.md) | `livecell-sdui` | 表单字段、数据表格、分页、交互动作、详情卡片、导航布局与设计主题 |
| [kxed-livecell-fly](livecell/fly/README.md) | `livecell-fly`、`livecell-fly-seaorm` | 多租户后台面板、Resource CRUD、关联子表、自定义动作与可选 SeaORM 数据服务 |

```mermaid
flowchart RL
    fly["kxed-livecell-fly（Resource / 后台面板）"] --> sdui["kxed-livecell-sdui（表单 / 表格 / 布局）"] --> engine["kxed-livecell（组件状态 / 差分协议）"]
    adapter["kxed-plugin-livecell（宿主适配层）"] --> engine
    adapter -. "可选 sdui / fly feature" .-> fly
```

三层核心库均不依赖 `kxed-core` 或 `kxed-fabric`。宿主适配层 `kxed-plugin-livecell` 负责将引擎、SDUI 与 `FlyAccountPlugin` 挂入 kxed 生命周期。从零构建管理后台可从 [Fly 教程](livecell/fly/docs/FLY-GUIDE.md) 开始。

## 经 facade 使用

业务应用只需依赖主包 `kxed`。各插件目录内的可编译 doctest 因位于子 crate 内而书写 `kxed_core` 与 `kxed_plugin_*`，在业务应用中按下表替换为 `kxed` 主包路径即可（指向完全相同的类型）：

| 主包 `kxed` 标准写法（推荐） | 子 crate 内部 doctest 写法 |
| --- | --- |
| `use kxed::prelude::*;`（已含 `AppCtx`、`AppErr`、`PageQuery` 及各插件的 `AppCtx*` 扩展 trait） | `use kxed_core::{AppCtx, AppErr, ..};` 加各插件 `AppCtx*` trait |
| `kxed::plugins::<name>::X`（目录连字符换下划线，如 `kxed::plugins::object_store::ObjectStorePlugin`） | `kxed_plugin_<name>::X` |
| `#[kxed::audit]`、`#[kxed::tenant]`、`use kxed::tenant::*` | `kxed_plugin_seaorm::{audit, tenant}` |
| `use kxed::plugins::seaorm::sea_orm::{self, ..};` | `kxed_plugin_seaorm::sea_orm` |
| `kxed::http::extract::{validation_error, Form}`（`validation_error` 需 `validate` feature） | `kxed_core::{validation_error, Form}` |
| `[dev-dependencies]` 开启 `testing` 后的 `kxed::plugins::seaorm::testing::*`、`kxed::plugins::http_client::HttpFake` | 子 crate 开启 `testing` 后的同名模块 |

主包重导出的完整符号清单见 [`crates/kxed/src/plugins/`](../crates/kxed/src/plugins/mod.rs)。未列入主包重导出的底层扩展接口可直接依赖对应子 crate。

## 扩展与验证

官方与第三方插件只依赖 `kxed-core`，不反向依赖 `kxed` 或 `kxed-fabric`。目录分层见 [仓库布局](../docs/LAYOUT.md)，自定义插件开发步骤见 [Plugin 指南](../crates/core/docs/PLUGIN.md)，组合演示见 [plugin-stack](../examples/plugin-stack/README.md)。
