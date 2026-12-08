# 官方插件接入指南

在 `Cargo.toml` 为主包 `kxed` 开启所需 feature。需要加入应用生命周期的插件，还须在 `App` 上用 `.plugin(..)` 注册。公平随机等纯函数模块开启 feature 后即可调用。

可在[官网插件目录](https://kxed.dev/plugins)按用途浏览，或在下方对照完整 feature、依赖和导入路径。

## 快速接入

在 `Cargo.toml` 开启所需能力对应的主包 feature：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "security",
    "session",
    "auth",
    "seaorm-sqlite",
    "cache",
] }
```

在应用入口注册插件并在业务契约中直接取用句柄：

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

Integration Plugin 接入统一的依赖顺序、就绪探针和优雅退出流程。上方示例启用了 `AuthPlugin::new().with_accounts()` 与 `SessionPlugin`，启动前需在配置中提供 `database.url` 与 `app.key`（可通过 `<app> setup --keygen` 生成），否则 `config check` 与启动预检会前置拦截。Livecell 的引擎、SDUI 组件与 Fly 后台由独立库提供，经 Livecell 宿主接入应用。

## Integration Plugin

### 身份与安全

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [认证（`auth`）](AUTH-README.md) | `auth`、`auth-session`、`auth-oauth`、`auth-sqlite/postgres/mysql` | 服务端可撤销 token 与 cookie session、内建账户表、两步验证、OAuth2/OIDC 与第三方绑定、可选 JWT 与有界 Argon2id |
| [授权（`authz`）](AUTHZ.md) | `authz` | 按 guard 隔离的多租户路径级 RBAC，支持 default deny 与 deny 优先覆盖 |
| [会话管理（`session`）](SESSION.md) | `session`、`session-redis`（数据库存储由 `seaorm-*` 选择） | 支持内存、Redis、数据库与 AEAD 加密 Cookie 会话、闪存回显、同步器 CSRF 令牌与并发锁，服务端仅存会话 ID 摘要 |
| [一次性验证码（`otp`）](OTP.md) | `otp` | 基于缓存的独立通用一次性验证码与高熵令牌服务，支持纯数字、字母数字与自定义字符集、域隔离、冷却限频与并发防双花 |
| [安全防护（`security`）](SECURITY.md) | `security`、`security-redis` | Host 白名单、HTTPS 跳转、请求体上限、CORS、CSRF、WebSocket Origin 与全局/路由/主体限流 |
| [设备识别（`device`）](DEVICE.md) | `device`、`device-update` | 离线解析 `User-Agent` 与 `Sec-CH-UA*` Client Hints，内置预编译规则与有界 LRU 缓存，支持外部 JSON 规则快照校验热更新 |
| [设备排他租约（`device-lease`）](DEVICE-LEASE.md) | `device-lease` | 单账号多端排他操作权租约，支持获取、续期与抢占踢下线 |
| [IP 查询（`ip`）](IP.md) | `ip`、`ip-update` | 本地 MMDB 库的国家、地区与 ASN 查询、国家路由门禁，以及校验后原子热更新 |

### 数据与文件

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [关系数据库（`seaorm`）](SEAORM.md) | `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite`、`seaorm-migration`、`seaorm-time`、`seaorm-decimal`、`seaorm-object-store` | SeaORM 连接池、串行迁移、读写分离、事务重试、分页与附件列；过程宏 `#[audit]`、`#[tenant]`、`#[lock_version]` 由 [kxed-macros](../../macros/README.md) 提供 |
| [Redis（`redis`）](REDIS.md) | `redis`、`redis-tls`、`redis-tls-ring`、`redis-sentinel`、`redis-replicas`、`redis-unix-sockets`、`cluster-backends` | Fred 连接池、超时控制、自动重连与健康探针，为 Session、Cache、限流与业务命令提供共享连接 |
| [缓存（`cache`）](CACHE.md) | `cache`、`cache-sql`、`cache-redis`、`cache-http` | 统一 `Cache` 句柄，支持 Moka 进程内缓存、SeaORM SQL 共享缓存或 Redis/Valkey 集群共享缓存、标签失效、有序集合、互斥锁与防投毒匿名整页响应缓存 |
| [检索与分析（`search`）](SEARCH.md) | `search`（外部引擎 `search-elasticsearch`、`search-opensearch`、`search-clickhouse`、`search-lake`、`search-meilisearch`、`search-typesense`） | 业务数据的全文检索、聚合分析与基于 outbox 的异步索引同步 |
| [对象存储（`object-store`）](OBJECT-STORE.md) | `object-store`、`object-store-tus` | S3 兼容存储与本地目录客户端，支持流式上传、签名 URL、分段读写、多盘镜像、图片变体与 TUS 1.0 断点续传协议 |
| [电子表格（`spreadsheet`）](SPREADSHEET.md) | `spreadsheet`、`spreadsheet-xlsx` | 统一 CSV/XLSX 模式声明、标准模板下载、Zip Bomb 与公式注入防护、双事务导入回执、流式导出与 Fly 后台适配 |

