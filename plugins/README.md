# 官方集成与 Livecell

本目录包含可独立依赖的官方 package。应用通过直接 Cargo 依赖或可选 facade feature 选入。integration Plugin 进入统一的依赖、readiness 和退出生命周期；Livecell 的 runtime、SDUI 与 Fly 是由 host adapter 接入的独立库，`kxed-i18n` 是 i18n plugin 与 Livecell 共用的 Fluent 目录与语言协商库，同样不依赖 `kxed-core`。

## Integration Plugin

| 包 | facade feature | 用途 |
| --- | --- | --- |
| [kxed-plugin-auth](auth/README.md) | `auth`、`auth-session`、`auth-sqlite/postgres/mysql` | 可撤销 token 与 session、可选 JWT 和有界 Argon2 |
| [kxed-plugin-authz](authz/README.md) | `authz` | 按 guard 索引的 domain RBAC、default deny 与 deny override |
| [kxed-plugin-cache](cache/README.md) | `cache`、`cache-redis` | `Cache` 句柄；`cache.backend` 选择 Moka 有界本地 cache 或经 Redis 全集群共享 |
| [kxed-plugin-features](features/README.md) | `features`，驱动由 `seaorm-*` 选择 | 功能开关：代码里声明开关与按 scope 稳定分桶的放量，`feature enable`、`feature disable` 写入的覆盖存在业务库，各进程定期重读，`require_feature` 保护路由 |
| [kxed-plugin-http-client](http-client/README.md) | `http-client` | 出站 HTTP 客户端：start 时建共享连接池，handler、Task 与 durable 订阅经 `AppCtxHttp` 用 `ctx.http()?` 调第三方 API；`HttpClientError` 按失败分类转状态码，只重发可重发的结局，每次尝试受 handler 或 Task 剩余期限约束；`testing` feature 带测试替身 `HttpFake` |
| [kxed-plugin-i18n](i18n/README.md) | `i18n` | HTTP/JSON handler 的多语言文案与唯一一份语言清单 `i18n.*`：`I18nPlugin` 加载 `i18n.dir` 下的 Fluent 目录，handler 参数 `RequestLanguage` 协商语言并取文案，Livecell 读同一份清单；目录与协商在不依赖 kxed runtime 的 [kxed-i18n](i18n/catalog/README.md)，Livecell 共用它 |
| [kxed-plugin-inspect](inspect/README.md) | `inspect` | 请求调试记录：tracing Layer 把最近 `inspect.max_entries` 个业务请求的摘要（路由模板、状态码、耗时、`x-request-id`、SQL 语句形状与耗时、WARN 以上日志）存进进程内环形缓冲，运维端口提供 `GET /inspect/requests`，开了 `livecell-fly` 时可挂 Fly 请求记录页；release 构建要写 `inspect.enabled = true` 才记录 |
| [kxed-plugin-notify](notify/README.md) | `notify`，驱动由 `seaorm-*` 选择 | 通知：站内信随业务事务落库，在线推送经 outbox relay 按租约投递，带死信与运维命令 |
| [kxed-plugin-object-store](object-store/README.md)（`object-store/`） | `object-store` | 对象存储：`object_store.s3.*` 连接 S3 兼容存储，`object_store.local.root` 改用本机目录，start 时把 `ObjectStoreClient` 放进 AppState，handler 经 `AppCtxObjectStore` 取用，大对象走签名 URL 或分段读写；`livecell-object-store` 以它承载上传 |
| [kxed-plugin-openapi](openapi/README.md) | `openapi` | OpenAPI 文档：handler 上写 `#[utoipa::path]`，`router.api(routes!(..))` 同时登记路由与文档，文档挂在 `openapi.path`，可选 API 参考页 |
| [kxed-plugin-redis](redis/README.md) | `redis`、`redis-tls`、`redis-tls-ring`、`redis-sentinel`、`redis-replicas`、`redis-unix-sockets`、`cluster-backends` | Fred 连接池、超时、重连与健康检查，handler 经 `AppCtxRedis` 用 `ctx.redis()?` 取连接池；`redis.url` 为空时不连接；Session、Cache 与限流要显式写 `backend = "redis"` 才用它；`redis-tls` 与 `redis-tls-ring` 打开 TLS，`redis-sentinel` 打开 Sentinel 的独立凭据，`redis-replicas` 打开只读副本，`redis-unix-sockets` 打开 Unix socket 连接 |
| [kxed-plugin-seaorm](seaorm/README.md) | `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite`、`seaorm-migration`、`seaorm-time`、`seaorm-decimal` | SeaORM 连接池与生命周期、`DatabaseConfig::connect()`；`seaorm-migration` 再导出 sea-orm-migration 并提供多进程串行迁移入口 `migrate_serialized`，`seaorm-time` 与 `seaorm-decimal` 打开 sea-orm 对应的列类型；`#[audit]`、`#[tenant]` 与 `#[lock_version]` 由子 crate [kxed-plugin-seaorm-macros](seaorm/macros/README.md) 提供 |
| [kxed-plugin-search](search/README.md) | `search`，驱动由 `seaorm-*` 选择；外部引擎 `search-elasticsearch`、`search-opensearch`、`search-clickhouse`、`search-lake`、`search-meilisearch`、`search-typesense` | SeaORM 业务数据的检索、分析与索引写入同步 |
| [kxed-plugin-security](security/README.md) | `security`、`security-redis` | 请求限制、CORS、安全 header 与 rate limit；`security.rate_limit.backend` 选择进程内或 Redis 计数 |
| [kxed-plugin-session](session/README.md) | `session`、`session-redis`；数据库存储由 `seaorm-*` 选择 | Tower Sessions 与 cookie；`session.backend` 选择进程内（缺省）、Redis 或 `SeaOrmPlugin` 连接的库（`database`，需要任一 `seaorm-*`）；存储里只有 session id 的摘要 |
| [kxed-plugin-settings](settings/README.md) | `settings`，驱动由 `seaorm-*` 选择；再开 `livecell-fly` 时带 Fly 设置页 | 运行期设置：`#[derive(SettingsGroup)]` 声明的设置组整组带版本存在业务库，`ctx.settings::<T>()` 读取，`ctx.save_settings(&value, version)` 保存，并发冲突 409，各进程定期重读；`#[derive(SettingsGroup)]` 由子 crate [kxed-plugin-settings-macros](settings/macros/README.md) 提供 |
| [kxed-plugin-templates](templates/README.md) | `templates`、`templates-autoreload` | MiniJinja 服务端模板，`templates.dir` 目录加载 |
| [kxed-plugin-livecell](livecell/plugin/README.md) | `livecell`、`livecell-sdui`、`livecell-fly`、`livecell-object-store` | 页面 HTTP/WebSocket、身份、mesh、i18n 与资产路由；`livecell-fly` 加入 `FlyAccountPlugin` 账户路由，`livecell-object-store` 提供 S3 兼容的上传存储 |