### 业务规则与数据处理

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [持久化状态机（`state-machine`）](STATE-MACHINE.md) | `state-machine`、`state-machine-redis`、`cluster-backends`（数据库存储由 `seaorm-*` 选择） | 扁平持久化业务状态机，支持 Guard、异步回调、CAS 并发控制、幂等重放、审计历史与可插拔存储适配器 |
| [复式账本（`ledger`）](LEDGER.md) | `ledger`、`ledger-sql` | 面向金融、游戏与虚拟币的 Sans-I/O 复式账本引擎、分片攒批运行时、多后端存储与局内子账本 |
| [分布式共识（`consensus`）](CONSENSUS.md) | `consensus` | 复制状态机与 Raft 共识插件，支持单机直通与多节点 Raft 集群、顺序追加 WAL、快照压缩、ReadIndex 线性一致读与平滑切主 |
| [增量预聚合（`rollups`）](ROLLUPS.md) | `rollups`（驱动由 `seaorm-*` 选择） | 基于 SeaORM 派生宏的 5 分钟刻度增量预聚合引擎，支持四库一致快照、逐格 Diff、单一水位线发布、写入护栏与跨服务事实流 |
| [攒批管道（`batch-ingest`）](BATCH-INGEST.md) | `batch-ingest`、`batch-ingest-redis`、`cluster-backends` | 协议无关多管道有界攒批引擎，支持三触发刷批、双水位背压、毒丸二分隔离、停机有界排空与 Redis Streams 崩溃接管 |
| [公平随机（`draw`）](DRAW.md) | `draw` | 无状态公平随机工具库：操作系统随机源无偏洗牌、不放回抽取与 blake3 承诺揭示（commit-reveal） |

### 通知与外部服务

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [通知（`notify`）](NOTIFY.md) | `notify`、`notify-webpush`、`notify-fcm`（驱动由 `seaorm-*` 选择） | 业务同事务站内信与 outbox 异步多通道投递（含内置 `HttpChannel`、`SmtpChannel`、`WebPushChannel` 与 `FcmChannel`），带租约抢占、失效订阅丢弃、死信队列与运维命令 |
| [邮件客户端（`mail`）](MAIL.md) | `mail` / `mail-imap` / `mail-pop3` | 异步 SMTP（多账号与 `XOAUTH2`）、IMAP4rev1（`UID` 增量与 `IDLE`）与 POP3 客户端（rustls + ring），含入站 MIME 解析、对象存储附件与测试替身 |
| [可靠补发（`reliable-push`）](RELIABLE-PUSH.md) | `reliable-push`、`reliable-push-sql`、`reliable-push-redis`、`cluster-backends` | `delivery = reliable` 订阅的序号分配与断线补发日志，支持内存、SQL（SQLite/PostgreSQL/MySQL/TiDB）或 Redis/Valkey 后端 |
| [出站 HTTP（`http-client`）](HTTP-CLIENT.md) | `http-client` | 受请求与任务剩余期限约束的出站 HTTP 连接池，内置 SSRF 防护、状态码映射与测试替身 `HttpFake` |
| [内网双向互联（`mesh`）](MESH.md) | `mesh` | 多 kxed 应用间基于全双工 WebSocket 的对等互联，支持同步 RPC、异步通知、全实例扇出、双向实时流、PSK 轮转与滚动排水切流 |
| [跨服务领域事件（`domain_events`）](DOMAIN-EVENTS.md) | `domain-events`、`domain-events-sql`、`domain-events-mesh` | 业务同事务 Outbox、多实例租约 Relay、死信重投、Mesh 跨服务扇出、幂等 Inbox、乱序版本水位裁决与历史事件重放 |

### API 与客户端

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [OpenAPI 文档（`openapi`）](OPENAPI.md) | `openapi` | 自动导出对外 Procedure 的 OpenAPI 3.1 与 AsyncAPI 文档，可合入原生路由并挂载在线调试页 |
| [TypeScript 客户端（`rpc-ts`）](RPC-TS.md) | `rpc-ts` | 注册 `./app rpc ts` 子命令，从契约描述生成零依赖 TypeScript 客户端 `kxed-rpc.ts` |
| [Java 客户端（`rpc-java`）](RPC-JAVA.md) | `rpc-java` | 注册 `./app rpc java` 子命令，从契约描述生成单文件 Java 21 类型化客户端 |
| [PHP 客户端（`rpc-php`）](RPC-PHP.md) | `rpc-php` | 注册 `./app rpc php` 子命令，从契约描述生成单文件 PHP 8.2 PSR-18 客户端 |
| [JSON-RPC 桥接（`rpc-jsonrpc`）](RPC-JSONRPC.md) | `rpc-jsonrpc` | 将对外非流式 Procedure 暴露为标准 JSON-RPC 2.0 端点（支持批量与别名映射），并附带复用 `HttpClient` 的出站 `JsonRpcClient` |
| [gRPC 桥接（`rpc-grpc`）](RPC-GRPC.md) | `rpc-grpc` | 为对外 Procedure 自动生成 protobuf 描述符并挂载动态编解码的 gRPC 服务 |
| [MCP 桥接（`rpc-mcp`）](RPC-MCP.md) | `rpc-mcp` | 将对外查询与变更 Procedure 自动导出为 `POST /mcp` 上的 MCP 工具服务，支持平铺模式与两步权限治理模式 |

### Web 与界面

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [Livecell 宿主（`livecell`）](LIVECELL.md) | `livecell`、`livecell-sdui`、`livecell-fly`、`livecell-fly-seaorm`、`livecell-object-store` | Livecell 页面 HTTP/WebSocket 传输、跨节点转发、多语言、静态资产与 Fly 账户路由宿主 |
| [服务端模板（`templates`）](TEMPLATES.md) | `templates`、`templates-autoreload` | MiniJinja PHP/Blade 风格多语言模板 SSR、官方插件只读桥接、局部块刷新、单二进制嵌入、表单错误回显与错误页定制 |
| [Vite 集成插件（`vite`）](VITE.md) | `vite` | 注册 `./app vite plugin` 离线命令，输出或校验单文件 Vite 集成插件 `kxed-vite.ts` |
| [多语言（`i18n`）](I18N.md) | `i18n`、`i18n-db` | HTTP 多语言协商、RTL 文字方向、路径前缀路由、数据库动态翻译热覆盖与校验错误翻译；底层 Fluent 目录库 [kxed-i18n](../../i18n/README.md) 与 Livecell 共用 |

### 配置与调试