`authz` 隐含 `auth`，`session-redis`、`security-redis` 与 `cache-redis` 隐含 `redis`，`cache-redis` 另隐含 `cache`，`auth-session` 与 `livecell-fly` 隐含 `session`。`cluster-backends` 一次编入 `redis` 与 `task-redis`，并为已选入的 session、cache、security 打开 Redis 后端。Redis 的 TLS、Sentinel、replica 和 Unix socket feature 见 [Redis README](redis/README.md)，全部 feature 声明见 [facade manifest](../crates/kxed/Cargo.toml)。选入 feature 不会隐式创建外部连接，应用仍需注册对应 Plugin。

部分 feature 会带进密码学后端，构建环境与供应链审计要按它准备：

| facade feature | 密码学后端 | 说明 |
| --- | --- | --- |
| `auth`、`auth-session`、`authz`、`livecell-fly` | ring | Auth plugin 给 jsonwebtoken 安装的 ring `CryptoProvider`，与 TLS 共用一份 ring，见 [Auth README](auth/README.md#feature-与密码学后端) |
| `redis-tls` | aws-lc-rs | rustls 的 crypto provider；只要 ring 时改用 `redis-tls-ring` |
| `redis-tls-ring` | ring | rustls 的 crypto provider；与 `redis-tls` 同时开启时用 ring |
| `seaorm-*` | ring | 经 sea-orm 的 TLS 依赖固定编入 |
| `tls` | aws-lc-rs | 进程内 TLS 终止的 rustls provider；与 `tls-ring` 同开时仍用 aws-lc-rs |
| `tls-ring` | ring | 进程内 TLS 终止只用 ring |

Redis plugin 建立 TLS 配置时显式传入所选 provider，不安装、也不依赖进程级默认 `CryptoProvider`，两种后端同时出现在依赖图里时 start 不会 panic。应用其他组件若依赖进程级默认 provider，由应用自己安装。

## Livecell 分层

| 包 | facade feature | 所有权 |
| --- | --- | --- |
| [kxed-livecell](livecell/engine/README.md) | `livecell` | 组件生命周期、HTML、字段存储、wire protocol 与 browser runtime |
| [kxed-livecell-sdui](livecell/sdui/README.md) | `livecell-sdui` | 字段、表格、分页、动作、布局、详情、导航与主题 |
| [kxed-livecell-fly](livecell/fly/README.md) | `livecell-fly`、`livecell-fly-seaorm` | Resource、CRUD、关联、动作执行与可选 SeaORM service |

依赖方向为 `kxed-livecell <- kxed-livecell-sdui <- kxed-livecell-fly`。三层都不依赖 `kxed-core`、facade 或 Fabric。host adapter `kxed-plugin-livecell` 依赖 core 与 runtime，`sdui` 与 `fly` feature 分别可选依赖 SDUI 与 Fly；`fly` 提供 `FlyAccountPlugin` 账户路由，Fly 本身不依赖 adapter。

facade 的 `livecell` 同时选入 runtime 与 host adapter，`livecell-sdui` 隐含 `livecell`，`livecell-fly` 隐含 `livecell-sdui`。只需要 HTML 的应用可以直接依赖 runtime；写 CRUD 应用可从 [Fly 教程](../docs/FLY-GUIDE.md) 开始。

## 经 facade 使用

各 package README 的代码按直接依赖写（`kxed_core::..`、`kxed_plugin_<name>::..`），因为这些代码块由 package 自己的 doctest 编译。只依赖 `kxed` 的应用按下表换路径，换出来的是同一个类型：

| package README 里的写法 | 只依赖 `kxed` 时 |
| --- | --- |
| `kxed_plugin_<name>::X`，`<name>` 是本目录下的子目录名 | `kxed::plugins::<name>::X`，连字符换成下划线：`kxed::plugins::http_client::HttpClientPlugin`、`kxed::plugins::object_store::ObjectStorePlugin`、`kxed::plugins::notify::Notification` |
| `kxed_plugin_seaorm::tenant`、`kxed_plugin_seaorm::audit`（模块与同名属性宏） | `kxed::tenant`、`kxed::audit`，例如 `#[kxed::tenant]` 与泛型代码的 `use kxed::tenant::{insert_in, update_in, delete_in};`；也可写 `kxed::plugins::seaorm::tenant` |
| `kxed_plugin_seaorm::sea_orm` | `kxed::plugins::seaorm::sea_orm`；派生宏展开要用 `sea_orm` 这个名字，写 `use kxed::plugins::seaorm::sea_orm::{self, ..};` |
| `AppCtxDatabase`、`AppCtxHttp`、`AppCtxNotify`、`AppCtxCache`、`PaginateJson`、`TenantScoped` 这类给 `ctx` 或查询加方法的 trait | `use kxed::prelude::*;` 已匿名引入，不单独 use |
| `kxed_core::{AppCtx, AppErr, Collection, CursorQuery, PageQuery, ConfigLoader}` | `use kxed::prelude::*;` |
| `kxed_core::{validation_error, Form}` | `kxed::http::extract::{validation_error, Form}`，`validation_error` 要开 facade feature `validate` |
| `kxed_plugin_seaorm::testing::{factory, Factory, TestDatabase}`、`kxed_plugin_http_client::{FakeResponse, HttpFake}` | `kxed::plugins::seaorm::testing::{factory, Factory, TestDatabase}`、`kxed::plugins::http_client::{FakeResponse, HttpFake}`；只在测试里用，`[dev-dependencies]` 的 `kxed` 开 `testing` feature |

facade 只再导出 [`crates/kxed/src/plugins/`](../crates/kxed/src/plugins/mod.rs) 下各 plugin 文件逐项登记的名字。README 里用到而 facade 没有登记的名字，应用直接依赖对应 package。

## 扩展与验证

官方和第三方 Plugin 依赖 `kxed-core`，不反向依赖 `kxed` 或 `kxed-fabric`。完整所有权见 [仓库布局](../docs/LAYOUT.md)，扩展步骤见 [Plugin 指南](../docs/PLUGIN.md)。

各 package README 说明配置与本地验证。[plugin-stack](../examples/plugin-stack/README.md) 演示直接组合，`cargo xtask package` 验证仓库外消费者。