| 插件（模块） | facade feature | 用途 |
| --- | --- | --- |
| [功能开关（`features`）](FEATURES.md) | `features`（驱动由 `seaorm-*` 选择） | 功能开关与灰度放量，支持按主体稳定分桶、数据库动态覆盖与路由门禁 |
| [动态设置（`settings`）](SETTINGS.md) | `settings`（驱动由 `seaorm-*` 选择；同开 `livecell-fly` 带设置页） | 乐观锁持久化的运行期动态设置组与多实例定期刷新；派生宏由 [kxed-macros](../../macros/README.md) 提供 |
| [请求调试（`inspect`）](INSPECT.md) | `inspect` | 最近请求摘要、SQL 形状耗时与告警日志的进程内环形缓冲，支持运维端口查询、`POST /inspect/mcp` 自省与 Fly 面板展示 |

Feature 组合与激活规则：

- **自动隐含关系**：`authz` 隐含 `auth`；`auth-session` 隐含 `auth` 与 `session`；`auth-oauth` 隐含 `auth` 与 `http-client`；`livecell-fly` 隐含 `livecell-sdui`、`auth-session` 与 `session`；`batch-ingest-redis`、`cache-redis`、`reliable-push-redis`、`security-redis`、`session-redis`、`state-machine-redis` 分别隐含对应插件主 feature 与 `redis`；`reliable-push-sql` 隐含 `reliable-push`；`cache-http`、`device-lease`、`otp` 隐含 `cache`；`device-update` 隐含 `device` 与 `http-client`；`domain-events-sql` 隐含 `domain-events` 与 `seaorm-migration`；`domain-events-mesh` 隐含 `domain-events` 与 `mesh`；`i18n-db` 隐含 `i18n`；`ip-update` 隐含 `ip` 与 `http-client`；`ledger-sql` 隐含 `ledger`；`notify-webpush` 与 `notify-fcm` 隐含 `notify` 与 `http-client`；`object-store-tus` 隐含 `object-store` 与 `cache`；`spreadsheet-xlsx` 隐含 `spreadsheet`。
- **集群后端一键开启**：`cluster-backends` 一次性展开 `redis`、`task-redis`、`auth-redis`、`session-redis`、`cache-redis`、`security-redis`、`state-machine-redis`、`reliable-push-redis`、`batch-ingest-redis` 与 `mesh-iam-redis` 共 10 项，解锁全部官方插件的 Redis 集群后端。
- **注册与运行**。开启 Cargo feature 后，按对应手册注册插件才能启动连接或挂载中间件。完整 feature 定义见 [facade manifest](../../kxed/Cargo.toml)。

部分 feature 会引入底层密码学实现，供应链审计与构建环境按下表准备：

| facade feature | 密码学后端 | 说明 |
| --- | --- | --- |
| `auth`、`auth-session`、`authz`、`livecell-fly` | ring | 为 jsonwebtoken 安装 ring `CryptoProvider`，与 TLS 共用同一套实现，见 [Auth README](AUTH-README.md#feature-与密码学后端) |
| `mail` / `mail-imap` / `mail-pop3` | ring | SMTP（`lettre`）与 IMAP / POP3（`tokio-rustls`）均固定使用 `ring` 后端，不引入 OpenSSL 或 aws-lc-rs |
| `notify-webpush`、`notify-fcm` | ring | 纯 `ring` 实现 RFC 8292 ES256 VAPID、RFC 8291 `aes128gcm` 内容加密与 Google Service Account RS256 签发 |
| `redis-tls` | aws-lc-rs | Redis TLS 的 rustls provider；若全栈只保留 ring 请改用 `redis-tls-ring` |
| `redis-tls-ring` | ring | Redis TLS 的 ring provider；与 `redis-tls` 同时开启时优先使用 ring |
| `seaorm-*` | ring | 随 sea-orm 的数据库 TLS 依赖编入 |
| `tls` | aws-lc-rs | 进程内 HTTPS 终止的 rustls provider；与 `tls-ring` 同开时仍用 aws-lc-rs |
| `tls-ring` | ring | 进程内 HTTPS 终止只编入 ring |

Redis 插件在构造 TLS 配置时显式传入所选 provider，不抢占进程级默认 `CryptoProvider`，因此两套后端并存时启动不会 panic。

## Livecell 分层

| 模块（`kxed-livecell`） | facade feature | 所有权 |
| --- | --- | --- |
| [引擎（`engine`）](../../livecell/README.md) | `livecell` | 组件状态生命周期、HTML 渲染、字段状态存储、差分协议与浏览器端运行时 |
| [SDUI 组件库（`sdui`）](../../livecell/docs/SDUI.md) | `livecell-sdui` | 表单字段、数据表格、分页、交互动作、详情卡片、导航布局与设计主题 |
| [Fly 管理后台（`fly`）](../../livecell/docs/FLY.md) | `livecell-fly`、`livecell-fly-seaorm` | 多租户后台面板、Resource CRUD、关联子表、自定义动作与可选 SeaORM 数据服务 |

```mermaid
flowchart RL
    fly["kxed-livecell::fly（Resource / 后台面板）"] --> sdui["kxed-livecell::sdui（表单 / 表格 / 布局）"] --> engine["kxed-livecell（组件状态 / 差分协议）"]
    adapter["kxed-plugins::livecell（宿主适配层）"] --> engine
    adapter -. "可选 livecell-sdui / livecell-fly" .-> fly
```

三层核心库均不依赖 `kxed-core` 或 `kxed-runtime`。宿主适配层 `kxed-plugins` 的 `livecell` 模块负责将引擎、SDUI 与 `FlyAccountPlugin` 挂入 kxed 生命周期。从零构建管理后台可从 [Fly 教程](../../livecell/docs/FLY-GUIDE.md) 开始。

## 经 facade 使用

业务应用只需依赖主包 `kxed`。各插件模块内的可编译 doctest 因位于 `kxed-plugins` 包内而书写 `kxed_core` 与 `kxed_plugins::<name>`，在业务应用中按下表替换为 `kxed` 主包路径即可（指向完全相同的类型）：

| 主包 `kxed` 标准写法（推荐） | 子 crate 内部 doctest 写法 |
| --- | --- |
| `use kxed::prelude::*;`（已含 `AppCtx`、`AppErr`、`PageQuery` 及各插件的 `AppCtx*` 扩展 trait） | `use kxed_core::{AppCtx, AppErr, ..};` 加各插件 `AppCtx*` trait |
| `kxed::plugins::<name>::X`（模块连字符换下划线，如 `kxed::plugins::object_store::ObjectStorePlugin`） | `kxed_plugins::<name>::X` |
| `#[kxed::audit]`、`#[kxed::tenant]`、`use kxed::tenant::*` | `kxed_plugins::seaorm::{audit, tenant}` |
| `use kxed::plugins::seaorm::sea_orm::{self, ..};` | `kxed_plugins::seaorm::sea_orm` |
| `kxed::http::extract::{validation_error, Form}`（`validation_error` 与 `Validate` 已内置，无需额外 feature） | `kxed_core::{validation_error, Form}` |
| `[dev-dependencies]` 开启 `testing` 后的 `kxed::plugins::seaorm::testing::*`、`kxed::plugins::http_client::HttpFake` | 子 crate 开启 `testing` 后的同名模块 |

主包重导出的完整符号清单见 [`crates/kxed/src/plugins/`](../../kxed/src/plugins/mod.rs)。未列入主包重导出的底层扩展接口可直接依赖对应子 crate。

## 扩展与验证

官方与第三方插件不反向依赖顶层 `kxed`；`kxed-plugins` 的基础插件只依赖 `kxed-core`，涉及 Procedure 契约或集群转发的插件（如 `auth`、`authz`、`livecell`、`openapi`、`reliable-push`、`rpc-*`、`seaorm`、`security`）按需通过可选 feature 依赖 `kxed-runtime`。目录分层见 [仓库布局](../../../docs/LAYOUT.md)，自定义插件开发步骤见 [Plugin 指南](../../core/docs/PLUGIN.md)，组合演示见 [plugin-stack](../../../examples/plugin-stack/README.md)。
