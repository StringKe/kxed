# 产品规格

> [!NOTE]
> 本文是 kxed 的精确行为合同：定义公开 API 语义、HTTP 状态码、机器错误码、容量上限以及单实例与多实例的一致性边界，适合按节速查、编写 Plugin 或评审方案。首次接触请先阅读 [运行模型](MODEL.md) 了解各能力分工，再按 [上手教程](guide/README.md) 跑通第一个工程；查概念见 [术语表](GLOSSARY.md)，看架构取舍见 [实现设计](DESIGN.md)。

## 1. 产品定义

kxed 是单二进制同构 Rust 后端框架：HTTP、WebSocket、业务 TCP/UDP、后台任务 Task、定时调度 Cron、事件通知 Event 与有状态实体 Resident 写在同一份业务代码里，编译成同一个可执行文件。主包 `kxed` 提供开箱即用的默认组装，同时也允许直接依赖底层 crate 自定义组装。

同构指编程模型与运行时同构：

- **单实例与多实例同一套写法**：`N=1` 是标准单机后端实例；横向扩充相同实例只增加执行容量，不改变业务 API、函数签名或错误类型。
- **集群路由内部化**：节点发现、网格连接、`NodeId`、`tell`、`ask` 与选主均封闭在内部底座中，不进入 `kxed::prelude` 业务编程面。
- **可选界面与官方插件共处一包**：浏览器服务端界面栈（Livecell 实时组件、SDUI 通用组件库、Fly 后台面板）与 31 个官方插件（安全、认证授权、会话、数据库、检索、缓存、Redis、对象存储、通知、可靠推送、出站 HTTP、内网双向互联、模板、多语言、动态设置、功能开关、IP、公平随机、设备租约、状态机、复式账本、Raft 共识、OpenAPI 及 TS / Java / PHP / gRPC / MCP 桥接）均通过 feature 按需选入，共用同一套生命周期与配置模型。

kxed 明确不做以下类型的产品：

- 通用分布式 Actor 框架或服务网格。
- 通用命令行脚手架或代码生成器（应用二进制自带运维子命令，见[第 2 节](#2-应用依赖和入口)）。
- 独立消息队列中间件或跨节点分布式事务协调器。
- 把 Redis、Kafka 或 PostgreSQL 当作框架内部控制总线的 Web 框架。
- 在进程退出时热迁移既有 WebSocket、TCP 或 UDP 套接字的连接平台。

### 1.1 能力边界

常见后端需求在 kxed 中分为三类：**内置或可选 feature 内置**、**由应用自行接入**、**明确不做**。下表按七个业务域给出结论与主文档入口，涉及配置键与错误码的细节附在表后。

#### 网络协议与接口

| 能力 | 框架支持现状 | 接入方式与参考 |
|---|---|---|
| TLS 终止 | 可选内置：`tls`（aws-lc-rs）或 `tls-ring`（ring，同开取前者）；`server.tls.*` 默认关闭，按内容轮询热加载证书；不做 ACME、DTLS 与客户端证书 | 开启 feature 并配置证书路径，或在入口代理终止 TLS；见[第 5.1 节](#tlshttp2-与-http-层可选能力)、[`deploy/`](../deploy/README.md) 与 [http-features](../examples/http-features/README.md) |
| HTTP/2 | 可选内置：`http2` feature，`server.http.h2.*` 默认关闭；TLS 下按 ALPN 协商，明文需设 `h2c = true` 且仅支持 prior knowledge | 开启 feature 与 `server.http.h2.enabled`；见[第 5.1 节](#tlshttp2-与-http-层可选能力)与 [http-features](../examples/http-features/README.md) |
| HTTP/3（QUIC） | 不做 | 由入口反向代理（Caddy、nginx、云负载均衡）终止 HTTP/3 后转发为 HTTP/1.1 或 HTTP/2 |
| gRPC | 可选内置：`grpc` 隐含 `http2`，提供 `GrpcRoutes`、`kxed::grpc::ctx` 与 `status`，框架托管流式限额与停机收尾，服务定义由应用接入 | 经 tonic 0.14 挂入同端口，`./app routes` 按服务列出；见[第 5.1 节 gRPC](#grpc) |
| OpenAPI | 可选内置：`openapi` feature（utoipa 6），同时将对外 procedure 自动投影至文档并生成 `/asyncapi.json` | 路由经 `router.api(routes!(..))` 登记，`OpenApiPlugin` 默认挂载在 `openapi.path`（`/openapi.json`）；见 [openapi README](../crates/plugins/docs/OPENAPI.md#procedure) 与 [full-backend](../examples/full-backend/README.md) |
| MCP server | 可选内置：`rpc-mcp` 的 `McpPlugin` 在 `POST /mcp` 自动把对外 `#[query]` / `#[mutation]` 暴露为 MCP 工具 | 注册 `McpPlugin::new()` 即可同时服务 REST、`/_rpc` 与 `/mcp`；示例见 [mcp](../examples/mcp/README.md) |
| GraphQL | 不做：无内置 feature、集成或组合验证 | 自建 axum `Router` 经 `App::axum_router` 挂入同端口，共用安全、认证与请求体上限；WebSocket 子协议见[第 5.2 节](#52-websocket) |
| API 版本 | 由应用接入 | 使用路由分组隔离版本：`router.group("/v1", ..)` 与 `router.group("/v2", ..)` |
| API 弃用响应头 | 内置：`RouteGroup::deprecated(since)` 与 `.sunset(at)` 自动附加 RFC 9745 `Deprecation: @<unix 秒>` 与 RFC 8594 `Sunset: <HTTP-date>` | 按路由组声明弃用时间（非法时刻、含 WS 或空组在启动时报错）；见 [HTTP 进阶教程](guide/19-http-advanced.md) |
| 命名路由与 URL 生成 | 内置：`get(show).name("orders.show")` 登记全局唯一路由名，`ctx.route_url("orders.show", &[("id", "42")])?` 生成逐段编码路径（未找到回 500 `http_route_not_found`） | 完整地址拼 `app.url`，签名链接调 `ctx.signer()?.sign_url(..)`；见 [HTTP 进阶教程](guide/19-http-advanced.md) |
| 资源路由 | 内置：`router.resource("posts", ResourceRoutes::new()..)` 一键挂载标准 REST 路径并自动命名为 `<资源名>.<动作>` | 资源名须为单路径段，不做自动嵌套路由；父子资源用 `route` 手写，见 [HTTP 进阶教程](guide/19-http-advanced.md) |
| 请求体结构校验 | 内置：`prelude::Validate` 默认跳过未标 `#[garde(..)]` 的字段（免单独依赖 `garde`）；`Valid<Json<T>\|Form<T>\|Query<T>>` 与 Procedure 共用校验 | 校验不通过返回 422 `validation_failed`（含 `fields` 与结构化 `violations`，类型为 `ValidationRejection`） |
| 提前校验 | 内置：`Valid<..>` 识别请求头 `Precognition: true`，校验通过直接返回 204 加 `Precognition-Success: true` 而不执行 handler；不支持 `Precognition-Validate-Only` | 前端从 422 的 `fields` 与 `violations` 按字段过滤展示；见 [多语言、模板与 SSE 教程](guide/21-i18n-templates.md) |
| JSON 列表分页 | 内置：提取器 `PageQuery`（`?page=&per_page=`）或 `CursorQuery`（`?after=&limit=`）配合 `Collection<T>`，SeaORM 提供 `PaginateJson` | 单页缺省 15、上限 100，越界返回 400 `invalid_page`，响应固定为 `{data, meta, links}`；见 [SeaORM 分页](../crates/plugins/docs/SEAORM.md#分页) |
| Accept 内容协商与 406 | 内置：提取器 `Accepts` 调 `accepts.negotiate(&["application/json", "text/csv"])` 按权重选响应类型，均不匹配回 406 `not_acceptable` | 固定格式导出优先用独立路径（如 `/reports.csv`）；见 [多语言、模板与 SSE 教程](guide/21-i18n-templates.md) |
| 动态响应 ETag 与 304 | 内置：返回 `kxed::http::Etagged<T>` 自动计算 JSON 弱 ETag（`W/` 前缀 blake3），GET/HEAD 命中 `If-None-Match` 返回 304（序列化失败回 500 `encode_failed`） | handler 本身仍会执行；需省掉查库开销时自行比对请求头返回 `StatusCode::NOT_MODIFIED`，见 [HTTP 进阶教程](guide/19-http-advanced.md) |
| 响应转换层与请求类型 | 不做独立 DTO 转换层与带授权的表单请求类；procedure 自带统一校验与授权流水线 | 序列化裁剪用 `From<Model>` 与 serde 属性；procedure 用 `role`/`permission`/`can`（见 [procedure 教程](guide/02-procedures.md)），普通 HTTP 用 `Valid<..>` 加 `ctx.authorize(..)` |
| 响应后执行 | 内置：`ctx.after_response(\|ctx\| async move { ..; Ok(()) })?` 在响应发完后本机顺序执行（每请求上限 16 个，超限回 500 `http_after_response_exceeded`，非 HTTP 上下文回 500 `http_after_response_unsupported`） | 请求返回 5xx、超时、panic 或进程崩溃时会丢弃（停机取消记 `cancelled M after_response task(s)`）；不能丢的工作改用 `ctx.submit(task).await?`，见 [HTTP 进阶教程](guide/19-http-advanced.md) |
| multipart 上传 | 可选内置：`multipart` feature，提取 `Multipart` 后调用 `next_part(&FileRule)` 按体积、字段数与前 8 KiB 文件头嗅探校验 | 用 `FilePart::chunk` 流式读取或直存对象存储；见 [http-features](../examples/http-features/README.md) 与 [`LIVECELL.md`](../crates/livecell/docs/LIVECELL.md) |
| 静态文件 | 可选内置：`static-files` feature，通过 `static_files.mounts[]` 配置目录挂载，启动自动扫描 `blake3` 指纹并注入 `AssetManifest`，匹配 `?h=<8hex>` 时下发一年 `immutable` 缓存头 | 位于 HTTP pipeline 之内，共用安全头与认证层；多实例各节点目录须一致，见 [http-features](../examples/http-features/README.md) |
| 响应压缩 | 可选内置：`compression` feature，`server.http.compression.*` 默认关闭 | 仅压缩公网端口业务路由；开启前须评估 BREACH 风险，见 [`SECURITY.md`](../SECURITY.md) |

#### 数据存储、缓存与检索

| 能力 | 框架支持现状 | 接入方式与参考 |
|---|---|---|
| 数据库连接与 ORM | 可选内置：`seaorm-postgres`、`seaorm-mysql`（含 TiDB）或 `seaorm-sqlite` 提供 `SeaOrmPlugin`（重导出 `sea_orm`），`database.*` 建池，`DbErr` 经 `?` 自动分类转 `AppErr` | 注册 `SeaOrmPlugin::new()`，调用 `ctx.db()?`、`ctx.db_of(name)?`、`ctx.transaction(attempts, work)` 与 `#[kxed::lock_version]`；见 [SeaORM plugin](../crates/plugins/docs/SEAORM.md) |
| 读写分离 | 内置显式读连接（不做 SQL 自动分流）：`database.read_connection` 指向具名只读库，`ctx.read_db()?` 读取；同一 HTTP 请求写过主库后自动粘回主库 | 只读副本配在 `database.connections.<name>`，纯读调 `ctx.read_db()?`、写后即读调 `ctx.db()?`；见 [读写分离](../crates/plugins/docs/SEAORM.md#读写分离) |
| 业务表迁移 | 可选内置：`seaorm-migration` 重导出 `sea_orm_migration` 并提供跨进程串行迁移锁 | 写 `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations"))`（或 `migrate_serialized`）；见 [SeaORM 业务表迁移](../crates/plugins/docs/SEAORM.md#业务表迁移) |
| 迁移基线 | 不做自动折叠命令 | 将已在所有环境执行过的旧迁移手工合并为单条基线（取 `pg_dump --schema-only` 或 `mysqldump --no-data`）并补齐迁移记录 |
| 编译期检查 SQL（sqlx `query!`） | 不做内置包装 | 直接依赖与 `Cargo.lock` 同版本的 `sqlx`，经 `ctx.db()?.get_postgres_connection_pool()` 取连接池；离线编译配 `cargo sqlx prepare` 与 `SQLX_OFFLINE=true` |
| SQLite 存储在线备份 | 不做内置备份子命令 | 执行 `sqlite3 tasks.sqlite ".backup /backup/tasks.sqlite"` 或 `VACUUM INTO '/backup/tasks.sqlite'` 获取含 WAL 的一致性快照 |
| 审计列 | 可选内置：开启任一 `seaorm-*` 后实体加 `#[audit]` 自动注入 9 个审计与软删除字段，自动读取当前认证身份或 `kxed::audit::Actor` | 操作者 ID 列类型由 `audit.actor_id_type` 指定，规则见 [`AUDIT.md`](AUDIT.md) |
| 变更历史 | 内置：`#[audit(history)]` 在同连接事务/保存点内向 `kxed_audit_log` 写入修改前后 JSON 快照（自动脱敏 `#[audit(redact)]` 与 `Encrypted` 列） | 合入 `audit::history_migrations()` 建表，用 `audit::history::<E>` / `history_in::<E>` 查询，`AuthPlugin::with_audit_log()` 共用该表；见 [变更历史](AUDIT.md#变更历史) |
| 软删除行定期清理 | 内置：`audit::prune_deleted::<E>(db, older_than, batch_size)` 按主键分批物理清理过期软删除行；无内置 `db prune` 命令 | 在 Cron Task 中定期调用 `audit::prune_deleted::<E>(&ctx.db()?, retention, 1000)`；见 [定期清理软删除行](AUDIT.md#定期清理软删除行) |
| 共享 cache | 可选内置：`CachePlugin::new()` 按 `cache.backend` 选择进程内有界 `memory`（Moka）、共享 SQL `database`（别名 `sql`）或集群共享 `redis`（别名 `valkey`）（[第 3.2 节](#32-官方插件和请求-pipeline)） | 多实例部署设 `cache.backend = "redis"`（或 `"valkey"`）注册 `RedisPlugin`，或设 `cache.backend = "database"`（或 `"sql"`）注册 `SeaOrmPlugin`；见 [扩容指南](SCALING.md) 与 [cache README](../crates/plugins/docs/CACHE.md#cache-句柄) |
| 缓存旧值先返与后台刷新 | 内置：`Cache::get_or_compute_stale(key, fresh, stale, compute)` 在过期窗口内秒返旧值并单飞后台重算，`Cache::touch(key, ttl)` 续期；不做请求级内存 memo | 后台重算报错仅写 `warn`；用法见 [`Cache` 句柄](../crates/plugins/docs/CACHE.md#cache-句柄) |
| 缓存按标签批量失效 | 内置：`Cache::tags(&["user:7"])` 返回 `TaggedCache`，调用 `invalidate()` 递增标签代次使关联旧键立即失效 | 带标签键与普通键命名空间隔离；见 [`Cache` 句柄](../crates/plugins/docs/CACHE.md#cache-句柄) |
| 分布式锁与跨实例互斥 | 内置两套：Task 自带集群级 `exclusive` 与 `unique` 键；Cache 提供跨 Local / Redis / SQL 三后端统一的分布式互斥锁（`try_lock`、`block`、`run_exclusive`、`CacheLock::renew`/`release`）与冷却去重（`CooldownDeduper`、`try_cooldown`） | 后台任务用 `#[task(exclusive = "..")]` / `unique`（见 [去重与并发限制](guide/10-tasks.md#去重与并发限制)）；通用分布式锁与冷却去重统一用 `kxed::plugins::cache`（`cache.backend = "redis"` / `"sql"`），带围栏的强互斥用 Resident（[第 9 节](#9-resident有状态长期实体)）或数据库锁 |
| 对象存储 | 可选内置：`object-store` 提供 `ObjectStorePlugin`，对接 S3 兼容存储（`object_store.s3.*`）或本地目录（`object_store.local.root`） | 注册 `ObjectStorePlugin::new()`（测试用 `memory()`，其他云用 `with_stores`），经 `ctx.object_store()?` 读写；见 [Object Store README](../crates/plugins/docs/OBJECT-STORE.md) |
| 多个具名对象存储 | 可选内置：`object_store.disks.<name>.*` 可配置多块 S3 或本地盘（支持 `prefix`、`read_only`），`object_store.default` 指定默认盘 | 调 `ctx.object_store_of("archive")?` 获取句柄，写入只读盘返回 500 `object_store_write_forbidden`；见 [具名存储](../crates/plugins/docs/OBJECT-STORE.md#具名存储) |
| 多存储复制 | 可选内置：`object_store.disks.<name>.mirror_to = "<other>"` 在主盘写成功后同步写镜像盘（重试 3 次），`mirror_policy = "fail"`（默认）失败回 500 `object_store_mirror_failed`（`"warn"` 仅写日志），均计 `kxed_object_store_mirror_failure_total{disk}` | 主盘已写数据不回滚且无后台异步补齐；跨区最终一致复制请用云厂商原生桶复制，见 [镜像](../crates/plugins/docs/OBJECT-STORE.md#镜像) |
| 附件模型 | 可选内置：`seaorm-object-store` 提供 JSON 列类型 `Attachment { key, mime, bytes, filename }`，封装 `store` 上传与幂等 `delete` | 实体字段声明为 `Attachment` 或 `Option<Attachment>`，删行后由后台任务调 `delete` 回收对象；见 [SeaORM 附件列](../crates/plugins/docs/SEAORM.md#附件列) |
| 上传图片的变体与缩略图 | 内置：`ObjectStoreClient::variant(path, &VariantSpec)` 自动按 EXIF 转正并等比生成 `png`/`jpeg`/`webp` 缩略图至 `<path>.variants/<spec>`（超 32 MiB / 16384 像素边 / 4000 万总像素或非图片回 422 `object_store_invalid_image`） | 用 `inline(&key, spec.mime(), &headers)` 输出，高并发场景在上传后交 Task 异步预生成；见 [图片变体](../crates/plugins/docs/OBJECT-STORE.md#图片变体) |
| 检索与分析 | 可选内置：`search` 提供 `SearchPlugin`，支持数据库检索及 `search-elasticsearch`、`search-opensearch`、`search-meilisearch`、`search-typesense`；`analytics`（含 `analytics-clickhouse`、`analytics-lake`）提供多维聚合、原生只读 SQL 与列式/数据湖引擎 | 在 `SeaOrmPlugin` 之后注册 `SearchPlugin`；用法见 [Search README](../crates/plugins/docs/SEARCH.md)、[Analytics README](../crates/plugins/docs/ANALYTICS.md) 与 [search 示例](../examples/search/README.md) |
| 向量检索（pgvector） | 不做：`search` 仅面向全文检索与结构化分析聚合 | 直接使用 SeaORM 原生 SQL 或 Search 的只读原生查询接口 |

#### 认证、授权与安全

| 能力 | 框架支持现状 | 接入方式与参考 |
|---|---|---|
| 加密、签名 URL 与 cookie | 内置：配置 `app.key`（轮换配 `app.previous_keys`）后提供 `ctx.crypto()?`、`ctx.signer()?`、`require_signature()`、`Cookies` / `ScopedCookies` 与 `VerifiedWebhook<S>`；配 `app.name`/`app.slug` 统一应用级 Cookie 与存储前缀 | 集群所有节点须配相同密钥与 `app.name`/`app.slug`，未配密钥返回 500 `app_key_missing`；见[第 5.1 节加密与签名](#加密与签名)与 [签名与 webhook 教程](guide/23-signing-webhooks.md#加密与签名) |
| 加密列与 Task 输入加密 | 内置：SeaORM `Encrypted<T>` 按列用途名 `purpose` 独立加解密（密钥不符回 `decrypt_failed`，换钥跑 `db rekey <entity> <column>`）；Task 输入加 `#[task(encrypted)]` | 列用途名建议写 `"users.phone"` 防止跨列密文挪用；见 [加密列](../crates/plugins/docs/SEAORM.md#加密列) 与 [TASK 第 1 节](../crates/runtime/docs/TASK.md#1-封闭类型和声明) |
| 加密配置文件 | 内置：`<config-dir>/credentials/<environment>.toml.enc` 由环境变量 `KXED_CREDENTIALS_KEY`（AES-256-GCM）解密，优先级高于普通 TOML、低于 `.env` 与环境变量；解密失败回 `ConfigError::Credentials`，`config show` 脱敏为 `<redacted>` | 用 `credentials show` 查看、`credentials update`（换钥加 `--rekey`）从标准输入写入；见 [加密配置文件](CONFIGURATION.md#加密配置文件) |
| CSRF | 可选内置：`SecurityPlugin` 默认开启无状态 CSRF（核验 Fetch Metadata 与 Origin）；`SessionPlugin` 提供同步器令牌 `CsrfToken`、`RequireCsrfHeader` 与 `verify_csrf` | 现代浏览器请求默认由无状态层拦截；传统表单可叠加同步器令牌（登录轮换会话时自动失效），见 [Session README](../crates/plugins/docs/SESSION.md#csrf-token) |
| HTTP 跳转 HTTPS | 内置：`security.https_redirect.enabled`（默认 `false`）将明文 GET/HEAD 308 重定向至 `https://`，其他方法返回 400 `http_https_required`（探针端点豁免） | 位于可信代理后按 `X-Forwarded-Proto` 判断；入口代理已做跳转时无需重复开启，见 [HTTPS 跳转](../crates/plugins/docs/SECURITY.md#https-跳转) |
| Host 白名单 | 内置：`security.trusted_hosts` 校验精确域名、IP 或 `*.后缀`，不匹配返回 400 `http_host_denied` 并计 `kxed_security_reject_total{reason="host"}` | 匹配细节见 [Host 白名单](../crates/plugins/docs/SECURITY.md#host-白名单)；生成对外绝对链接仍以 `app.url` 为准 |
| HTTP Basic 认证 | 不做：`AuthPlugin` 不解析 `Authorization: Basic` 头 | 在需要 Basic 认证的路由组挂 `axum::middleware::from_fn` 并用 `subtle` 常量时间比对，失败回 401 附 `WWW-Authenticate: Basic` |
| 会话与认证 | 可选内置：`session`（`session.backend` 支持 `memory`/`redis`/`database`/`cookie`，默认 `memory`）、`auth`（可撤销令牌/会话、JWT、Argon2 与 Cedar 授权）、`auth-session` | 注册 `SessionPlugin` 与 `AuthPlugin`（Fly 后台可接入自定义 `AccountService` 或可选脚手架 `FlyAccountPlugin::seaorm(base, home, tables)`）；见 [认证合同](../crates/plugins/docs/AUTH.md) |
| 会话锁 | 可选内置：`session_block(lease_duration, wait)` 串行化同一会话的并发请求，等待超时返回 429 `session_busy` 附 `Retry-After`（自定义后端不支持租约时启动报错） | 在并发写 session 的路由挂 `.layer(session_block(..))`；见 [会话锁](../crates/plugins/docs/SESSION.md#会话锁) |
| session 闪存 | 可选内置：`Session::flash(key, value)` 保留至下一次接触会话的请求结束，`take_flash::<T>(key)` 读后即焚（计入 `session.max_record_bytes`） | 重定向前写入提示消息，目标页读取展示；见 [闪存与表单回显](../crates/plugins/docs/SESSION.md#闪存与表单回显) |
| 会话来源 IP 与 UA | 内置：登录时 `LoginOptions::ip` 与 `user_agent`（`ctx.client_ip()` 及截断至 256 字节的 UA 头）落库，经 `AuthSessionInfo` 读回 | 属于个人敏感信息，仅向本人会话列表与管理员开放；见 [AUTH 签发与使用](../crates/plugins/docs/AUTH.md#签发与使用) |
| 未登录跳转登录页 | 内置：`AuthPlugin::with_login_page("/login")` 或 `AuthGuard::with_login_page(..)`（自定义插件发 `LoginPageRegistration`）将未登录 HTML GET/HEAD 请求 302 跳转至 `login?return_to=..` | 登录后调 `take_intended` 取回原站内路径（JSON 接口与未配登录页的 guard 仍回 401 `unauthorized`）；见 [未登录跳转](../crates/plugins/docs/AUTH-README.md#服务端渲染页面的未登录跳转) |
| 密码确认（sudo mode） | 内置：`ctx.recent_auth()?.confirm(&identity, password, stored)` 核验密码签发短期确认令牌，敏感路由挂 `require_recent_auth(max_age)` 拦截未确认请求（403 `auth_password_confirmation_required`） | 用于改密、解绑 2FA、删号等高危操作；见 [确认密码](../crates/plugins/docs/AUTH-README.md#确认密码) |
| 模拟登录 | 内置：`AuthSessions::impersonate(&ctx, &session, target)` 经 `Policy<AuthPrincipal>` 核准 `"impersonate"` 后切换身份并保留真实操作者，`stop_impersonating` 恢复 | 越权返回 403 `auth_impersonation_denied`，审计日志通过 `Identity::impersonator()` 记录真实操作人；见 [AUTH 模拟登录](../crates/plugins/docs/AUTH.md#模拟登录) 与 [Fly 模拟登录](../crates/livecell/docs/FLY.md#模拟登录) |
| 登录升级哈希与 TOTP 管理 | 内置：`PasswordVerifier::verify_and_upgrade` 在 `auth.password.hash_*` 参数调高后登录时透明产出新哈希；`TotpSetup` 提供 TOTP 绑定、确认、停用与恢复码重置 | 新哈希按旧哈希 CAS 写回；TOTP 管理接口挂在 `require_recent_auth` 之后，见 [登录时升级哈希](../crates/plugins/docs/AUTH-README.md#登录时升级哈希) |
| 认证事件 | 内置：`AuthPlugin::with_observer(observer)` 异步消费容量 1024 的 `AuthEvent` 队列（溢出丢弃计 `kxed_auth_observer_drop_total`），`with_audit_log()` 自动落表 `kxed_audit_log` | 见 [AUTH 认证事件](../crates/plugins/docs/AUTH.md#认证事件)；严禁丢失的业务动作应在登录 handler 内直接写库或提 Task |
| 认证相关邮件与 OIDC 登录 | 不做：内建认证仅含会话/令牌与可选 TOTP，不发验证/找回邮件 | 账号恢复走 `fly user password` 等运维命令；OIDC 由 `auth-oauth` 接入 |
| 授权 | 可选内置两层：`auth` 提供角色权限（`GuardAccess`）与对象级 `Policy`；`authz` 提供集中式路径级 RBAC（`AuthorizationPlugin`） | 业务内调 `require_role` / `ctx.authorize`（后台任务用 `authorize_as`），网关式路径规则用 `AuthorizationPlugin`；见 [授权入口对照](../crates/plugins/docs/AUTH.md#授权入口对照) |
| 多租户与后台 | 内置：`CurrentTenant` 与 `tenant_route` 校验租户；`#[kxed::tenant]` 实体的查询与增删改首参强制要求传入租户；`livecell-fly` 提供 `tenant_parameter` 核对 `Viewer::tenant()` | 应用层作用域隔离而非数据库 RLS：手写 `<Entity as EntityTrait>::find()`、原生 SQL 与关联查询仍须由业务自附租户条件，见 [SeaORM 多租户](../crates/plugins/docs/SEAORM.md#多租户作用域) |
| 限流 | 可选内置：`security` 提供全局与路径前缀限流，并导出 `RateLimiter` 供业务按主体限流（`security.rate_limit.backend` 选 `memory` 或 `security-redis` 的 `redis`） | 多实例生产环境配 Redis 后端或在 `fabric.allow_process_local` 显式承认 `rate_limit`；业务内调 `ctx.rate_limiter()?.check(&quota, &key).await?`，见 [Security README](../crates/plugins/docs/SECURITY.md) |
| 单节点身份 | 不做：Fabric 集群内部使用共享组密钥 `fabric.psk`（支持 `fabric.psk_accept` 无损轮换），不签发逐节点证书 | 安全边界说明见 [`SECURITY.md`](../SECURITY.md) |

#### 后台任务、Cron 与事件

| 能力 | 框架支持现状 | 接入方式与参考 |
|---|---|---|
| 后台队列存储 | 内置优先级：显式 `tasks.storage.url` > `tasks.storage.backend = "redis"` 复用 `redis.url` > SQL 业务库 `database.url`（需开对应 `task-*`）> `task-sqlite` 本地 `kxed-tasks.sqlite`（均无则内存运行并写 warn）；支持 Postgres、MySQL 与 Redis（`task-redis*`） | 单机零配置；多实例选共享 SQL（显式开启对应 `task-postgres`/`task-mysql`/`task-sqlite`）或设 `tasks.storage.backend = "redis"` 复用 `RedisPlugin` 的 `redis.url`，需 `.within(&txn)` 时选同一 SQL 库；见 [Task 存储协议](../crates/runtime/docs/STORAGE.md) 与 [Redis 存储](../crates/runtime/docs/REDIS.md) |
| Task 与业务事务同提交 | SQL 存储内置：`ctx.submit(task).within(&txn)` 在同一 SQL 库的 SeaORM 事务内原子写入，跨库报错 500 `task_transaction_database_mismatch`（[TASK 第 4 节](../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)） | 写事务须用 `db.begin_write()` 开启；Redis 与内存模式不支持，需事务一致时由业务自建 outbox |
| 批量提交 Task | 内置：`ctx.submit_all(tasks).await?` 在单事务或单脚本内原子接纳至多 1000 条同类型 Task（超限回 `TooLarge`，幂等冲突整批回 `IdempotencyConflict`） | 提交确认丢失回 `Storage(CommitUnknown(id))`；需逐条设置 `.at`/`.key` 或并入业务事务 `.within(&txn)` 时改用单条 `ctx.submit` |
| Task 死信、优先级与队列分组 | 内置：`#[task(dead_letter)]`、`#[task(priority = "..")]`、`#[task(queue = "..")]`（[TASK 第 1 节](../crates/runtime/docs/TASK.md#1-封闭类型和声明)），配套 `TaskService` 接口与 `task dead list/retry/purge` 命令 | 行为见 [TASK 第 8 节](../crates/runtime/docs/TASK.md#8-死信优先级与队列分组)、命令见 [运维命令教程](guide/04-commands.md)、示例见 [task-queues](../examples/task-queues/README.md) |
| Task 优先级防饿死 | 不做动态优先级老化提升，高优任务持续打满时同队列低优任务会排队等待 | 将需要保底吞吐的低优任务拆入独立队列 `#[task(queue = "..")]` 并单独配 `tasks.queues.<name>.concurrency` |
| 按配置改队列 | 内置：集群一致键 `tasks.routes.<声明名> = "<队列名>"` 将指定 Normal Task（含别名旧记录）改投至目标队列，指向未声明名字时以 `UndeclaredRoute` 拒绝启动 | 不提供提交期动态 `.queue(..)`；同一函数需分流两个队列时声明两个 Task 外壳结构体，见 [死信、优先级与队列](guide/10-tasks.md#死信优先级与队列) |
| 按名字或队列批量取消 Task | 内置：`TaskService::cancel_pending(name, queue, limit)` 与破坏性命令 `task cancel --all [--name <task>] [--queue <queue>]` 批量取消未开始记录（单批至多 10000 条） | 返回 `PendingCancelReport { cancelled, more }`，`more` 为真时继续执行；按业务字段精准作废请在业务表打标并在 `run` 开头跳过 |
| Task 推迟自己 | 内置：handler 内调 `ctx.snooze_for(delay)?` 后返回 `Ok`，记录退回 `Scheduled`（上限 30 天），到期沿用原 attempt 续跑，不扣重试次数（[TASK 第 4 节](../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)） | 外部前置条件未就绪时调用；需重置重试计数或更换输入参数时改用 `ctx.submit(..).after(delay)` |
| Task 业务检查点续跑 | 内置：`ctx.checkpoint(&state).await?` 在当前租约下保存阶段进度（不超过 `max_input`），重试或故障接管后通过 `ctx.last_checkpoint::<S>()?` 读回 | 长任务每跑完一段保存一次检查点；可拆分为并行独立子项的批处理优先用 `MapTask` |
| Task 滚动预排空与协作交还 | 内置：`ctx.is_draining()` / `ctx.drain_token()` 独立感知停机或 `POST /drain/tasks` 预排空，`ctx.yield_for_handoff(&state).await` 保存检查点并零延迟释放租约退回 `Queued`（503 `task_handoff_draining`，不耗业务重试） | 内网管理端口暴露 `GET/POST /drain/tasks`，底层由 `TaskService::begin_task_drain()` / `task_drain_status()`（`kxed_runtime::task::TaskDrainStatus`）驱动；见 [TASK 第 4 节](../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等) |
| Task 中间件 | 内置：`App::task_middleware(m)` 注册全局 `TaskMiddleware`，由外向内包裹每次 Normal Task 执行尝试；不做按单个声明挂载的中间件 | 统一日志、埋点或上下文注入写中间件；并发互斥与限速直接用声明属性 `exclusive`、`rate` |
| Task 积压统计 | 内置：`TaskService::backlog()` 按声明 `name` 汇总共享存储中各非终态计数 `TaskBacklog`（`unfinished`、`scheduled`、`due`、`queued`、`running` 等） | 命令行查 `task list` 与 `stat`，代码调 `backlog()`（测试中 `TestApp::drain_tasks` 按 `due + queued` 判空） |
| 积压阈值命令 | 内置：`task list --name <task> --max <COUNT>` 在该任务 `unfinished > COUNT` 时退出 1（否则退出 0；漏传 `--name` 退出 64） | 供外部监控脚本按进程退出码触发积压告警；见 [内建命令](guide/04-commands.md#内建命令) |
| Task 标签 | 不做存储层任意键值标签检索 | 需按订单、用户反查任务时把 `TaskHandle` 的 `TaskId` 存入业务表；按任务种类看积压直接调 `backlog()` |
| 逐次退避表与 Cron 便捷构造 | 内置：`RetryPolicy::steps(max_attempts, &[..])`（1..=16 步，单步 `<= 1h`，越界返 `TaskOptionsError`）与 UTC 构造器 `CronSchedule::hourly_at` / `daily_at` / `weekly_at` | 例如 `CronSchedule::daily_at(9, 30)?`；带本地时区的计划写 `CRON_TZ=` 表达式，见 [Cron 教程](guide/11-cron.md#表达式) |
| Cron 本地时区与夏令时 | 内置：表达式支持 `CRON_TZ=<IANA 时区>` 前缀，时区库随二进制静态打包（[TASK 第 5 节](../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence)） | 夏令时拨快跳过的时刻当天不跑，拨回重复的时刻只跑第一次；每日关键任务建议避开 01:00-03:00 或改用 UTC |
| Cron 错过触发与防重叠 | 持久模式内置：`CronSchedule` 支持 `.with_misfire(Latest \| CatchUp \| Skip)`（`Skip` 容忍窗为 `tasks.cron.misfire_grace`）与 `.with_overlap(Allow \| Skip \| Queue)` | 全集群按持久计划表统一协调执行；显式内存模式仅支持默认策略，落后合并计入 `skipped` |
| Event 至少一次送达 | 内置：`ctx.emit(event).await` 为每个 `#[on(E, durable)]` 订阅者写入一条持久 Task，失败按 `CallFailure::class()` 退避重试或进死信（[EVENT 第 1 节](../crates/runtime/docs/EVENT.md#1-发布与投递)） | 需与业务写库原子同提交时调 `.within(&txn)`（要求同一 SQL 库，全部订阅者在事务提交后执行） |
| Event 历史与离线补收 | 不做：普通与 `every_process` 事件是内存有界扇出，不留历史日志 | 不能丢的业务副作用标 `durable`；需要按偏移量无限回放事件流时接入专用消息队列 |
| 模型事件 | 不做 ORM 保存时隐式派发全局事件 | 在业务写入处显式写 `ctx.emit(..).within(&txn)`；仅限同连接纯数据库附带写入且不读 `AppCtx` 时可用 SeaORM `ActiveModelBehavior::after_save`（Fly 后台不触发它） |
| PostgreSQL `LISTEN`/`NOTIFY` | 不做内置桥接 | 应用进程间通知直接用 Event；需监听外部系统写入的 `NOTIFY` 时自写 Plugin 用同版 `sqlx` `PgListener` 并在 `drain` 退出 |
| 事务邮件（通知、回执） | 由应用接入：框架不绑定特定邮件协议客户端 | 在 `#[on(E, durable)]`、`#[task(dead_letter, retry = "at_least_once")]` 或 `NotifyChannel` 内调用 lettre 等 SDK，并用 `ctx.delivery_key()` 去重；见 [mailer 示例](../examples/mailer/README.md) |

#### 实时连接、Presence 与有状态实体

| 能力 | 框架支持现状 | 接入方式与参考 |
|---|---|---|
| Server-Sent Events | 内置：`kxed::http::sse::Sse::new(&ctx, stream)`，默认 15s 保活心跳，停机 drain 自动下发 `event: kxed.drain`，带登录态每秒至多复查一次 | 直接在 HTTP handler 返回 `Sse`；见[第 5.1 节 SSE](#server-sent-events-与长响应)与 [http-features](../examples/http-features/README.md) |
| 在线状态与房间成员 | 内置：在线单查/计数、跨节点 topic 成员聚合查询，以及 `join_with` / presence 频道的实时进出跟踪 | 经 `AppCtxPresence` 查本机副本或跨节点聚合（不能替代实际 `push` 结局，见 [PRESENCE 第 1 节](../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast) 与 [`crates/runtime/docs/PRESENCE-GUIDE.md`](../crates/runtime/docs/PRESENCE-GUIDE.md#topic-成员查询)） |
| push 与 broadcast 顺序与补偿 | 不做：跨节点单播与房间广播不保证保序到达，断线期间丢帧不补发（[PRESENCE 第 1 节](../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)） | 要求严格保序或断线续传的场景使用 `delivery = "reliable"` 的 `#[subscription]`，或在载荷内自附序号由客户端回源拉取 |
| relay 通道与 topic 订阅 | 内置：`App::socket(path, Socket::new().relay::<E>("room.{id}"))` 直接透传匹配模式的客户端事件，单连接上限 256 个 topic | 透传帧不附带服务端认证身份，需鉴权或写库的交互请用 `/_rpc/ws` procedure；见 [relay 通道](WEBSOCKET.md#relay-通道) |
| 客户端事件转发 | 内置：`Socket::relay::<E>(pattern)` 校验结构后将浏览器 `channel.emit("E", body)` 广播给同 topic 其余连接 | 单包上限 4 KiB，每连接 10 帧/s、本进程每 topic 50 帧/s（超限回 413 `body_too_large` 或 429 `rate_limited`）；见[第 5.2 节订阅帧](#订阅帧) |
| WebSocket 出站按接收方改写 | 内置：`ws.filter_outbound(\|topic, frame\| -> Option<WsFrame>)` 在房间广播进入连接队列前同步裁剪或丢弃 | 返回 `Some` 发送、`None` 或 panic（计 `kxed_topic_outbound_filter_panic_total`）丢弃；单播 `send*` / `push` 与成员帧不经过它，见[第 5.2 节](#52-websocket) |
| 服务端代码订阅 topic | 内置：`ctx.subscribe_topic(topic)?` 返回缓冲 64 条的 `TopicSubscription` 流，消费过慢丢弃新帧并以 503 `topic_lagged` 结束 | 调 `message?.is(name)` / `decode::<E>()?` 读取；不可丢失的业务处理请改用 `durable` Event，见 [服务端订阅 topic](WEBSOCKET.md#服务端订阅-topic) |

#### 服务端界面（Livecell 与 Fly）

| 能力 | 框架支持现状 | 接入方式与参考 |
|---|---|---|
| 服务端驱动交互页面 | 可选内置：`livecell` 提供服务端状态组件与跨节点代理，`livecell-sdui` 提供通用组件，`livecell-fly` 与 `livecell-fly-seaorm` 提供后台 CRUD 面板与账户管理 | 注册 `LivecellPlugin`；见 [Livecell 合同](../crates/livecell/docs/LIVECELL.md)、[SDUI](../crates/livecell/docs/SDUI.md)、[Fly 合同](../crates/livecell/docs/FLY.md) 与 [Fly 教程](../crates/livecell/docs/FLY-GUIDE.md) |
| 服务端模板 | 可选内置：`templates` feature（MiniJinja 3.1），支持 `templates.dir`、`[templates.sites.<namespace>]` 多站点模板隔离与 `with_embedded` 嵌入，内置 `kxed` 自动上下文、多语言 `t()`、`asset_url()`、`csrf_field()`、`route()` 与局部块刷新 | 注册 `TemplatesPlugin`（支持 `with_site_dir`/`with_site_embedded`/`with_site_fallback`/`with_asset_manifest`），调用 `render_template` 或 `render_for_site`；见 [templates README](../crates/plugins/docs/TEMPLATES.md) |
| 表单校验错误与原输入回显 | 可选内置：`Session::flash_input(&input, &error)` 与 `take_input::<T>()` 暂存原输入与字段错误，自动剔除名含 `password` 的字段（`flash_input_except` 可追加剔除项） | `Valid<Form<T>>` 固定回 422 JSON；传统服务端渲染表单提取 `Form<T>` 手动调 `validate()` 并在失败后闪存重定向，见 [表单校验失败后重渲染](../crates/plugins/docs/TEMPLATES.md#表单校验失败后重渲染) |
| 自定义 HTML 错误页 | 可选内置：`TemplatesPlugin::with_error_pages("errors")` 在 `ErrorPages` 阶段渲染 `errors/<status>.html`（回退 `4xx.html`/`5xx.html`），多站点按 `SitePolicy` -> 站点配置 -> 全局目录逐级回退 | 模板接收 `status`、`code`、`request_id`；底层连接准入直接生成的 408/413/500/503/504 与维护页不经过它，见 [templates 错误页](../crates/plugins/docs/TEMPLATES.md#错误页) |
| i18n（多语言本地化） | Livecell 内置语言协商；HTTP `I18nPlugin` 加载 `i18n.dir` 与 `[i18n.sites.<catalog>]` 分层词库，Cookie 默认按 `app.slug` 派生 `<slug>_locale`（兼容回退 `kxed_locale`） | 提取 `RequestLanguage`（支持 `switch_cookie_auto` 协议感知 `Secure`）或调 `ctx.site_i18n()`；见 [教程](guide/21-i18n-templates.md)、[`I18N.md`](../crates/plugins/docs/I18N.md) 与 [`SDUI.md`](../crates/livecell/docs/SDUI.md#界面语言) |
| Livecell 大列表差量 | 内置：`EventCtx::stream_insert(name, key, html, StreamAt)` 与 `stream_delete(name, key)` 对浏览器 `data-kxed-stream` 容器做 DOM 增量插删与 `.limit(n)` 截断 | 服务端内存无需驻留完整大列表；见 [列表差量](../crates/livecell/docs/LIVECELL.md#列表差量) |
| Livecell mount 期异步加载 | 内置：`mount` 中调用 `ctx.load_async(key, future)` 先秒出骨架屏，异步完成后经 `info` 回调局部重绘（仅首次加载与路由跳转生效） | 首屏渲染占位态，`info` 内按 `message.is(key)` 填回数据；见 [mount 期异步加载](../crates/livecell/docs/LIVECELL.md#mount-期异步加载) |
| Livecell 事件中途输出 | 内置：`EventCtx::append_html(target, html)` 在事件未返回前向 `lc-{target}` 实时追加流式片段（单次事件上限 256 帧）；不做轮询指令 | 流式输出结束后更新组件终态或调 `skip_render()`；见 [事件中途追加片段](../crates/livecell/docs/LIVECELL.md#事件中途追加片段) |
| Livecell 表单上传与直传对象存储 | 内置：`FileUpload` 与 `ImageUpload` 原生表单组件支持 MIME/扩展名白名单、字节与数量前后端双端校验、服务端 Multipart（`upload_url`）与直传签名（`presign_url` / `direct()`）；`ImageUpload` 默认限定常用图片 MIME 并提供本地实时缩略图预览、宽高/比例提示与一键移除 | 直传对象存储需开启 `livecell-object-store` 并配置 CSP `connect-src` 与存储桶 CORS；见 [直传对象存储](../crates/livecell/docs/LIVECELL.md#直传对象存储) |
| 队列看板 | `livecell-fly` 提供 `QueuesResource`（队列启停与积压明细）与 `DeadLettersResource`（死信重放与清空）。应用的 `Authorizer` 判定访问和操作权限 | 通过 `FlyPanels::queue_admin()` 获取队列服务。见 [FLY 队列页与死信页](../crates/livecell/docs/FLY.md#队列页与死信页)，历史趋势配 `/metrics` 与 [`grafana-kxed.json`](../deploy/observability/grafana-kxed.json) |
| Fly 跨 Resource 全局搜索 | 内置：`Panel::with_global_search()` 并发调用各资源的 `global_search(viewer, query)`（受 `AUTHORIZE_CONCURRENCY` 约束）并逐条复核 `View` 权限 | 海量文本可在实现内转调 `search` 插件；见 [FLY 全局搜索](../crates/livecell/docs/FLY.md#全局搜索) |
| Fly 通知中心 | 内置：`Panel::database_notifications(source)` 挂载顶栏未读铃铛与通知抽屉，同开 `notify` 时用 `FlyPanels::notifications()` 一键接入并实时推送刷新 | 事务内仅选 `database` 通道的通知在下次打开抽屉时刷新；见 [FLY 通知中心](../crates/livecell/docs/FLY.md#通知中心) |
| Fly 账户与成员管理页 | 应用的 `Authorizer` 分别判定成员页 `MembersResource`、用户页 `UsersResource` 和租户页 `TenantsResource` 的权限。租户页仅在 `Tenancy::Multi` 下可用 | 应用用 `with_initial_role` 指定新租户首位成员的角色。未配置或角色名无效时，获授权的用户只能查看租户。`with_role_labels` 只设置账户菜单中的角色显示名。见[内置成员页与用户管理页](../crates/livecell/docs/FLY.md#内置成员页与用户管理页)与 [fly-tenant](../examples/fly-tenant/README.md) |
| Fly 回收站与恢复 | 内置：`access(viewer, None)` 显式放行 `ResourceOperation::Restore`（不含在 `ResourceAccess::all()` 内）后展示 `trashed=1` 视图，调用 `list_deleted` 与逐行重鉴权的 `restore` | 过期软删除物理清理仍走 Cron 任务；见 [FLY 回收站](../crates/livecell/docs/FLY.md#回收站) |
| Fly 表格导出与导入 | 内置：资源声明 `ExportAction::make()` / `ImportAction::make()` 且授权通过时，自动挂载 `{list}/export`（上限 10000 行带 BOM CSV）与 `{list}/import`（上限 1000 行 / 2 MiB） | 仅适用于挂在 `FlyAccountPlugin::with_panels` 下的面板；超万行大表异步导出请写 [自定义动作](../crates/livecell/docs/FLY.md#自定义动作)，见 [导出与导入](../crates/livecell/docs/FLY.md#导出与导入) |
| Fly 自助注册页 | 内置（默认关闭）：`FlyAccountPlugin::seaorm(..)?.with_registration()` 开启 `{base}/register`，与登录共用按源限流并自动轮换会话 | 自定义 JSON 注册调 `ctx.fly_accounts()?.register(..)` 并放行匿名路径；见 [自助注册](../crates/livecell/docs/FLY.md#自助注册) |
| Fly 跨应用 SSO 与导航降级 | 内置：`FlySsoConfig`（`[fly.accounts.sso]`、`with_sso`）支持共享 Redis / SQL DB / AEAD Cookie-Session 跨应用登录漫游与 `login_url` + `next` 白名单跳转；`Panel::with_apps` + `AppLink` + `AppSwitcherMode`（`Auto`/`Menu`/`Panel`/`Launcher`）提供支持一级分类、二级折叠目录与即时搜索的侧栏多应用切换器；Livecell `data-livecell-navigate` 支持 `data-livecell-base` 边界放行及非片段响应自动整页降级 | 未开启 `sso.enabled` 或未配置 `with_apps` 时 100% 保持原隔离语义与零 DOM 变化；见 [跨应用统一登录态](../crates/livecell/docs/FLY-GUIDE.md#跨应用统一登录态sso) |
| Fly 一次性密文回显 | 内置：`SecretRevealStore` + `OneTimeSecret` + `SecretReveal`（在 `ResourceContract::secret_reveal()` 挂载），按当前 `Viewer` 的 `(guard, subject, auth_session, tenant, impersonator)` 会话绑定、Take-Once 首次渲染即销毁 + 默认 60s（`DEFAULT_SECRET_TTL`）TTL 过期清理，`Debug` 输出 `[REDACTED]` 且 `Drop` 清零明文 | 业务在 `create` 或自定义 `ResourceAction` 签发 API Token / HMAC 密钥后调 `put(viewer, OneTimeSecret::new(...))`，页面自动渲染警示卡片与 `data-livecell-copy` 一键复制按钮；不进 `schema_state()`，绝不向其他会话或只读 viewer 泄露 |
| Fly 表单三件套（`FormData` / `options_async` / `SecretInput`） | 内置：`FormData` 类型安全提取器（`required_str`、`opt_trimmed`、`opt_secret`、`i64_lenient`、`opt_i64_lenient`、`u64_lenient`、`opt_u64_lenient`、`bool_or`、`opt_bool`、`string_list`，失败返回带字段名与多语言文案的 `ResourceError` / `ResourceError::validation`）；`Select::options_async` 与 `SelectFilter::options_async` 在 Fly 新建/编辑/列表页 `mount` 时通过 `try_join_all` 并发预加载并缓存注入；`SecretInput` 脱敏密码框编辑态永不回显密文且留空 `dehydrate` 自动归一为 `Value::Null` | 业务无需手写 `mount_form + _meta` 选项透传与手工 JSON 解析样板；密钥字段配合 `FormData::opt_secret(field)` 区分「保持不变 `None`」与「写入新密钥 `Some(secret)`」，无缝对接 `kxed::crypto::encrypt_secret` / `AppKeyRing` |
| 声明式四元组权限策略与配置驱动时区 | 内置：`QuadPolicy`（`kxed::plugins::mesh::iam`）以单一事实源同时驱动 `policy.access(viewer)` / `policy.can_action(viewer, action)` 与 `policy.permission_specs()`（`AppManifest::with_policy` / `with_permissions`）；`FlyConfig`（`[fly]` 的 `default_timezone` / `pinned_timezones`）与 `TimezoneSwitcher::from_config` 统一校验归一化 IANA 时区并由 `Panel` / `FlyPanels` 自动继承 | `QuadPolicy::new(app, domain, resource).crud().action("approve", "审批")` 一次声明同时用于 `ResourceContract::access` 与 `AppManifest`；配置 `[fly]` 后 `Panel::new(..., accounts)` 自动继承时区切换器与默认时区，未配置 `[fly]` 时零 DOM 变化；见 [配置参考](CONFIGURATION.md#配置键) |

#### 配置、运维与测试

| 能力 | 框架支持现状 | 接入方式与参考 |
|---|---|---|
| 应用运维命令 | 内置：同一二进制无参或 `serve` 启动服务，带子命令执行完即退（分离线档与启动档，见[第 2 节](#2-应用依赖和入口)与[第 2.1 节](#21-命令进程)）；支持 `#[derive(Command)]` 自定义扩展 | 写法见 [运维命令教程](guide/04-commands.md)；结构变更用 `migrate up`，开发样例数据用 `Seeder`（`db seed`） |
| 依赖自检命令 | 内置：`./app doctor` 拉起全部插件并运行一轮 `App::health_check`，输出脱敏 PASS/FAIL/UNKNOWN（含脱敏根因与 `remediation` 修复建议，插件阶段失败时附带 `config_check` 摘要；`--json` 输出 `{status, checks}`），任一失败退出 69 | 静态配置检查用 `./app config check`（[配置预检](CONFIGURATION.md#配置预检)），运行期探针看 `/readyz`（[就绪检查](guide/03-config.md#就绪检查)） |
| 命令单实例互斥 | 不做 `#[command(isolated)]` 属性宏 | 命令体内调 `ctx.cache()?.run_exclusive(key, ttl, ..)`（配 Redis 后端），拿不到锁返回 503 并以 69 退出；见 [写一条命令](guide/04-commands.md#写一条命令) |
| 交互式控制台 | 不做动态语言式 REPL | 一次性线上数据修复写成启动档 `#[derive(Command)]`，执行 `./app <命令>` 跑完安全退出 |
| 维护模式 | 内置：`./app down` 写共享存储控制行（无库写本地 `kxed-maintenance` 文件），各节点在一个 `tasks.storage.poll_interval`（默认 100ms）内对业务请求返回 503 `maintenance`；`./app up` 恢复 | `--secret`（或 `--secret-stdin`）可生成 `/_kxed/maintenance/<secret>` 预览绕过 cookie，`App::maintenance_page` 定制响应页；见 [维护模式](../crates/kxed/src/protocol/http/maintenance/README.md) |
| 出站 HTTP 调用 | 可选内置：`http-client` 提供共享连接池 `HttpClientPlugin`，经 `ctx.http()?` 发起调用，`HttpClientError` 原生实现 `CallFailure` | 用 `.retry(attempts, backoff)` 重试、测试注入 `HttpFake`，请求外部不可信 URL 必开 `only_public_targets()` 防 SSRF；见 [http-client README](../crates/plugins/docs/HTTP-CLIENT.md) |
| 站内与在线推送通知 | 可选内置：`notify` 提供 `NotifyPlugin`，`Notification` 按 `via` 同时投递站内信（支持 `.within(&txn)`）、在线实时推送与自定义 `NotifyChannel` outbox | 在 `SeaOrmPlugin` 后注册并合入 `NotifyStore::migrations()`；见 [Notify README](../crates/plugins/docs/NOTIFY.md) |
| 功能开关与运行期设置 | 可选内置：`features` 提供 `FeaturesPlugin`（`kxed_features` 动态覆盖表、`require_feature` 路由层与 Fly `FeaturesPage`）；`settings` 提供版本化 `SettingsPlugin`（存 `kxed_settings`，配 Fly `SettingsPage`） | 在 `SeaOrmPlugin` 后注册并合入各自 `migrations()`；见 [features README](../crates/plugins/docs/FEATURES.md) 与 [settings README](../crates/plugins/docs/SETTINGS.md) |
| OpenTelemetry | 可选内置：`otel` feature，经 `telemetry.*` OTLP/HTTP 导出链路、日志与指标，跨进程自动携带 25 字节追踪上下文 | 跨节点 Event、Resident 与 Task 自动挂入父链路；Collector 对接见 [observability](../deploy/observability/README.md#经-opentelemetry-collector-汇入) |
| 错误上报 | 内置：`App::report_errors(reporter)` 将 HTTP 5xx、被捕获 panic、失败 Task 与失败 Event 订阅统一封装为脱敏 `ErrorEvent` 回调，支持 `dont_report` 与 `report_sample` | 在回调内转发至 Sentry 或企业告警（不含业务错误原文）；见 [错误上报合同](../crates/core/src/report/README.md) |
| 逐请求访问日志 | 内置（默认开启）：`server.http.access_log.enabled = true` 向 target `kxed::access` 输出 INFO 访问摘要（`method`、`route`、`status`、`elapsed_ms`、`request_id`、`client_ip`） | 可通过配置或 `RUST_LOG=info,kxed::access=off` 关闭；分路由耗时分位看 `kxed_http_request_duration_seconds` |
| 日志文件滚动 | 内置按天切分：`Logging::from_env()?.file(dir, LogRotation::Daily).max_files(n)` 写 `<程序名>.<YYYY-MM-DD>.log`（默认留 7 天，满缓冲丢行计 `kxed_log_line_drop_total`） | 容器与 systemd 部署保持写标准输出；裸机无采集器时启用，按体积切分交外部 logrotate |
| 慢请求与慢 Task 单条记录 | 内置：`server.http.slow_request_threshold`（`0s` 或 `1ms`..=`60s`）与 `tasks.slow_threshold`（`0s` 或 `1ms`..=`24h`，单任务 `#[task(slow = "5s")]` 覆盖）超阈值每 10s 限频写 WARN | 结合直方图指标定位长尾（阻塞工作线程另看 `server.slow_poll_threshold`）；见 [observability](../deploy/observability/README.md) |
| 请求调试记录 | 可选内置：`inspect` 的 `InspectPlugin` 在内存环形缓冲保留最近 `inspect.max_entries`（默认 1000，上限 10000）条请求与脱敏 SQL 形状，在运维端口暴露 `GET /inspect/requests` | release 构建需显式设 `inspect.enabled = true`，Fly 配套提供 `ops::RequestsResource`；见 [inspect README](../crates/plugins/docs/INSPECT.md) |
| 测试工具 | 可选内置：`testing` 提供随机回环端口 `TestApp`、链式响应断言、模拟身份 `acting_as`、带 Cookie 客户端 `session_client` 及后台任务/事件/推送记录器 | 同开 `seaorm-*` 附带 `Factory` / `TestDatabase`，同开 `http-client` 附带 `HttpFake`；见 [HTTP 参考](HTTP.md#testapp-方法) 与 [testing README](../crates/kxed/src/testing/README.md) |
| 浏览器端到端测试 | 可选内置：`testing` 结合 `livecell` 提供 `LiveBrowser` 驱动本机无头 Chrome（`KXED_BROWSER_CHROME`），支持 `visit`、`click`、`fill`、`assert_see` 等交互断言 | 纯服务端组件单测优先用无浏览器的 `LiveTest`；见 [浏览器测试驱动](../crates/livecell/docs/LIVECELL.md#浏览器测试驱动) |
| 拨动测试时钟触发延迟 Task | 内置：`app.clock().travel(..)` 前推应用逻辑时钟以立即触发延迟 Task 与重试退避，随后调 `drain_tasks()` 等待跑完 | Redis TTL、全局限流与内存会话走单调钟或外部时钟，测试中用短窗口验证；见 [Task 的测试](guide/10-tasks.md#测试) |
| 拨动测试时钟补跑 Cron | 内置：`TestApp::sync_cron_clock()` 按测试时钟偏移量反向搬移持久计划游标（生成新代次，原 `CronHandle` 失效） | 仅持久模式生效，显式内存模式 Cron 不跟随拨钟 |
| 快照测试（insta） | 不做二次封装 | 直接引入 `insta`，用 `TestResponse::json_redacted(&["/id"])` 抹平动态字段后交 `assert_json_snapshot!`；见 [快照测试教程](guide/29-snapshot-tests.md) |
| Mock 数据库 | 不开启 SeaORM `MockDatabase` | 统一用 `sqlite::memory:` 跑真实迁移，或用 `TestDatabase` 验证真实 SQL 行为 |
| 通用替身（Mail/Bus Fake） | 不内置抽象总线替身（HTTP 出站用 `HttpFake`，内置能力直接查 `TestApp` 记录表） | 外部 SDK 自定业务 trait（如 `Arc<dyn Mailer>`），生产与测试分别经 `App::provide` 注入真实客户端与内存替身 |
| 开发期改代码自动重启 | kxed 二进制不监听文件、不内置热重启守护进程 | 纯后端开发使用外部 `bacon` 或 `watchexec` 监听源码重跑 `cargo run`；前后端分离开发可由 Vite 插件在 Vite 进程内构建并重启后端（也支持 `attach` 模式接外部工具） |
| 超过 32 个活实例 | 不支持：32 是全网状会话与放置探针 `O(N²)` 的硬上限；超限时仅 Resident 与内存 Cron 拒绝新激活，无状态协议与持久 Task 照常运行 | 由 [BENCH O7](../benchmark/docs/BENCH.md#34-多进程-fabric-门禁) 33 节点用例验证；扩容拆分见 [扩容指南](SCALING.md#32-个活进程上限) |
| Windows 平台 | 仅保证 `kxed-core`、`kxed` 与 `kxed-runtime` 通过交叉 `cargo check`（`windows-check`），不做服务端运行验证 | 服务端运行在 Linux，macOS 供本地开发；见 [容量与限制](LIMITS.md#3-平台边界) |

#### 补充细则：协议、分页、上传与可观测

- **OpenAPI 与 AsyncAPI 自动投影**：普通路由标 `#[utoipa::path]`，设 `openapi.docs_path` 即挂 Scalar 文档页，`Collection<T>`、`PageQuery`、`CursorQuery` 与 `AppErr` 自带 schema；对外 procedure 免注解自动生成 `POST /_rpc/{name}` 及声明的 REST 路径项，流元素写在 `x-kxed-stream`，订阅事件另生成 `/asyncapi.json`。
- **原生升级旁路**：`App::ws_with_protocols` 负责协商 `Sec-WebSocket-Protocol`；经 `axum_router` 挂载的原生 `WebSocketUpgrade` 不纳入框架连接配额表。
- **multipart 嗅探与分片直传**：总长受 `server.http.max_body_bytes` 与 `security.max_body_bytes` 较小值约束（超限 413 断连）。`FileRule`（支持 `.field(name, rule)` 覆盖）校验单文件大小（413 `file_too_large`）、总字段数（413 `too_many_fields`）及前 8 KiB 魔数类型（422 `validation_failed`、规则 `file_type`，忽略客户端声明头且 SVG 不算 `image/*`）。同开 `object-store` 时 `FilePart::store(&stores, &path)` 自动按 8 MiB 阈值选单次 PUT 或分片上传（中断自动 abort）。
- **分页字段与死信游标**：页码版 `meta` 含 `page`、`per_page`、`total`、`last_page`；游标版（`paginate_json`、`cursor_json`、`cursor_json_desc`）含 `limit`、`next_cursor`、`has_more`，游标为最长 2048 字节的 base64url JSON 数组（仅编码不防篡改，非法参数响应附 `parameter`）。`TaskService::dead_letters`（`limit` 1..=256）与 `task dead list --json` 输出 `{items, next}`（含 `id`、`name`、`failed_at_ms`、`code`、`message`）。
- **命名路由安全编码**：普通路径参数拒绝 `/`、`.` 与 `..`（防生成 `%2F`/`%2E` 触发鉴权层 400）；通配段 `{*rest}` 保留 `/` 但拒绝空段与点段（防拼出 `//host` 站外跳转）。
- **OpenTelemetry 与访问日志边界**：默认导出 `http.server.request.duration` 与 `http.server.active_requests`；`telemetry.logs.enabled`（默认 `false`，级别 `info`）走 `/v1/logs` 并过滤底层网络库自身日志；`telemetry.metrics.enabled` 按 `telemetry.metrics.interval` 周期原名导出 `/metrics` 全部指标。准入前 503 仅计 `kxed_http_request_admission_reject_total`；`ctx.after_response` 继承原请求 `request_id`、身份与客户端 IP，执行时限为 `server.http.handler_timeout`。

#### 补充细则：在线查询与出站 HTTP 错误码

- **在线计数与跨节点房间成员聚合**：`is_online`、`online_count` 读本机副本（高频展示勿调逐分片加锁的 `online_count_local`）。`topic_members(topic, limit)` 跨集群去重聚合（`limit <= 1024`，单节点回包 64 KiB，2s 超时记入 `unreachable`，参数非法回 400 `presence_invalid_topic` / `presence_invalid_limit`；单实例在途上限 `MAX_CONCURRENT_TOPIC_MEMBER_QUERIES = 64`，余量不足 `min(对端数, 8)` 回 503 `presence_topic_members_busy`）。
- **房间成员元数据与服务端订阅**：`Ws::join_with(topic, meta)`（元数据至多 512 字节，单实例 16384 条）由 `ctx.topic_presence(topic, limit)`、`ctx.has_topic_presence(topic)` 与 `ctx.topic_presence_count(topic)` 零跨进程请求读取，本进程订阅存在性由 `ctx.has_topic_subscribers_local(topic)` 判定；`ctx.subscribe_topic` 计入 `kxed_connection_registry_entries`，满队丢弃计 `kxed_topic_subscription_drop_total`。
- **`HttpClientError` 可重试与未知分类**：未执行（`NotExecuted`，均转 503）含建连/上游 503/408 的 `http_client_unavailable`、上游 429 的 `http_client_rate_limited`（透传 `Retry-After`）、发出前耗尽 `deadline()` 的 `http_client_deadline_exceeded`、等不到 `max_in_flight` 的 `http_client_busy`。结果未知（`Indeterminate`）含超时或等不到 `max_in_flight_response_bytes` 的 504 `http_client_timeout`、断连 502 `http_client_transfer_failed`、上游其他 5xx 的 502 `http_client_server_error`。
- **`HttpClientError` 定论分类**：结局已定（`Settled`）含上游 4xx / 未跟随 3xx 的 502 `http_client_rejected`（调 `response()` 取回包）、超 16 MiB 的 502 `http_client_response_too_large`、解码失败 502 `http_client_invalid_response`、非法请求 500 `http_client_invalid_request`、`HttpFake` 漏网 500 `http_client_fake_route_not_found`，以及请求级 `only_public_targets()` 拦截内网的 422 `http_client_private_target_denied` 与全局拦截的 500 `http_client_private_upstream_denied`。

#### 补充细则：缓存、锁、存储联动与多语言

- **`Cache` 操作与分布式锁**：提供 `get`、`insert*`、`insert_if_absent`（Redis `SET NX PX`）、`compare_and_swap`、`sorted*`、`increment`、`get_or_compute*`、`touch` 与 `tags`（共用 Redis 须设 `maxmemory-policy` 为 `noeviction`，见 [Redis 后端](../crates/plugins/docs/CACHE.md#redis-后端)）。`CacheLock` 仅删自身持有的锁（支持 `into_owner` / `restore_lock`）；CLI 单实例互斥可用 `run_exclusive` 在未拿到锁时返回 503（如 `orders_reconcile_busy`）。
- **SeaORM 特性联动与串行迁移**：启用 `seaorm-*` 会自动为已选的 `auth`、`session`、`livecell-fly` 与同名 SQL Task 存储开启对应数据库驱动；串行迁移在 Postgres 用咨询锁、MySQL/TiDB 用 `GET_LOCK`、SQLite 用 IMMEDIATE 事务（`SeaOrmAccountService::migrations()` 须排在最前；`#[audit(history)]` 不拦截批量条件更新与 `prune_deleted`）。
- **对象存储流式传输与积压查询期限**：`get`/`put` 适合常规小对象，大文件请用 `signed_url`、`reader`/`writer` 或支持 HTTP `Range`（206/416）的 `download`/`inline`。`TaskService::backlog()` 的超时取 `tasks.storage.startup_timeout`（默认 10s，上限 300s，超限回 `TaskControlError::Timeout`）；自建存储不支持批量写入时 `submit_all` 返回 `Storage(UnsupportedBackend)`。
- **i18n 语言协商与 ICU4X 格式化**：HTTP `RequestLanguage` 按 `kxed_locale` cookie、账户偏好 `prefer`、`Accept-Language` 与 `i18n.default_locale` 顺序协商；数字、货币、日期及 Fluent `NUMBER` / `DATETIME` 统一由 ICU4X 按当前 `Locale` 格式化（见 [kxed-i18n README](../crates/i18n/README.md#数字金额与日期)）。`Valid<..>` 字段校验错误依次查找 `validation-<rule>--<field>` 与 `validation-<rule>` 词条（见 [校验文案](../crates/plugins/docs/I18N.md#校验文案)）。

#### 补充细则：账户、授权、限流、通知与内建命令

- **通用认证限流错误码与账户契约**：通用身份无关三维防撞库 `AuthRateLimiter` 拒绝非法参数时返回 422 `auth_invalid_scope` / `auth_invalid_identifier`。账户表与登录流由 `FlyAccountPlugin` 契约（`AccountService` / `AccountAdmin`）与可选脚手架 `SeaOrmAccountService`（强制显式 `AccountTables` 与 `SnowflakeId` 主键）提供，不再内置硬编码 `kxed_users` 表。
- **近期重认证与 TOTP 错误码**：`RecentAuth` 与凭证类型解耦，支持密码及任意自定义因子（如资金密码、OTP、OAuth）；密码确认失败回 422 `invalid_password`，自定义因子重认证证明无效回 422 `invalid_reauth_proof`，非法因子名回 422 `auth_invalid_factor`，无会话且无 `jti` 回 500 `auth_password_confirmation_unsupported`；`TotpSetup` 错误码含 409 `totp_enabled_conflict` / `totp_disabled_conflict`、422 `totp_invalid_setup` / `totp_invalid_code`（登录第二步输错码为 401 `invalid_two_factor`）。
- **OAuth2/OIDC 与独立 OTP 错误码**：`auth-oauth` 错误码含 `auth_invalid_oauth_config`、`auth_invalid_oauth_input`、`auth_oauth_state_mismatch`、`auth_oauth_state_expired`、`auth_oauth_nonce_mismatch`、`auth_invalid_oauth_token`、`auth_oauth_signature_rejected`、`auth_oauth_auth_date_expired`、`auth_oauth_provider_rejected`、`auth_oauth_jwks_rate_limited`、`auth_oauth_conflict`、`auth_oauth_last_factor_forbidden`、`auth_oauth_email_rejected`、`auth_oauth_not_found`、`auth_oauth_storage_unavailable`；独立缓存插件 `otp` 错误码含 `otp_invalid_input`、`otp_invalid_format`、`otp_invalid_code`、`otp_not_found`、`otp_expired`、`otp_rate_limited`、`otp_attempts_exhausted`、`otp_busy`、`otp_store_unavailable`。
- **权限、主体限流与动态配置**：业务内用 `require_role`、`require_permission`、`ctx.grants()` 与 `App::policy::<T>` + `ctx.authorize` 鉴权（缺权限回 403 `forbidden`）；限流用 `RateQuota` 配合 `RateLimiter`（匿名按自报键限流须配路径 IP 分档，防打满主表回 503 `rate_limit_unavailable`，见 [plugin-stack](../examples/plugin-stack/README.md)）；`NotifyPlugin`、`FeaturesPlugin`（404 `feature_denied`）与 `SettingsPlugin`（409 `settings_version_conflict`）均自带运维子命令。
- **维护范围与内建命令总表**：`./app down` 输出作用域 `shared` 或 `local`（多实例配置下若仅有本地文件则以退出码 69 拒绝执行，见 [部署运维命令](../deploy/README.md#执行运维命令)）。框架内建子命令涵盖 `about`、`ai describe`、`ai create`、`routes`、`config check`、`config show`、`credentials show`、`credentials update`、`event list`、`resident list`、`setup`、`service`、`stat`、`task`、`task dead`、`cron`、`down`、`up`、`doctor`，以及按插件动态挂载的 `migrate`、`db seed`、`db rekey`、`search`、`auth`、`session`、`notify`、`feature`、`fly`、`rpc`。

此外，以下事项遵循明确的工程边界：

- **三档发布演进与当前 Alpha 门禁（`0.0.x-alpha`）**：发布体系原生支持 `0.0.x-alpha` -> `0.0.x-beta` -> `0.0.x` 正式版三档模型；当前阶段门禁锁定仅发布 `0.0.x-alpha`（首发 `0.0.19-alpha`，见 [发布流程](RELEASING.md)），跨 Alpha 版本允许调整公开 API 与内部集群协议。
- **持续集成与本地门禁**：GitHub Actions 运行 `CI` 与 `Publish` 工作流，完整多后端与内核级故障注入验收通过本地 `cargo xtask gate` 与 `cargo xtask verify-all` 执行（见 [CONTRIBUTING](../CONTRIBUTING.md)）。
- **多语种文档与云端复测**：官方文档仅维护简体中文版；AWS 多机扩容倍率与 2 小时浸泡测试（S21）保留基线归档（见 [当前性能结果](PERFORMANCE.md#5-未测或已过期的项)），框架安全层相对裸 axum 的固定纳秒级开销不作为缺陷削减（见 [BENCH 第 3.11 节](../benchmark/docs/BENCH.md#311-框架固定开销)）。

---

## 2. 应用依赖和入口

`kxed` 是提供默认组装与统一重导出的门面 crate；应用既可以只依赖 `kxed`，也可以直接依赖 `kxed-core`、`kxed-runtime`、`kxed-livecell` 与 `kxed-plugins` 自由组合：

```toml
[dependencies]
kxed = { path = "../../crates/kxed" }
```

编写第三方插件通常只需依赖契约稳定的 `kxed-core`；业务工程也可混用默认门面与独立插件包，两者导出的是完全相同的底层 Rust 类型，无包装层或双份状态：

```toml
[dependencies]
kxed = { path = "../../crates/kxed" }
kxed-core = { path = "../../crates/core" }
kxed-plugins = { path = "../../crates/plugins", features = ["cache"] }
```

SemVer 兼容性承诺仅覆盖逐名列出的公开 API，以下两类不作兼容承诺：

- **通配符重导出（glob re-export）**：`kxed::plugin`（转出 `kxed_core::plugin::*`、`RouteInfo`、`RouteKind`、`StatSections`、`ManagementRoutes`）、`kxed::testing`（转出 `kxed_core::testing::*`）与 `kxed::tokio`（转出 `::tokio::*`），其变动跟随上游源 crate。
- **`#[doc(hidden)]` 内部桥接项**：如 `kxed::__private`，仅供过程宏生成代码调用，业务代码严禁直接引用。

服务进程的入口统一使用 `#[kxed::main]`：

```rust,no_run
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello\n" }));
        })
        .run()
        .await
}
```

`#[kxed::main]` 自建多线程 Tokio 运行时执行 `async fn main`，并在 `run()` 返回后设置 2 秒阻塞线程池收尾上限，防止卡死的 `spawn_blocking` 拖住进程退出（见[第 13 节](#13-生命周期)）。不启动 `App` 的独立小工具或单测可写 `#[kxed::tokio::main]` 或 `#[kxed::tokio::test]`（自动补齐 `crate = "kxed::tokio"`，免显式依赖 tokio）。`kxed::Result<T>` 专供入口函数使用，不放入 prelude 以免遮蔽标准库 `Result<T, E>`。

### 命令行分发与输出

`#[kxed::main]` 固定要求签名为 `async fn main() -> kxed::Result<()>` 并捕获进程命令行参数，交由 `run()` 或 `supervise()` 分发：

- **服务模式与子命令模式分流**：无参数、仅传全局选项或首参为 `serve` 时启动常驻服务；否则按 clap 命令树（内建命令加本应用可见的 `#[derive(Command)]`）执行单次运维命令后退出（`supervise()` 在命令成功时返回 `None`，失败返回 `kxed::app::Exit`）。
- **未标 `#[kxed::main]` 时的保护**：测试中未标该宏直接调 `run()` 时不走命令分发；若进程参数恰好命中已注册命令名，框架拒绝误起服务，在 stderr 提示补上 `#[kxed::main]` 并以 64 退出。测试代码内调命令请用 `App::call(argv)`。
- **全局选项**：支持 `--json`（结果输出单份 JSON，报错向 stderr 写 `{"error":{"code","message","exit"}}`）、`--color <auto|always|never>`、`--env <name>`、`-v` / `-vv`（提日志级别至 info / debug，对 `serve` 同样生效且优先于 `RUST_LOG`）、`-h` 与 `-V`。将 `--json` 或显式 `--color` 传给 `serve` 会以 64 退出。

命令输出流与终端安全转义规则如下：

- **标准流职责分离**：stdout 仅输出结构化结果，日志与报错一律写 stderr（命令进程默认日志级别为 `warn`）。
- **文本表格与 JSON 映射**：文本表格无边框、列间距两空格；`--json` 下表格输出为对象数组（时间戳列统一命名为 `*_ms`），分页结果固定为 `{items, next}`，单结果命令同样输出键值对象（如 `task cancel` 输出 `{id, cancelled, status}`、`--foreign-format` 输出 `{cancelled}`、`--all` 输出 `{cancelled, more}`；`cron run` 输出 `{schedule, task_id}`；`task dead purge` 输出 `{purged, more}`）。
- **终端转义注入防护**：文本模式下所有控制字符与 Unicode 双向控制符一律替换为 `U+FFFD`（表格单元格与 `Output::Value` 连换行和制表符也一并替换），防止恶意存储内容向运维终端注入 ANSI 序列或伪造表格行。

破坏性命令（`task cancel`、`task dead purge`、`notify dead purge`、`down`、`migrate down`、`migrate reset`、`migrate refresh`、`migrate fresh`、`db seed`、`db rekey`、`feature reset`、`search outbox purge`、`auth session revoke`、`fly user password`、`fly user disable`、`fly user delete`、`fly member remove`、`fly totp import`、`fly totp reset`、`rollups refresh`、`rollups crash reset`）受二次确认保护（括号清单由 `docs-check` 逐项核对，完整用法见 [运维命令教程](guide/04-commands.md#内建命令)）：

- **交互式终端确认**：打印环境名与完整命令（实现 `Command::target` 的命令还会回显解析后的具体实体，如 `(user 2 "alice")`），清空预输入缓冲后不回显等待键入 `y`，答否打印 `Cancelled.` 并以 1 退出。
- **非交互管道与密钥读取**：非终端环境必须显式传 `--force`，否则以 64 退出；改密命令在终端先确认再无回显读新密码（管道下带 `--force` 从 stdin 读首行），`fly totp import` 同样从 stdin 读密钥。

批量分页、中途打断与缺省登记诊断规则如下：

- **统一分页约定（`kxed::command`）**：`--limit` 默认 64、上限 256；`--all` 单轮上限 10000 行；存在下一页时才返回 `next` 供 `--after` 续传；首页为空输出 `No <things>.`，翻页为空输出 `No more <things>.`。
- **死信重放与中途打断 `Output::interrupted`**：`task dead retry` 固定输出 `old_id`、`new_id`、`error` 三列，存在重投失败行时以 1 退出（`Output::failed`）。批量重放或清理做到一半遇存储故障时，先向 stdout 刷出已完成部分，再向 stderr 写错误并按故障类别给退出码（如 503 对应 69）。`Output`、`Cell`、`CommandTier`、`ArgKind`、`RouteKind` 均为 `#[non_exhaustive]`。
- **未注册组件与参数名诊断**：命令依赖的组件未注册时返回 422 并以 1 退出（`migration_not_registered`、`seeder_not_registered`、`seeder_not_found`、`search_sync_not_registered`、`auth_guards_not_registered`、`auth_store_not_registered`、`auth_accounts_not_registered`、`session_store_not_registered`、`fly_accounts_not_registered`、`database_connection_missing`）；`--name` 或 `--guard` 传了不存在的名字时以 64 退出并列出合法候选。
- **跨节点统计 `stat --remote`**：`--json` 输出 `{nodes: [{node, stat, error}], total}`，`total` 汇总各可达节点的在途请求、连接、本地在线数、Resident 实例与邮箱深度、Task 队列深度，并对版本号、集群在线数与存活节点数去重成数组（数组长度大于 1 即代表节点间视图未收敛）；文本模式逐节点一行并附 `TOTAL` 汇总行。

### 命令的两档与退出码

所有子命令按运行开销分为两档：

- **离线档（不连外部服务）**：只读编译期声明表与本地配置文件，不启动 Plugin、不绑端口，涵盖 `about`、`ai describe`、`ai create`、`routes`、`config check`、`config show`、`credentials show`、`credentials update`、`event list`、`resident list`、`help`、`stat --remote` 以及写配置单元的 `setup` / `service`。
- **启动档（复用插件依赖图）**：按[第 2.1 节](#21-命令进程)裁剪掉公开监听与后台 worker 后拉起全部 Plugin，执行命令体后逆序停机。收到 SIGINT/SIGTERM 时回滚或停机并以 130 退出，卡住时第二次信号以 1 强退；命令体成功但停机收尾报错时先输出 stdout 结果再以 1 退出。

命令按所属 Plugin 自动裁剪可见性：标有 `#[command(owners = [P])]` 的命令仅在 `App` 注册或声明了 `P` 时出现在帮助中（手工调用未注册插件的命令会附 `note: "migrate up" belongs to SeaOrmPlugin, which this app does not register`）；命令路径重名冲突时以 70 退出并在 `config check` 报错。

| 退出码 | 触发条件与分类含义 |
|---|---|
| `0` | 执行成功（含 `--help` 与 `--version`） |
| `1` | 常规业务 `AppErr`；`Output::failed` 部分失败；交互确认答否；命令完成但停机收尾失败（stderr 以 `command "<name>" completed` 开头）；停机期间收到第二次中断信号 |
| `64` | 未知子命令（附相近拼写建议）、`usage_error`、参数越界或名称不存在、缺少必填互斥参数、非终端执行破坏性命令漏传 `--force` |
| `69` | 存储或远程节点不可用：503 或 `NotExecuted` 类错误、`stat --remote` 存在失联节点、命令进程缺少共享 Task 存储（code `task_shared_storage_required`） |
| `70` | 命令路径注册冲突，或命令体发生 panic |
| `78` | 配置加载或预检失败：`config check` 为 FAIL、命令体抛出 `ConfigError`，以及启动阶段的插件配置、依赖图、公网暴露或进程内存储分裂拦截 |
| `130` | 启动期或执行期收到 SIGINT / SIGTERM，已回滚或停机（启动期中断不执行命令体） |

`--json` 模式下错误对象的 `code` 优先取 `AppErr` 机器码，框架级错误分别映射为 `usage`、`config`、`command_conflict`、`panic`、`interrupted`、`cancelled`、`unavailable` 或 `error`。

命令钩子与自省命令补充细节：

- **破坏性命令生命周期**：严格按「解析参数 -> 非终端无 `--force` 直接退 64 -> 启动插件 -> `check(&self, ctx)` -> 交互端 `target(&mut self, ctx)` 并提示确认 -> `run`」顺序推进，`target` 将查到的唯一标识写回自身字段防止并发改名误删。
- **`routes` 与 `about` 输出**：`routes --json` 返回 `{items, unlisted_plugins, unexpanded_mounts}`；`about` 的 `task_storage` 显示实际后端协议、`custom` 或 `not opened`，并同步输出 `fabric_topology`、`fabric_discovery_mode` 与 `fabric_membership_backend`。

### 公开名字与 prelude

每个公开名字只有一条规范路径，另外最多出现在 prelude 里。根路径 `kxed::` 只有下面这些名字：

| 类别 | 名字 |
|---|---|
| 类型 | `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure`（trait 与 derive 同名）、`TraceContext` |
| 宏 | `main`、`dispatch`、`task`、`event`、`on`、`resident`、`handles`、`query`、`mutation`、`subscription`、`command_group`、`username_or_id_command` |
| 依赖 crate | `axum`、`bytes`、`garde`、`metrics`、`serde`、`serde_json`、`tower_http`、`tracing` |

其余名字按主题放在模块里：

| 模块 | 内容 |
|---|---|
| `kxed::app` | `Running`、`Supervised`、`PluginSet`、`AddrFile`、`AppCtxAccess`、命令失败的 `Exit` |
| `kxed::command` | `Cell`、`Command`（trait 与 derive）、`CommandArg`、`CommandProcess`、`IntoRow`、`Output`、`Record`、`Table`、`usage_error`、`USAGE_CODE`，分页列表命令的 `PAGE_LIMIT`、`MAX_PAGE_LIMIT`、`MAX_RUN_ROWS`、`assert_page_limits`、`page_of`、`empty_page`，读密码与密钥的 `prompt_password`、`prompt_secret`（终端上不回显，管道下读 stdin 第一行）；登记组说明的宏 `kxed::command_group!` 与声明「用户名或 `--id`」参数组的 `kxed::username_or_id_command!` 在根路径 |
| `kxed::config` | `ConfigLoader`、`ConfigRepository`、`ConfigSection`（trait 与 derive）、`ConfigError`、`ConfigSources`、`EnvironmentOrigin`、`Secret`、`SecretString`、`ExposeSecret`、`config_schema_error`、预检报告 `ConfigReport`、`DeclaredName`、`NameKind` |
| `kxed::http` | `AppCtxSite`、`Router`、`RouteGroup`、`MethodRoute`、`IntoMethodRoute`、资源路由的动作表 `ResourceRoutes` 与 `get`、`post`、`put`、`patch`、`delete`、`head`、`options`、`any`、`on`、`MethodFilter`、`StatusCode`、`RequestContext`、`RequestOrigin`、`HttpDrainSignal`、`AssetManifest`、`EmbeddedAsset`、`EmbeddedAssets`、`TrailingSlashPolicy`、`TrailingSlashLayer`、`TrailingSlashService`，多站点策略（`SitePolicy`、`SiteSessionPolicy`、`SiteSessionCookieOverride`、`SiteSameSite`、`SiteSecurityPolicy`、`SiteCsrfPolicy`、`SiteLocalePolicy`、`SiteTemplatePolicy`），页面元信息（`PageHead`、`HeadAlternate`、`HeadPreload`、`OpenGraph`、`TwitterCard`、`ArticleJsonLd`、`SoftwareJsonLd`、`serialize_json_ld`、`escape_json_ld_raw`），按来源计数的聚合函数 `source_prefix`，浏览器与 Markdown 协商判定 `accepts_html`、`accepts_markdown` 与站内回跳地址校验 `local_return_path`（上限 `MAX_RETURN_PATH_BYTES`），列表响应 `Collection`、`PageMeta`、`PageLinks`、`Cursor`，带弱 ETag 的 JSON 响应 `Etagged`，只出现在类型里的作用域标记 `Grouped` 与 `TopLevel`，子模块 `pwa`（`WebManifest`、`ManifestIcon`、`service_worker_response`）、`seo`（`RobotsTxt`、`AI_TRAINING_BOTS`、`AI_SEARCH_BOTS`、`LlmsTxt`、`LlmsSection`、`LlmsLink`、`strip_html_comments`、`EtaggedMarkdown`、`llms_response`、`XRobotsTag`、`XRobotsTagLayer`、`XRobotsTagService`、`SpaHeadInjector`、`SpaInjection`、`inject_spa_html`、`SPA_HEAD_PLACEHOLDER`、`SPA_STATE_PLACEHOLDER`）、`sitemap`（`SitemapWriter`、`SitemapIndexWriter`、`SitemapUrl`、`SitemapAlternate`、`SitemapImage`、`ChangeFreq`、`SitemapError`、`MAX_SITEMAP_URLS`、`MAX_SITEMAP_BYTES`）、`sse` 与 `extract`（`Json`、`Path`、`Query`、`Form`、`PageQuery`、`CursorQuery`、`ClientIp`、`RequestOrigin`、`RequestScheme`、`PeerAddr`、`RawRequestUri`、`HostCaptures`、`IdempotencyKeyHeader`、`Accepts`，feature 下的 `Multipart`、`MultipartError`、`FileRule`、`FormPart`、`FilePart`、`Valid`、`ValidationRejection`、`FieldViolation`、`validation_error`） |
| `kxed::net` | `Ws`、`WsExt`、`WsFrame`、`WsRoutes`、`ConnectionSink`、`Socket`、`Msg`、`Topic`、`Conn`、`EventCx`、`FromConn`、`Route`、`ChannelParams`、`CloseReason`、`ConnectionId`、`Tcp`、`TcpService`、`Udp`、`UdpService`、`Uid`，子模块 `codec`（tokio-util 的 `Decoder`、`Encoder`、`LengthDelimitedCodec`、`LinesCodec`、`BytesCodec`、`AnyDelimiterCodec`） |
| `kxed::identity` | `Identity`、`IdentitySet`、`Guard`、`GuardName`、`Authenticated`，写进 Task 与 Resident payload 的发起人身份 `TaskIdentity`（`identity.for_task()` 返回），错误 `IdentityError`、`IdentitySetError`、`GuardNameError` |
| `kxed::error` | `FailureClass`、`CallRetry`、`Retried`、`Reject`、`call_failure_error_of`、`AfterSideEffect`、`SideEffectFailure`、`ErrorBody`、`ErrorFormatter`、`ErrorFormatCtx`、`ErrorSurface`、`OperationId`、`SharedErrorFormatter`、`apply_http_error_formatter`、`apply_scoped_http_error_formatter`、`resolve_operation_id` |
| `kxed::dispatch` | `DispatchError` |
| `kxed::fabric` | 可插拔节点发现与成员面扩展点：`PeerDiscovery`、`StaticPeerDiscovery`、`SeedDiscovery`、`MulticastDiscovery`、`StorageDiscovery`、`StorageDiscoveryClient`、`DiscoveryCtx`、`DiscoveryCancel`、`PeerSink`、`FabricDiscoveryMode`、`MembershipBackend`、`MembershipTermination`、`ChitchatMembership`、`StaticMembership`、`StaticPeer`、`FabricMembershipBackend`、`LivePeer`、`LivePeerSnapshot`、`GossipMetricsSnapshot`、`NodeId`、`ProcessCapabilities`、`ProcessRole`、`TaskAdmissionGates` |
| `kxed::presence` | `AppCtxPush`、`AppCtxPresence`、`Broadcast`、`PushError`、`BroadcastError`、`TopicMembers`、`TopicMembersError`，服务端订阅 topic 的 `TopicSubscription`（`ctx.subscribe_topic(..)` 的返回值）、按 Event 名过滤并解码的 `TopicEvents` 与其消息 `TopicMessage`，丢帧时的码 `TOPIC_LAGGED`，成员跟踪的 `TopicPresence`（`ctx.topic_presence(..)` 的返回值）与其成员 `PresenceMember` |
| `kxed::event` | `AppCtxEvent`、`Event`、`Emit`、`EmitError`；capability 层的 `EventService` 不经 facade 导出，自定义 assembly 直接依赖 `kxed-runtime` |
| `kxed::resident` | 声明与上下文（`Resident`、`ResidentCtx`、`Handles`、`DeclaredResident`、`DeactivateReason`、`OwnershipToken`）、调用（`AppCtxResidents`、`ResidentRef`、`ResidentId`、`ResidentCallFuture`、`ResidentNotifyFuture`）、服务与观测（`ResidentService`、`PlacementWatch`、`PlacementMetricsSnapshot`、`ResidentMetricsSnapshot`）、错误（`ResidentCallError`、`ResidentError`、`ResidentIdError`） |
| `kxed::procedure` | 契约与登记（`Procedure`、`ProcedureDescriptor`、`ProcedureKind`、`ProcedureRegistration`、`ProcedureReturn`、`OutputShape`、`Access`、`Position`、`Delivery`、`HttpMethod`、`HttpRoute`、`LayerUse`、`LayerKey`、`ProcedureLayer`、`ProcedureLayers`、`ProcedureBind`、`ErrorCode`、`error_code`、`error_codes`、`procedures`、`public_list`、`public_rpc_paths`、`matches_public_http`、`matches_public_rpc_or_asset`、`find`、`describe_metrics`）、调用与会话（`AppCtxProcedures`、`SystemCall`、`Session`、`CallRequest`、`CallMeta`、`Caller`、`Credential`、`Origin`、`Capabilities`、`Connection`、`IdentityResolution`、`BearerResolution`、`RecentAuthVerifier`、`CONFIRMATION_HEADER`）、输入输出、错误码与上限（`Id`、`WithId`、`ListInput`、`OptionsInput`、`FilterValue`、`SortDirection`、`SortKey`、`Streamed`、`StreamElement`、`WireOutput`、`WireItem`、`Frame`、`TaskRef`、`UploadRef`、`UploadService`、`UploadTicket`、`STREAM_BUFFER`、`MAX_PER_PAGE`、`MAX_SEARCH_CHARS`、`APP_ERROR`、`AUTHENTICATION_EXPIRED`、`AUTHENTICATION_UNAVAILABLE`、`AUTHZ_RECHECK_EVERY`、`AUTH_PASSWORD_CONFIRMATION_REQUIRED`、`FORBIDDEN`、`INVALID_JSON`、`NOT_FOUND`、`RATE_LIMITED`、`TRANSPORT_UNSUPPORTED`、`UNAUTHORIZED`、`UPLOAD_INVALID`、`UPLOAD_VERIFIER_NOT_REGISTERED`、`VALIDATION_FAILED`）、订阅与可靠推送（`AppCtxPublish`、`EventName`、`EventRegistration`、`EventStream`、`SnapshotRead`、`TopicBus`、`SharedTopicBus`、`TopicEvent`、`ReliablePush`、`SharedReliablePush`、`Replay`、`REPLAY_LIMIT`、`TOPIC_LAGGED`）、内置传输与放置（`ProcedurePlugin`、`ProcedureTransportEndpoint`、`RpcConfig`、`RpcEndpoint`、`RpcState`、`ProcedurePlacement`、`RemoteProcedures`、`document`、`placement_conflict`、`CLIENT_SCRIPT`、`RPC_CLIENT_PATH`、`RPC_PREFIX`、`RPC_WS_PATH`，以及 `procedure-client` feature 下的 `Placement`、`RpcRouter`） |
| `kxed::task` | task 位置的 procedure 的内置查询与取消（`task_status`、`task_cancel`、`TaskRefInput`、`TaskView`、`TaskViewFailure`）、上下文与声明（`TaskCtx`、`MapCtx`、`ReduceCtx`、`NormalTask`、`MapTask`、`MapReduceTask`、`TaskSpec`、`TaskMode`、`TaskOrigin`、`ChildKey`、`ChildOutcomeOf`、`MapChildOutcome`、`MapReport`）、中间件（`TaskMiddleware`、`TaskNext`、`TaskFuture`）、提交（`AppCtxTasks`、`Submit`、`RetryPolicy`、`IdempotencyKey`、`TaskPriority`、`TaskAffinity`、`CancellationToken`、`AtTrigger`、`AfterTrigger`、`InstanceTrigger`）、句柄与服务（`TaskHandle`、`TaskId`、`IntoTaskId`、`TaskStatus`、`TaskOutcome`、`TaskResult`、`TaskFailure`、`TaskInfo`、`TaskBacklog`、`TaskService`、`CancelOutcome`、`PendingCancelReport`、`RetentionWarnings`）、死信（`DeadLetter`、`DeadLetterFailure`、`DeadLetterPage`、`DeadLetterQuery`、`DeadLetterCursor`、`DeadLetterReplay`、`DeadCensus`）、队列控制、互斥、唯一键与限额（`QueueState`、`Exclusive`、`ExclusivePolicy`、`Unique`、`UniquePolicy`、`UniqueConflict`、`TaskRate`）、批次进度（`BatchProgress`）、Cron（`CronSchedule`、`IntoCronSchedule`、`CronHandle`、`CronScheduleId`、`IntoCronScheduleId`、`CronScheduleInfo`、`CronSchedulePage`、`CronScheduleRow`、`CronMisfire`、`CronOverlap`、`CronOccurrence`、`CronOccurrenceId`、`CronOccurrenceCursor`、`CronCancelOutcome`）、错误（`TaskSubmitError`、`TaskOutputError`、`TaskLookupError`、`TaskControlError`、`TaskStatusError`、`TaskKeyError`、`TaskOptionsError`、`ResultReadError`、`MapEmitError`、`QueueControlError`、`TriggerError`、`ParseTaskIdError`、`ParseDeadLetterCursorError`、`CronScheduleError`、`CronControlError`、`CronLookupError`、`CronReadError`、`CronReconcileError`、`CronTriggerError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError`），动态表名 `TaskTables`，子模块 `storage` |
| `kxed::maintenance` | 维护模式：`Maintenance`、`MaintenanceError`、`MaintenanceSnapshot`，读写经 `ctx.tasks()?` 的 `maintenance()` 与 `set_maintenance(..)`，见 [TASK 第 8 节](../crates/runtime/docs/TASK.md#8-死信优先级与队列分组) |
| `kxed::limits` | 框架的上限、下限与缺省常量 |
| `kxed::grpc`（feature） | `GrpcRoutes`、`ctx`、`status`、`grpc_code_of` |
| `kxed::crypto` | `Crypto`、`CryptoError`、`Signer`、`SignatureError`、`AppKey`、`AppKeyRing`、`AppConfig`、`AppCtxCrypto`、`Cookies`、`ScopedCookies`、`Cookie`、`SameSite`、`CookieLayer`、`slugify_app_name`、`is_valid_app_slug`、`format_cookie_name`、`format_prefixed_name`、`MAX_APP_NAME_BYTES`、`MAX_APP_SLUG_BYTES`、`require_signature`、`VerifiedWebhook`、`Webhook`、`WebhookScheme`、`WebhookSecretError`、`WebhookConfigError`、`WebhookSource`、`WebhooksConfig`、`WEBHOOK_TOLERANCE` 等，见[加密与签名](#加密与签名) |
| `kxed::tenant` | `CurrentTenant`、`tenant_route`、`TenantId`、`TenantSource`、`TenantRoute`、`TenantRouteService` 与错误码常量 `TENANT_MISMATCH`、`TENANT_REQUIRED`；开任一 `seaorm-*` feature 时是 SeaORM plugin 的 `tenant` 模块，另有 `TenantScoped`、`insert_in`、`update_in`、`update_many_in`、`delete_in` 与写入 builder 的返回类型 `TenantInsert`、`TenantInsertMany`、`TenantUpdateMany`，同名属性宏 `#[kxed::tenant]` 声明租户列 |
| `kxed::lock_version`（任一 `seaorm-*` feature） | SeaORM plugin 的 `lock_version` 模块：`LockVersion`、`update_checked`、`VERSION_CONFLICT`，同名属性宏 `#[kxed::lock_version]` 声明版本列；乐观锁一律写这条根路径，`kxed::plugins::seaorm::lock_version` 是同一个模块 |
| `kxed::report` | `ErrorReporter`、`ErrorEvent`、`ErrorOrigin` 与上报设置不合法时的 `ReportingError`；reporter 只经 `App::report_errors` 注册，见 [错误上报合同](../crates/core/src/report/README.md) |
| `kxed::utils` | 零运行时依赖通用工具集（`kxed-utils`）：含 `id`（统一 64 位时间有序数字 ID `SnowflakeId` / `SnowflakeGenerator` / `serde_string`，另在 `kxed::id` 顶层导出，作为 kxed 统一推荐主键与业务 ID 方案，不推荐新建业务使用 UUID）、`money`（零 `f64` 多币种整数金额体系 `Money` / `Currency` / `MoneyError`，另在 `kxed::money` 顶层导出，完整内置活跃 ISO 4217 0/2/3 位小数币种、稳定币与 `Currency::custom` 合法自定义代码）、`url`（全协议 RFC 3986 链式 URL 解析与构建工具 `UrlBuilder` / `UrlError` / `default_port_for_scheme`，另在 `kxed::url` 顶层导出，支持 `http`/`https`/`ws`/`wss`/`ftp`/`ftps`/`sftp`/`ssh`/`redis`/`rediss`/`postgres`/`mysql`/`file`、相对路径、IPv6、模板占位符展开、密码脱敏与 CRLF 控制字符拦截）、`codec`（Base64/Hex、常量时间比对 `is_constant_time_eq`、严格百分号解码与 `form-urlencoded` 解析）、`col`（零开销切片/集合变换与 JSON 路径/深度合并原语）、`fs`（原子落盘 `atomic_write`：同目录唯一临时文件 + `sync_all` + 原子 `rename` + Unix 可选权限）、`time`、`text`（零分配 HTML/XML 转义、文件名清洗与脱敏）、`algo`、`retry`、`net`（统一 CIDR/私网/回环/SSRF 公网判定，覆盖 IPv4-mapped/NAT64/SIIT/6to4/Teredo/ISATAP）、`redact` |
| `kxed::trace` | 跨进程分布式链路追踪上下文：`TraceContext`、`TRACE_CONTEXT_LEN`、`current`、`instrument`、`CurrentHook`、`InstrumentHook` |
| `kxed::view` | 前端视图与细粒度响应式运行时（整包重导出 `kxed-view`，整合 `kxed-view-core` 与 `kxed-view-macros` 的 `view!` 宏；Livecell 页面亦经 `kxed::plugins::livecell` 按需重导出） |
| 其他 | `logging`、`plugin`、`plugins`、`auth`、`audit`、`tokio`，`testing`（feature） |
| `kxed::plugins::analytics`（feature） | 聚合与原生 SQL（`AnalyticsEngine`、`AnalyticsQuery`、`AnalyticsOrder`、`AnalyticsRows`、`ColumnMeta`、`ColumnRole`、`Comparison`、`Dimension`、`Having`、`Interval`、`Metric`、`RawQuery`、`DEFAULT_ANALYTICS_ROWS`、`MAX_ANALYTICS_ROWS`）、列式与数据湖引擎（`analytics-clickhouse` 下的 `ClickHouseConfig`、`ClickHouseEngine`、`ClickHouseOptions`；`analytics-lake` 下的 `LakeConfig`、`LakeEngine`、`LakeTable`、`TextMatch`、`TextMatchSetting`、`DEFAULT_LAKE_QUERY_TIMEOUT`、`MAX_LAKE_QUERY_TIMEOUT`） |
| `kxed::plugins::auth`（feature） | Plugin 与配置（`AuthPlugin`、`AuthConfig`、`AuthBackendKind`、`AuthGuard`、`AuthGuardConfig`、`AuthGuards`、`GuardPathConfig`、`StatefulAuthConfig`、`PasswordConfig`、`JwtConfig`、`JwtKeyConfig`、`JwtKeyMaterial`、`JwtAlgorithm`、`IdentityClaimConfig`、`AnonymousPaths`、`AnonymousRule`、`AuthPolicy`、`LoginPolicy`、`AuthCapability`、`LoginPageRegistration`、`AuthMetrics`、`AuthAudit`、`AuthKind`、`AuthOutcome`、`AuthStoreOrigin`、`UnavailableCause`）、Cedar 授权引擎与同步（`authn`、`engine`、`otp`、`sync`、`AppAuthzManifest`、`AuthSyncConfig`、`AuthSyncHub`、`AuthSyncMode`、`AuthSyncSpoke`、`AuthzAuditRow`、`AuthzAuditSink`、`AuthzDeltaSnapshot`、`AuthzInvalidationEvent`、`CedarAuthorizer`、`DeactivatePrincipalReport`、`EntityStatus`、`EntityStore`、`MemoryAuthzAuditSink`、`MemoryEntityStore`、`PullDeltaRequest`、`RegisterManifestAck`、`RoleTemplateManifest`、`SqlAuthzAuditSink`、`SqlEntityStore`、`StoreDelta`、`StoredEdge`、`StoredEntity`、`StoredPolicy`、`TracingAuthzAuditSink`、`authz_audit_migrations`、`AUTHZ_AUDIT_LOG_TABLE`、`AUTH_EDGES_TABLE`、`AUTH_ENTITIES_TABLE`、`AUTH_POLICIES_TABLE`、`AuthzTables`、`MANIFEST_ENTITY_TYPE`）、签发与会话（`AppCtxAuth`、`AuthSessions`、`AuthPrincipal`、`AuthSessionInfo`、`AuthSessionValidator`、`AlwaysValidSession`、`PersonalAccessTokens`、`IssuedToken`、`LoginOptions`、`RevokeScope`、`TokenScope`、`StoredAuthSession`）、登录页（`login_url`、回跳地址校验 `return_path`；`auth-session` feature 下 `AuthSessions` 另有 `take_intended`）、通用三维防撞库限流（`AuthRateLimiter`、`AuthRateQuotas`、`AUTH_SOURCE_QUOTA`、`AUTH_IDENTIFIER_SOURCE_QUOTA`、`AUTH_IDENTIFIER_QUOTA`）、存储（`AuthStore`、`SharedAuthStore`、`MemoryAuthStore`；`auth-redis` 下的 `RedisAuthStore`；SQL 特性下的 `SqlAuthStore`、`AuthTables` 与 `sea_orm`）、密码（`PasswordVerifier`、`PasswordCheck`、`PasswordVerifyError`、`argon2`）、近期重认证（`RecentAuth`、`require_recent_auth`、`RequireRecentAuth`、`RequireRecentAuthService`、`RECENT_AUTH_HEADER`、`RECENT_AUTH_SESSION_KEY`、`RECENT_AUTH_LIFETIME`、`RECENT_AUTH_QUOTA`、`PASSWORD_CONFIRMATION_QUOTA`）、TOTP 管理（`TotpSetup`、`TotpAccounts`、`TotpEnrollment`、`TOTP_SETUP_LIFETIME`、`RECOVERY_CODE_COUNT`）、两步登录（`LoginStep`、`TwoFactorLogin`、`PendingLogin`、`TwoFactorAccounts`、`StoredTotp`、`TotpSecret`、`TotpError`、`LOGIN_CHALLENGE_LIFETIME`、`TWO_FACTOR_QUOTA`、`TOTP_STEP_SECONDS`、`recovery_codes`、`hash_recovery_code`、`matches_recovery_code`）、OAuth2/OIDC 与第三方绑定（`auth-oauth` feature 下的 `OAuthClient`、`OAuthClientConfig`、`OAuthProviderConfig`、`JwksCache`、`OAuthAuthorizationOptions`、`OAuthAuthorizationStart`、`OAuthPendingState`、`OAuthTokenResponse`、`OAuthUserInfo`、`OAuthIdentityProfile`、`OidcClaims`、`OidcDiscoveryDocument`、`OAuthIdentityLink`、`OAuthIdentityStore`、`MemoryOAuthIdentityStore`、`SqlOAuthIdentityStore`、`OAuthEmailMatch`、`OAuthError`、`TelegramLoginPayload`、`pkce_s256_challenge`、`verify_telegram_login`、`can_auto_link_by_email`、`resolve_email_match`、`oauth_migrations`、`oauth_migrations_with_tables`、`OAuthTables`、`OAUTH_IDENTITIES_TABLE`、`DEFAULT_STATE_LIFETIME`、`DEFAULT_JWKS_TTL`、`DEFAULT_JWKS_MIN_REFRESH_INTERVAL`、`DEFAULT_DISCOVERY_TTL`、`DEFAULT_CLOCK_SKEW`、`TELEGRAM_MAX_FUTURE_SKEW`）、Passkey / WebAuthn（`auth-passkey` feature 下的 `PasskeyConfig`、`PasskeyConfigError`、`PasskeyCredential`、`PasskeyStore`、`PasskeyStoreError`、`PasskeyTables`、`SharedPasskeyStore`、`MemoryPasskeyStore`、`is_valid_passkey_name`、`user_uuid_for_subject`、`DEFAULT_PASSKEYS_TABLE`、`MAX_PASSKEYS_PER_SUBJECT`、`MAX_PASSKEY_NAME_CHARS`，SQL 特性下另有 `SqlPasskeyStore`）、认证事件（`AuthObserver`、`AuthEvent`）、`AuthError`、`jsonwebtoken`、`install_crypto_provider`、`RING_PROVIDER` |
| `kxed::plugins::batch_ingest`（feature `batch-ingest`） | 插件与服务（`BatchIngestPlugin`、`BatchIngestConfig`、`BatchIngestBackendKind`、`BatchIngestCapability`、`AppCtxBatchIngest`、`BatchIngestService`、`BatchIngester`、`BatchIngestMetricsSnapshot`、`BatchIngestError`、`batch_ingest_error_of`、`validate_pipeline_name`）、管道与死信（`BatchPipelineSpec`、`BatchPipelineOptions`、`BackpressurePolicy`、`BatchSink`、`BatchFlushError`、`BatchRecordCodec`、`JsonRecordCodec`、`BatchDeadLetterSink`、`DeadLetterKind`、`DeadLetterPolicy`、`DeadLetterReason`）、默认值与指标常量（`DEFAULT_DRAIN_TIMEOUT`、`DEFAULT_FLUSH_INTERVAL`、`DEFAULT_INITIAL_BACKOFF`、`DEFAULT_MAX_BACKOFF`、`DEFAULT_MAX_BATCH_BYTES`、`DEFAULT_MAX_BATCH_ITEMS`、`DEFAULT_MAX_BUFFERED_BYTES`、`DEFAULT_MAX_BUFFERED_ITEMS`、`DEFAULT_MAX_RETRIES`、`DEFAULT_REDIS_CLAIM_IDLE_TIMEOUT`、`DEFAULT_REDIS_CONSUMER_GROUP`、`DEFAULT_REDIS_KEY_PREFIX`、`DEFAULT_REDIS_POLL_INTERVAL`、`DEFAULT_REDIS_STREAM_MAX_LEN`、`DEFAULT_WAIT_TIMEOUT`、`METRIC_BUFFERED_BYTES`、`METRIC_BUFFERED_ITEMS`、`METRIC_DEAD_LETTER_TOTAL`、`METRIC_ENQUEUE_TOTAL`、`METRIC_FLUSH_DURATION_SECONDS`、`METRIC_FLUSH_TOTAL`），`batch-ingest-redis` feature 下另有 `FredStreamTransport`、`RedisAutoClaimReply`、`RedisBatchAddOutcome`、`RedisStreamEntry`、`RedisStreamEnvelope`、`RedisStreamPipeline`、`RedisStreamTransport`、`is_busygroup_error`、`parse_xautoclaim_value`、`parse_xreadgroup_value`、`stream_key_for_pipeline` |
| `kxed::plugins::cache`（feature） | `CachePlugin`、`CacheConfig`、`CacheRedisConfig`、`CacheBackend`、`CacheBackendKind`、`CacheFuture`、`CacheTables`、`CacheCapability`、`AppCtxCache`、`Cache`、`CacheKey`、`CacheValue`、`CacheScope`、`CacheLocality`、`CacheLock`、`CacheLockRenewal`、`CacheUsage`、`CacheError`、`CooldownDeduper`、`SortedSet`、`TaggedCache`、`DEFAULT_ENTRIES_TABLE`、`DEFAULT_LOCKS_TABLE`、`DEFAULT_META_TABLE`、`DEFAULT_SORTED_SETS_TABLE`、`MAX_KEY_BYTES`、`MAX_TTL`、`TAG_GENERATION_TTL`、`WEBHOOK_PROCESSING_TTL`，另有 `cache-sql` feature 下的 `SqlCacheStore`、`SqlCacheBackend`、`cache_migrations`、`cache_migrations_for` 以及 `cache-http` feature 下的 `ResponseCache`、`ResponseCacheConfig`、`ResponseCacheLayer`、`ResponseCacheQueryMode`、`ResponseCacheService`、`response_cache`、`DEFAULT_RESPONSE_CACHE_TTL`、`DEFAULT_MAX_BODY_BYTES` 与路由幂等层（`idempotency`、`IdempotencyConfig`、`IdempotencyFingerprinter`、`IdempotencyKey`、`IdempotencyLayer`、`IdempotencyService`、`IDEMPOTENCY_OPERATION_ID_HEADER`、`DEFAULT_IDEMPOTENCY_TTL`、`DEFAULT_IN_FLIGHT_TTL`、`DEFAULT_MAX_IDEMPOTENCY_REQUEST_BYTES`、`DEFAULT_MAX_IDEMPOTENCY_RESPONSE_BYTES`，通过 `Extension<IdempotencyKey>` 向下游透传键与 64 位时间有序 `operation_id`，支持自定义业务指纹冲突钩子与在途并发响应携带 `operation_id`，错误码 `cache_idempotency_key_required`、`cache_idempotency_body_too_large`、`cache_idempotency_in_flight_conflict`、`idempotency_conflict`、`cache_idempotency_response_too_large`、`cache_idempotency_store_unavailable`） |
| `kxed::plugins::consensus`（feature） | 插件与配置（`ConsensusPlugin`、`ConsensusConfig`、`ConsensusMode`、`PeerConfig`、`ConsensusCapability`、`ConsensusHandle`、`ClusterStatus`、`NodeId`、`NodeRole`、`ConsensusError`）、引擎与状态机（`ConsensusEngine`、`RaftEngine`、`StandaloneEngine`、`StateMachine`、`KvStateMachine`、`KvCommand`、`KvQuery`、`KvQueryResponse`、`KvResponse`、`ClientRequestId`）、日志与快照（`LogStore`、`FileWalLogStore`、`LogEntry`、`EntryPayload`、`CommittedEntry`、`LogId`、`LogIndex`、`Term`、`VoteState`、`Snapshot`、`SnapshotMeta`）、传输（`ConsensusTransport`、`TcpConsensusTransport`、`ConsensusRpc`、`ConsensusRpcResponse`、`RpcHandler`）与子模块 `testing`（含 `FaultNetwork`、`InMemoryTransport`、`MemoryLogStore`） |
| `kxed::plugins::client_meta`（feature） | 统一请求画像插件（`ClientMetaPlugin`、`ClientMetaConfig`、`ClientMetaCapability`）：`client-meta-ip` 子特性提供 `IpConfig`、`IpUpdateConfig`、`AppCtxIp`、`IpDatabase`、`IpInfo`（提取器）、`IpError`、`require_country` / `RequireCountry` / `RequireCountryService`；`client-meta-device` 子特性提供 `DeviceConfig`、`DeviceUpdateConfig`、`AppCtxDevice`、`DeviceDetector`、`ClientHints`、`DeviceInfo`、`DeviceKind`、`BrandVersion`、`DeviceError`、规则与快照（`AppRuleSpec`、`BotRuleSpec`、`BrandGroupSpec`、`BrandModelSpec`、`BrowserRuleSpec`、`DeviceRuleSpec`、`OsRuleSpec`、`RuleReloadSummary`、`RuleSnapshot`）及上限常量（`DEFAULT_CACHE_CAPACITY`、`DEFAULT_MAX_RULES_BYTES`、`DEFAULT_MAX_UA_BYTES`、`DEFAULT_UPDATE_INTERVAL`、`DEFAULT_UPDATE_TIMEOUT`、`MAX_CACHE_CAPACITY`、`MAX_MAX_UA_BYTES`、`MAX_REGEX_PATTERN_BYTES`、`MAX_TOTAL_RULES`、`MIN_MAX_RULES_BYTES`、`MIN_MAX_UA_BYTES`）；`client-meta-update` 启用共享远程热更新引擎 |
| `kxed::plugins::domain_events`（feature `domain-events`） | 插件与服务（`DomainEventsPlugin`、`DomainEventsConfig`、`DomainEventsCapability`、`AppCtxDomainEvents`、`DomainEvents`、`DomainEventError`、`OutboxRelay`、`DomainEventDispatcher`、`SubscriptionRegistry`）、存储与类型（`store`、`DomainEventStore`、`MemoryDomainEventStore`、`InboxCommit`、`InboxOutcome`、`DomainEventEnvelope`、`DomainEventRoute`、`NewOutboxRecord`、`OutboxMeta`、`OutboxRecord`、`OutboxStatus`、`RelayTickReport`、`ReplayReport`、`ReplayRequest`、`VersionedKey`、`WatermarkRecord`）、传输与常量（`DomainEventTransport`、`BridgedTransport`、`NoopTransport`、`WebhookBridge`、`MESH_TOPIC_EVENT`、`MESH_RPC_REPLAY`），另有 `domain-events-sql` feature 下的 `SqlDomainEventStore`、`DomainEventTables`、`domain_events_migrations`、`domain_events_migrations_with_tables`、`insert_outbox_in_tx`、`insert_outbox_in_tx_with_table`、`DOMAIN_OUTBOX_TABLE`、`DOMAIN_INBOX_TABLE`、`DOMAIN_WATERMARK_TABLE`，以及 `domain-events-mesh` feature 下的 `MeshDomainEventTransport` |
| `kxed::plugins::http_client`（feature） | `HttpClientPlugin`、`HttpClientConfig`、`HttpClientCapability`、`AppCtxHttp`、`HttpClient`、`HttpRequest`、`HttpResponse`、`Method`、`HttpClientError`、`MAX_RESPONSE_BYTES`，另有 `testing` feature 下的 `HttpFake`、`FakeResponse`、`RecordedRequest` |
| `kxed::plugins::i18n`（feature） | `I18nPlugin`、`I18nConfig`、`SiteI18nConfig`、`I18nCapability`、`AppCtxI18n`、`I18n`、`SiteI18n`、`DateLength`、`TextDirection`、`Catalog`、`CatalogBuilder`、`CatalogLookup`、`OverlayCatalog`、`Locale`、`LocaleInputs`、`LocaleCookie`、`LocaleNegotiation`、`RequestLanguage`、`LanguageSetup`、`Language`、`PageLanguage`、`MessageArg`、`I18nError`、`I18nIntegrityReport`、`SyntaxIssue`、`LocaleKeyIssue`、`PlaceholderMismatch`、`check_setup`、`check_catalog_integrity`、`load_dir`、`negotiate`、`cookie_locale`、`cookie_locale_named`、`locale_set_cookie`、`locale_set_cookie_named`、`validate_message_ftl`、`render_metrics`、`LOCALE_COOKIE`、`LOCALE_COOKIE_MAX_AGE`、`MAX_ACCEPT_LANGUAGE_BYTES`、`MAX_LOCALE_BYTES`，另有 `i18n-db` feature 下的 `DynamicTranslations`、`I18nDbConfig`、`I18nTables`、`TranslationStore`、`TranslationStoreFuture`、`SqlTranslationStore`、`TranslationEntry`、`TranslationUpdated`、`translations_migrations`、`translations_migrations_for`、`TRANSLATIONS_TABLE`、`TRANSLATIONS_TABLE_SUFFIX` |
| `kxed::plugins::ledger`（feature） | 插件与服务（`LedgerPlugin`、`LedgerConfig`、`LedgerBackendKind`、`LedgerCapability`、`AppCtxLedger`、`LedgerService`、`LedgerRuntimeConfig`、`LedgerError`、`GroupCommitter`、`LedgerPlacement`、`LedgerOwnership`、`LocalLedgerPlacement`、`InstalledLedgerPlacement`）、内核与局内账本（`LedgerEngine`、`LedgerEngineConfig`、`LedgerPolicy`、`AllowAllPolicy`、`Account`、`AccountFlags`、`Transfer`、`TransferFlags`、`TransferStatus`、`CreateAccountResult`、`CreateTransferResult`、`TrialBalance`、`CommittedBatch`、`CommittedTransfer`、`PendingState`、`StoredTransfer`、`TombstoneRecord`、`RefundDelta`、`ResolvedPending`、`SessionLedger`、`SeatBalance`、`SessionCheckpoint`、`SettlementEntry`、`SessionError`）、存储契约（`LedgerStore`、`StoreFuture`、`StoreError`、`MemoryLedgerStore`、`LocalWalStore`、`GroupState`、`GroupSnapshot`、`CommitReceipt`、`ColdTransferLookup`、`LedgerCommitEvent`），另有 `ledger-sql` feature 下的 `SqlLedgerStore`、`LedgerTables`、`LedgerTablesError` |
| `kxed::plugins::livecell`（feature） | 运行时与 Plugin（`LivecellPlugin`、`LivecellConfig`、`LivecellRuntime`、`LivecellLimits`、`LivecellMetricsSnapshot`、`LivecellAppCtx`、`AppCtxLivecell`、`Livecell`、`RecoveryConfig`、`ForwardConfig`、`LivecellSwitchMode`、`LivecellCookieConfig`、`CommandTransport`、`PushTransport`、`PushReplay`、`SseWriter`、`SseWriteError`、`sse_response`、`sse_response_with_heartbeat`、`hooks`、`runtime_metrics`、`idle_metrics`、`PROTOCOL_VERSION`、`not_found_page`）、组件（`LiveComponent`、`ComponentBox`、`ComponentCall`、`ComponentEvent`、`ComponentFuture`、`ComponentOperation`、`ComponentUpdate`、`MountCtx`、`MountReason`、`MountError`、`MountedPage`、`EventCtx`、`EventAction`、`QueryCtx`、`RenderCtx`、`RenderOperation`、`Effect`、`EffectDelivery`、`DomEvent`、`FieldErrors`、`StreamAt`、`StreamItem`、`StreamSpec`、`LiveStream`、`Dispatch`、`RemountReason`、`Remounted`、`LiveTest`、`ProcedureUsage`、`LiveProcedures`、`Procedures`、`OwnedProcedures`、`ProcedureInfo`、`ProcedureKind`、`ProcedureRunner`、`current_procedures`，另有 `testing` feature 下的 `LiveBrowser`）、页面与 HTML（`Document`、`DocumentError`、`Layout`、`StaticDocumentOptions`、`PageChrome`、`HeadTag`、`page_head_tags`、`Html`、`Text`、`Slot`、`elements`、`html`、`escape_attribute`、`escape_text`、`url`、`lint`、`ConnectedPage`、`ConnectOutcome`、`PageAddressing`、`LocalAddressing`、`AddressError`、`PageCallError`、`ClientKind`、`ClientMessage`、`DecodedMessage`、`ServerMessage`、`NoticeCopy`）、资产（`Assets`、`AssetConfig`、`AssetSource`、`AssetDescriptor`、`AssetDescriptorSource`、`AssetDirError`、`AssetOverrideReport`、`AssetPublishReport`、`check_asset_directory`、`content_hash`、`Script`、`ScriptOrder`、`Style`、`script`、`style`、`ALPINE_VERSION`、`ASSET_VERSION`、`REQUIRED_CSP`、`RUNTIME_JS`、`STYLE_CSS`、`THEME_ATTRIBUTE`、`THEME_STORAGE_KEY`）、访问者与多语言（`Viewer`、`ViewerGrants`、`ViewerProfile`、`ViewerTenant`、`AuthorizeReason`、`NavigationAuthorizeRequest`、`NavigationAuthorizer`、`NavigationDecision`、`Catalog`、`CatalogBuilder`、`Locale`、`LocaleInputs`、`MessageArg`、`PageLanguage`、`Language`、`RequestLanguage`、`RequestViewer`、`I18nError`、`negotiate`、`LOCALE_COOKIE`）、topic 与多实例（`TopicMessage`、`LivecellForward`、`LivecellInbound`、`InboxFuture`、`mesh`、`store`、`MAX_TOPIC_MESSAGE_BYTES`）、上传（`UploadHandler`、`UploadRequest`、`UploadReservation`、`UploadCredentials`、`UploadLocality`、`UploadTokenKey`、`UploadedFile`，另有 `livecell-object-store` feature 下的 `ObjectStoreUploads`、`ObjectStoreUploadConfig`）、通知（`NotificationRecord`、`NotificationRenderer`、`LiveNotice`）、错误（`LiveError`、`LiveErrorKind`、`LiveResult`、`LiveResultExt`、`RuntimeError`、`ProtocolError`、`CommandError`、`into_live_error`、`runtime_error_of`）、字段动作常量（`FIELD_ADD`、`FIELD_APPEND`、`FIELD_DATE`、`FIELD_DUPLICATE`、`FIELD_LOAD_MORE`、`FIELD_NEXT`、`FIELD_PREV`、`FIELD_REMOVE`、`FIELD_REORDER`、`FIELD_SELECT`、`FIELD_TOGGLE`）；子模块 `sdui`（`livecell-sdui` feature）与 `fly`（`livecell-fly` feature，整体再导出 `kxed-livecell`，另有 `FlyForm`、`FlyRecord`、`FlyResource` 派生宏与 `into_resource_error`），`livecell-fly` 下另有 `AccountHook`、`AccountIdentifier`、`AccountPageCtx`、`AccountPageKind`、`AccountPageOutcome`、`AsyncAccountHookRegistry`、`OverrideHookMode`、`LoginFieldConfig`、`PasswordHasher`、`PasswordParams`、`RecoveryCodeEntry`、`SecurityStamp`、`TotpEngine`、`TotpSealer`、`AuditLogPresenter`、`register_audit_log_presenter`、`FlyAccountPlugin`、`FlyStatelessSpokePlugin`、`FlyConfig`、`FlyAccountConfig`、`FlyDevLoginConfig`、`RequireTotpPolicy`、`Tenancy`、`FlySsoConfig`、`FlySsoRevocationConfig`、`SsoRevocationMode`、`SsoUnavailablePolicy`、`StatelessSsoClaims`、`SsoRevocationCheck`、`SsoStrictOriginCheck`、`FlyAccounts`、`FlyActor`、`FlyAdmin`、`FlyRecordAudit`、`FlyTwoFactor`、`FlyAccountResourceError`、`USERNAME_TAKEN_CODE`（受保护账号拦截返回 `fly_account_protected_conflict`）、`CronAdmin`、`CronSchedulePageView`、`CronScheduleView`、`CronSchedulesResource`，`livecell-fly-seaorm` 下另有 `AccountTables`、`AccountTablesError`、`FlyDatabaseAccountPlugin`、`FlyPanels`、`SeaOrmAuditLog`、`TotpVault`、`FLY_APP_ACCESS_ACTION`、`FLY_PANEL_ACCESS_ACTION`、`fly_access_schema_fragment`；视图与响应式（`kxed_view` 重导出：`view`、`View`、`ViewAsset`、`AssetCollector`、`AttrBag`、`BinaryPatchFrame`、`BlockArena`、`BlockSnapshot`、`BoxView`、`CompiledView`、`ComponentCache`、`DepEpoch`、`DepStore`、`DepTracker`、`DynView`、`DynamicSlot`、`EvalMode`、`GlobalAttributes`、`HtmlBuffer`、`HtmlElement`、`HydrateManifest`、`JsonPatchFrame`、`KeyedItemSnapshot`、`KeyedPatchOp`、`Lazy`、`ListKey`、`Memo`、`PatchFlags`、`PatchOp`、`PreEscaped`、`ReactiveLimits`、`RenderSink`、`RenderSsr`、`RenderSsrExt`、`ScopedRuntime`、`Signal`、`SlotId`、`WireTemplateDef`、`WireTemplateId`、`batch`、`diff_blocks`、`diff_keyed_list`、`effect`、`escape_attr_into`、`escape_text_into`、`is_safe_attr_name`、`is_safe_url`、`memo`、`on_cleanup`、`signal`、`with_runtime`） |
| `kxed::plugins::mail`（feature） | `MailPlugin`、`MailConfig`、`MailAccountConfig`、`MailAuth`、`MailAuthMechanism`、`MailTlsMode`、`MailCapability`、`AppCtxMail`、`Mailer`、`MailAddress`、`MailMessage`、`MailAttachment`、`MailAttachmentData`、`MailReceipt`、`MailError`、`MailFake`、`RecordedMail`、`RecordedAttachment`、`DEFAULT_MAX_ATTACHMENT_BYTES`、`DEFAULT_MAX_RECIPIENTS`、`MAX_ATTACHMENT_BYTES_LIMIT`、`MAX_RECIPIENTS_LIMIT`，另有 `mail-imap` / `mail-pop3` feature 下的共享入站与传输模块 `inbound`、`tls`、`InboundMail`、`InboundAttachment`、`InboundInlineAsset`、`InboundMailLimits`、`DEFAULT_MAX_INBOUND_MESSAGE_BYTES`、`DEFAULT_MAX_INBOUND_ATTACHMENT_BYTES`、`DEFAULT_MAX_INBOUND_ATTACHMENTS` 以及子模块 `imap`（`mail-imap`）与 `pop3`（`mail-pop3`） |
| `kxed::plugins::mesh`（feature） | `MeshPlugin`、`MeshCapability`、`AppCtxMesh`、`MeshClient`、`MeshPeerClient`、`MeshStream`、`MeshStreamSender`、`MeshStreamReceiver`、`MeshConfig`、`MeshPeerConfig`、`MeshCaller`、`MeshDirection`、`MeshPeerInfo`、`MeshBroadcastReport`、`MeshBroadcastFailure`、`MeshError`、`MESH_SUBPROTOCOL`、`MESH_PROTOCOL_VERSION`、`DEFAULT_MESH_PATH`、`DEFAULT_MAX_FRAME_BYTES`、`DEFAULT_MAX_IN_FLIGHT`、`DEFAULT_MAX_CONNECTIONS`、`DEFAULT_STREAM_INITIAL_CREDITS`、`DEFAULT_COMPRESSION_THRESHOLD_BYTES`、`DEFAULT_PEER_CONNECTIONS`、`MAX_PEER_CONNECTIONS`、`MIN_FRAME_BYTES`、`MIN_PSK_BYTES` |
| `kxed::plugins::notify`（feature） | `NotifyPlugin`、`NotifyConfig`、`NotifyCapability`、`AppCtxNotify`、`Notify`、`Notification`、`DatabaseNotification`、`Notifications`、`Recipient`、`Channels`、`ChannelStatus`、`NotifyChannel`、`ChannelDelivery`、`ChannelOutcome`、`HttpChannel`（另开 `http-client`）、`SmtpChannel`、`SmtpChannelAttachment`、`SmtpChannelMessage`（另开 `mail`）、`Sent`、`NotifyStore`、`NotifyStoreBackend`、`NotifyStoreFuture`、`NotifyTables`、`SqlNotifyStore`、`NewNotification`、`OutboxDelivery`、`NotifyRelay`、`RelayReport`、`DeadLetter`、`DeadLetterReplay`、`NotifyError`，表名与上限（`NOTIFICATIONS_TABLE`、`OUTBOX_TABLE`、`DEAD_LETTER_TABLE`、`MAX_BATCH_SIZE`、`MAX_BODY_BYTES`、`MAX_COUNTED_PENDING_ROWS`、`MAX_NAME_BYTES`、`MAX_PURGE_IDS`、`MAX_RECIPIENT_ID_BYTES`、`MAX_RECIPIENT_KIND_BYTES`、`MAX_REPLAY_ROWS`），另有 `notify-webpush` feature 下的 `WebPushChannel`、`WebPushConfig`、`WebPushSubscription`、`WebPushMessage`、`WebPushUrgency`、`WebPushError`、`encrypt_web_push_payload`、`sign_vapid_jwt`、`DEFAULT_VAPID_EXPIRATION`、`DEFAULT_WEBPUSH_TTL`、`MAX_VAPID_EXPIRATION`、`MAX_WEBPUSH_PAYLOAD_BYTES`，另有 `notify-fcm` feature 下的 `FcmChannel`、`FcmConfig`、`FcmMessage`、`FcmError`、`DEFAULT_FCM_ENDPOINT_BASE`、`DEFAULT_FCM_TOKEN_URI` |
| `kxed::plugins::nsh`（feature） | `NshPlugin`、`NshConfig`、`NshWebConfig`、`NshCapability`、`NshHandle`、`AppCtxNsh`、`NshError`、`NshTablesError`、`NshSigningKey`、`NshPlatform`、`NshPackageRecord`、`NewNshPackage`、`NshAppRelease`、`NewNshAppRelease`、`NshPlatformAsset`、`NshPatchAsset`、`NshRevocationList`、`NshManifest`、`NshManifestPackage`、`NshManifestNotesEntry`、`NshSignedManifest`、`NshStore`、`NshStoreFuture`、`MemoryNshStore`、`NshTables`、`NshRpcClientOptions`、`generate_nsh_rpc_client`、`sha256_hex`、`validate_app_id`、`validate_asset_file_name`、`validate_channel`、`verify_ed25519_signature`、`DEFAULT_NSH_PREFIX`、`DEFAULT_NSH_CHANNEL`、`DEFAULT_NSH_PACKAGES_TABLE`、`DEFAULT_NSH_APP_RELEASES_TABLE`、`DEFAULT_NSH_REVOCATIONS_TABLE`、`DEFAULT_NSH_BLOBS_TABLE`、`NSH_RPC_RUNTIME_TS`，另有 `nsh-sql` 下的 `SqlNshStore`、`nsh_migrations`、`nsh_migrations_with_tables`，以及 `nsh-ssr` 下的 `NshSsr`、`NshPage` 和 `NshPlugin::with_ssr` |
| `kxed::plugins::object_store`（feature） | `ObjectStorePlugin`、`S3Config`、本机目录后端的 `LocalStoreConfig`、两种后端共用的 `ObjectStoreConfig`、`ObjectStoreMirrorPolicy`、`ObjectStoreCapability`、`AppCtxObjectStore`、`ObjectStoreClient`、`ObjectPath`、`ObjectPage`、`MAX_LIST_PAGE`、`ObjectReader`、`ObjectWriter`、`SignedUrlOptions`、`VariantSpec`、`ObjectStoreError`、上游 crate `object_store`、`FilePartStore`、`StoredFile`，另有 `object-store-tus` feature 下的 `TusConfig`、`TusService`、`TusHooks`、`TusCreateRequest`、`TusCompletedUpload`、`TusError`、`TusSession`、`TusSessionLock`、`TusSessionStore`、`CacheTusSessionStore`、`TusSweepReport`、`TUS_VERSION`、`MIN_PART_SIZE_BYTES`、`DEFAULT_PART_SIZE_BYTES`、`DEFAULT_MAX_PATCH_BYTES`、`DEFAULT_MAX_SIZE_BYTES`、`DEFAULT_SESSION_LIFETIME`、`DEFAULT_LOCK_LEASE`、`DEFAULT_LOCK_WAIT`、`DEFAULT_STAGING_PREFIX` |
| `kxed::plugins::inspect`（feature） | `InspectPlugin`、`InspectConfig`、`InspectedRequests`、`InspectedRequest`、`InspectedStatement`、`InspectedLog`、`layer`、`MAX_ENTRIES` |
| `kxed::plugins::openapi`（feature） | `OpenApiPlugin`、`OpenApiConfig`、`RouteDocs`、`methods`、`Routes`、宏 `routes!`、上游 crate `utoipa` |
| `kxed::plugins::outbox`（feature） | 统一 Outbox 调度底座：`BackoffSchedule`、`LeaseOwner`、`OutboxRelayPolicy`、`ManagedRoundOutcome`、`StopBudget`、`StopGate`、`run_relay_loop`、`run_managed_relay_loop`、`surrender_with_deadline` |
| `kxed::plugins::reliable_push`（feature） | `ReliablePushPlugin`、`ReliablePushConfig`、`ReliablePushBackendKind`、`ReliablePushTables`、`ReliablePushTablesError`、`DEFAULT_EVENTS_TABLE`、`DEFAULT_TOPICS_TABLE`、签名 Webhook Outbox（`SignedWebhookOutbox`、`WebhookSigner`、`mask_headers`、`mask_header_map`、`is_sensitive_header_name`、`REDACTED_HEADER_VALUE`、`MemoryWebhookOutboxStore`、`WebhookOutboxStore`、`WebhookOutboxRecord`、`WebhookEnqueueRequest`、`WebhookAttemptRecord`、`WebhookDeliveryStatus`、`WebhookBackoffPolicy`、`OutboxTickReport`、`WebhookDeliveryRequest`、`WebhookDeliveryResponse`、`WebhookTransport`、`WebhookTransportError`、`WebhookOutboxError`），另有 `reliable-push-sql` feature 下的 `SqlPush`、`reliable_push_migrations`、`reliable_push_migrations_with_tables`、`SqlWebhookOutboxStore`、`webhook_outbox_migrations`、`WEBHOOK_OUTBOX_TABLE`，以及 `http-client` feature 下的 `HttpWebhookTransport` |
| `kxed::plugins::redis`（feature） | `RedisPlugin`、`RedisConfig`、`RedisCapability`、`RedisPool`、`AppCtxRedis`、`RedisError`、`redis_error_of`、上游 crate `fred`，另有 `redis-replicas` feature 下的 `RedisReplicaConfig` |
| `kxed::plugins::rollups`（feature） | 插件与核心（`RollupsPlugin`、`RollupsConfig`、`RollupsGuardMode`、`RollupsCapability`、`AppCtxRollups`、`Rollups`、`RollupEngine`、`RollupError`、`UnmarkedSourceWriteError`、`ReportCutoff`）、契约与时钟（`RollupKey`、`RollupSlice`、`RollupMeasures`、`RollupRow`、`RollupSpec`、`RollupSource`、`RollupSourceSpec`、`WatchedTableRule`、`RollupClock`、`SharedRollupClock`、`SystemRollupClock`、`UtcDay`、`RollupDayValue`）、存储与快照护栏（`RollupLedgerStore`、`RollupStore`、`RollupTables`、`WindowRow`、`MarkRow`、`DoneDays`、`RollupWriteLock`、`WriteLockGuard`、`SnapshotBackend`、`SnapshotSession`、`SnapshotCtx`、`SnapshotUsage`、`SnapshotUsageCollector`、`NoopSnapshotUsageCollector`、`WriteGuard`、`GuardedConnection`、`GuardedTransaction`）、报告与事实流（`TickReport`、`WorkReport`、`RollupWorkKind`、`CheckReport`、`RollupsStatusSnapshot`、`RollupStatusEntry`、`FactFeed`、`SourceFacts`、`FactSourceSpec`、`FactPageOptions`、`FactPage`、`FactRecord`、`FactCountEntry`、`SinceCursor`）、函数（`add_duration`、`build_insert_statement`、`compute_cell_diff`、`cutoff_not_published_response`、`datetime_to_micros`、`elapsed_secs`、`floor_tick`、`format_sql_timestamp`、`into_fact_http_response`、`is_untracked`、`is_within_migration`、`load_existing_rows`、`micros_to_datetime`、`mysql_physical_clock_sql`、`next_tick_after`、`postgres_physical_clock_sql`、`refresh_rollup`、`refresh_rollup_day`、`refresh_rollup_slices`、`require_published_cutoff`、`sub_duration`、`tidb_as_of_sql`、`tidb_physical_clock_sql`、`tidb_session_snapshot_sql`、`transaction_options_for`、`untracked`、`upsert_typed_rows_within`、`validate_table_prefix`、`within_marked_tx`、`within_migration`）与常量（`APP_WINDOW_KEY`、`DEFAULT_FACT_PAGE_LIMIT`、`DEFAULT_MAX_RECOMPUTE_BYTES`、`DEFAULT_MAX_ROWS_PER_TX`、`DEFAULT_SLICES_PER_CALL`、`DEFAULT_SLICE_CHUNK_SIZE`、`DEFAULT_TABLE_PREFIX`、`FACT_RETRY_AFTER_SECS`、`MARKS_TABLE_SUFFIX`、`MAX_FACT_PAGE_LIMIT`、`MAX_TABLE_PREFIX_BYTES`、`METRIC_DRIFT_TOTAL`、`METRIC_LAG_SECONDS`、`METRIC_ROUND_DURATION_SECONDS`、`METRIC_WRITTEN_ROWS_TOTAL`、`WINDOWS_TABLE_SUFFIX`） |
| `kxed::plugins::rpc`（`rpc-grpc`、`rpc-jsonrpc`、`rpc-mcp`、`rpc-ts`、`rpc-java`、`rpc-php`、`vite`） | 子模块 `grpc`（`GrpcProceduresPlugin`）、`jsonrpc`（`JsonRpcPlugin`、`JsonRpcRequest`、`JsonRpcResponse`、`JsonRpcId`、`JsonRpcError`、`APP_ERROR_MAX`、`APP_ERROR_MIN`、`DEFAULT_MAX_BATCH_SIZE`、`DEFAULT_MAX_BODY_BYTES`、`DEFAULT_PATH`、`INTERNAL_ERROR`、`INVALID_PARAMS`、`INVALID_REQUEST`、`JSONRPC_VERSION`、`METHOD_NOT_FOUND`、`PARSE_ERROR`，另开 `http-client` 时有 `JsonRpcClient`、`JsonRpcClientError`、`JsonRpcBatchItem`、`JsonRpcBatchOutcome`）、`mcp`（`McpPlugin`、`McpGovernanceConfig`、`ProcedureGovernance`、`ProcedureRisk`、`RestrictedMcpConfig`、`RestrictedMcpAuthenticator`、`RestrictedMcpRequest`、`RestrictedMcpIdentity`、`RestrictedMcpAuthError`、`DEFAULT_MAX_EXECUTE_CALLS`、`DEFAULT_MAX_SEARCH_LIMIT`、`DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES`、`DEFAULT_RESTRICTED_TIMEOUT`、`DEFAULT_SEARCH_LIMIT`、`EXECUTE_TOOLS_NAME`、`SEARCH_TOOLS_NAME`）、`codegen`（离线命令与代码生成，不是生命周期 plugin，引用对应子模块只为把命令编进 binary：子模块 `java` 含 `generate`、`php` 含 `generate`、`ts` 含 `RpcTarget`、`RpcInt64Mode`、`RpcTsOptions`、`generate`、`generate_with`、`ERRORS`、`RUNTIME`、`WS`、`vite` 含 `PLUGIN_SOURCE`、`PLUGIN_REV`、`plugin_source`、`plugin_rev`、`write_or_check_plugin`） |
| `kxed::plugins::search`（feature） | Plugin 与句柄（`SearchPlugin`、`SearchConfig`、`AnalyticsConfig`、`SearchCapability`、`AppCtxSearch`、`Search`、`ConfiguredSearchEngine`、`SearchLimits`、`SearchError`）、检索（`Searchable`、`SearchRequest`、`SearchHits`、`SearchPage`、`Scope`、`Filter`、`FilterValue`、`Sort`、`SortOrder`、`Total`、`Hydrated`、`hydrate`、`scope_condition`）、索引（`IndexSchema`、`IndexWriter`、`IndexOperation`、`OperationOutcome`、`FieldType`、`SearchSyncStore`、`SearchSyncTables`、`SqlSearchSyncStore`、`sync`）、引擎（`Engine`、`EngineCapabilities`、`SearchEngineKind`、`SearchEngine`、`DatabaseEngine`、`MemoryEngine`，各引擎 feature 下的 `ElasticsearchEngine`、`ElasticsearchOptions`、`OpenSearchEngine`、`OpenSearchOptions`、`ClusterAuth`、`ClusterConfig`、`Refresh`、`RefreshSetting`、`MeilisearchConfig`、`MeilisearchEngine`、`TypesenseConfig`、`TypesenseEngine`）、上限（`DEFAULT_LIMIT`、`DEFAULT_TEXT_SEARCH_CONFIG`、`MAX_IN_VALUES`、`MAX_LIMIT`、`MAX_TEXT_BYTES`、`MAX_WINDOW`） |
| `kxed::plugins::security`（feature） | `SecurityPlugin`、`SecurityConfig`、`SecurityCapability`、`SecurityMetrics`、`SecurityRejectReason`、`SecurityHeadersConfig`、`CspPreset`、`CorsConfig`、`CsrfConfig`、`HttpsRedirectConfig`、`TrustedProxyConfig`、`TrustedProxyPolicy`，限流（`RateLimitConfig`、`RouteRateLimitConfig`、`RateLimitBackendKind`、`AppCtxRateLimiter`、`RateLimiter`、`RateQuota`、`RateStatus`、`RateLimitError`、`RateQuotaError`） |
| `kxed::plugins::session`（feature） | Plugin 与配置（`SessionPlugin`、`SessionConfig`、`SessionCookieConfig`、`SessionMemoryConfig`、`SessionAnonymousConfig`、`SameSiteConfig`、`CookieProtection`、`SessionBackend`、`SessionBackendKind`、`SessionCapability`、`SessionMetrics`、`SessionBackendOperation`、`AppCtxSession`）、会话锁（`session_block`、`SessionBlock`、`SessionBlockService`）、extractor 与记录（`Session`、`SessionError`、`FlashedInput`、`SessionExpiry`、`Expiry`、`SessionClass`、`SessionKey`、`ParseSessionKeyError`、`SessionRecords`、`LoadedRecord`、`StoredRecord`）、存储（`SessionStore`、`SessionReader`、`SessionStoreLocality`、`SessionStoreScope`、`MemorySessionStore`，`session-redis` 下的 `RedisSessionStore`，`seaorm-*` 下的 `SqlSessionStore`、`SessionTables`）、认证与 CSRF（`mark_authenticated`、`clear_authenticated`、`is_authenticated`、`cycle_id_keep_old`、`persist_until`、`csrf_token`、`verify_csrf`、`CsrfToken`、`CsrfError`、`RequireCsrfHeader`、`AUTHENTICATED_KEY`、`CSRF_HEADER`、`CSRF_SESSION_KEY`、`PERSIST_UNTIL_KEY`）、单账号设备排他租约（`session-lease` 下的 `lease`、`AppCtxDeviceLease`、`DeviceLease`、`DeviceLeaseCapability`、`DeviceLeaseError`、`DeviceLeasePlugin`、`Lease`）、上游 crate `tower_sessions` |
| `kxed::plugins::settings`（feature） | `SettingsPlugin`、`SettingsConfig`、`SettingsGroup`（trait 与 derive）、`AppCtxSettings`、`SettingsError`、`SettingsStore`、`SettingsStoreFuture`、`SettingsRow`、`SqlSettingsStore`、`SettingsTables`、`SettingsTablesError`，子模块 `groups` 与 `flags`，设置页字段 `SettingsField`、`SettingsFieldKind`，再开 `livecell-fly` 时的 Fly 设置页 `SettingsPage`，表名 `SETTINGS_TABLE`、`DEFAULT_SETTINGS_TABLE`、`DEFAULT_FEATURES_TABLE`、`DEFAULT_FEATURES_WRITE_LOCK_TABLE`，上限 `MAX_SETTINGS_BYTES`；功能开关与灰度放量（`AppCtxFeatures`、`Features`、`FeatureFlagStore`、`FeatureStoreFuture`、`FeatureOverrideRow`、`SqlFeatureFlagStore`、`FeatureMeta`、`FeatureScopeConfig`、`FeatureScopeLoader`、`ScopeOption`、`ScopeOptionsFuture`、`FeatureRollout`、`FeatureSnapshot`、`FeatureSummary`、`FeatureScopeOverride`、`FeaturesError`、`RequireFeature`、`RequireFeatureService`、`require_feature`、`FeaturesPage`、`FEATURES_TABLE`、`MAX_FEATURE_NAME_BYTES`、`MAX_SCOPE_BYTES`、`MAX_OVERRIDES`） |
| `kxed::plugins::spreadsheet`（feature） | 插件与编解码（`SpreadsheetPlugin`、`SpreadsheetConfig`、`SpreadsheetCapability`、`AppCtxSpreadsheet`、`SpreadsheetError`、`spreadsheet_error_of`、`TabularFormat`、`TabularSchema`、`TabularSheet`、`ColumnSpec`、`ColumnFormat`、`CellValue`、`TabularReader`、`TabularWriter`、`TabularReadOptions`、`TabularWriteOptions`、`CsvReader`、`CsvWriter`、`CsvOptions`、`TemplateOptions`）、导入导出（`ImportMode`、`ImportOptions`、`ImportReport`、`ImportRowError`、`ImportedRow`、`RawRow`、`MappedRow`、`RowMapper`、`FieldIssue`、`HeaderResolution`、`ReceiptColumns`、`BatchApplyOutcome`、`StreamingExport`、`MultiSheetExport`、`ExportOptions`、`ExportSheet`、`CursorPage`、`ExportAuditEvent`、`TransferDispatchMode`、`AsyncExportOutcome`、`AsyncExportRequest`、`AsyncImportOutcome`、`AsyncImportRequest`、`SpreadsheetJobProgress`、`classify_transfer_size`、`normalize_header_token`、`run_import`）、上限常量（`DEFAULT_BATCH_SIZE`、`DEFAULT_DOWNLOAD_URL_LIFETIME`、`DEFAULT_EXPORT_PAGE_SIZE`、`DEFAULT_MAX_COLUMNS`、`DEFAULT_MAX_COMPRESSION_RATIO`、`DEFAULT_MAX_DECOMPRESSED_BYTES`、`DEFAULT_MAX_EXPORT_ROWS`、`DEFAULT_MAX_IMPORT_ROWS`、`DEFAULT_MAX_SYNC_BYTES`、`DEFAULT_MAX_SYNC_ROWS`），`object-store` 下有 `AsyncSpreadsheetRunner`，`spreadsheet-xlsx` 下有 `inspect_zip_bytes`、`XlsxOptions`、`XlsxReader`、`XlsxWriter`、`ZipInspection`（再开 `livecell-fly` 有 `fly_transfer_formats`、`XlsxExportFormat`、`XlsxImportFormat`），`notify` 下有 `notify_job_completed`、`SpreadsheetJobNotification`，`seaorm-*` 下有 `SeaOrmFindFuture`、`SeaOrmImportCtx`、`SeaOrmImportStrategy`、`SeaOrmImporter`、`SeaOrmRowBinder` |
| `kxed::plugins::state_machine`（feature） | Plugin 与配置（`StateMachinePlugin`、`StateMachineConfig`、`StateMachineBackendKind`、`StateMachineCapability`、`AppCtxStateMachine`、`StateMachineHandle`、`BoundMachine`、`TypedRecord`、`StateMachineError`）、声明式定义（`MachineDefinition`、`MachineBuilder`、`StateKey`、`EventKey`、`TransitionRule`、`GuardCtx`、`TransitionGuard`、`AfterTransitionEvent`、`AfterTransitionHook`、`BoxFuture`、`FireOptions`、`TransitionOutcome`）、存储适配器（`StateMachineStore`、`StoreFuture`、`StoreError`、`MachineRecord`、`TransitionRecord`、`CreateResult`、`CommitRequest`、`CommitResult`、`HistoryQuery`、`MemoryStateMachineStore`，`state-machine-redis` 下的 `RedisStateMachineStore`，`seaorm-*` 下的 `SqlStateMachineStore`、`StateMachineTables` 与 `PendingTxTransition`） |
| `kxed::plugins::templates`（feature） | `TemplatesPlugin`、`TemplatesConfig`、`SiteTemplatesConfig`、`TemplatesCapability`、`AppCtxTemplates`、`Templates`、`Rendered`、`EmbeddedTemplates`、`TemplateFormErrors`、上游 crate `minijinja` |
| `kxed::plugins::seaorm`（任一 `seaorm-*` feature） | Plugin 与连接（`SeaOrmPlugin`、`DatabaseConfig`、`DatabaseCapability`、`DatabaseConnection`、`DatabaseConnectionName`、`NamedConnection`、`NamedConnections`、`AppCtxDatabase`、`AsConnection`、`SqlDialect`、`SqliteJournalMode`、`SlowStatementLevel`、`ErrorCause`、`DATABASE_CONNECTION_MISSING`、`dialect`、`bound_release`、`close_budget`、`fence`、`ddl_lock_key`、`lock_for_ddl`、`lock_for_ddl_named`、`schema_current`、`begin_transaction`、`transaction`、`MYSQL_TIDB_SESSION_STATEMENTS`、`SessionDialect`、`SessionPreflightReport`、`SessionProbeResult`、`SessionStatement`、`preflight_session_statements`、`preflight_session_statements_with`、`session_statements_for`、上游 crate `sea_orm`）、路由模型绑定与加密列（`Found`、`FoundOf`、`FoundWithTrashed`、`FoundWithTrashedOf`、`RouteBinding`、`Encrypted`、`Translatable`）、分页与列表 procedure（`PaginateJson`、`ListSpec`、`SortColumns`、`AppCtxList`）、子模块 `audit`、`tenant`、`lock_version`、`tidb`（TiDB Cloud / TiFlash 原生建表与副本原语：`TiDbTableOptions`、`TiDbTtl`、`RangePartition`、`RangeBound`、`TiDbMigrationTarget`、`TiFlashOutcome`、`ColumnCommentExt`、`render_create_table`、`render_create_index`、`create_table_with_options`、`ensure_tiflash_replica`）、种子（`Seed`、`Seeder`、`Seeders`、`NamedSeeders`），`seaorm-migration` 下的迁移（`sea_orm_migration`、`async_trait`、`MigrationLock`、`MigrationState`、`SeaOrmMigrations`、`NamedMigrations`、`PluginMigrations`、`PRIORITY_AUDIT`、`PRIORITY_ACCOUNTS`、`PRIORITY_PLUGIN`、`SerializedMigration`、`RollbackError`、`migrate_serialized`、`down_serialized`），`seaorm-object-store` 下的附件列（`Attachment`），`testing` feature 下的子模块 `testing` |
| `kxed::plugins::webhook`（feature） | `WebhookPlugin`、`WebhookCapability`、`SignedWebhookOutbox`、`WebhookSigner`、`mask_headers`、`mask_header_map`、`is_sensitive_header_name`、`REDACTED_HEADER_VALUE`、`MemoryWebhookOutboxStore`、`WebhookOutboxStore`、`WebhookOutboxRecord`、`WebhookEnqueueRequest`、`WebhookAttemptRecord`、`WebhookDeliveryStatus`、`WebhookBackoffPolicy`、`OutboxTickReport`、`WebhookDeliveryRequest`、`WebhookDeliveryResponse`、`WebhookTransport`、`WebhookTransportError`、`WebhookOutboxError`，另有 `http-client` 下的 `HttpWebhookTransport` 与 `webhook-sql` 下的 `SqlWebhookOutboxStore`、`WebhookTables`、`WebhookTablesError`、`webhook_outbox_migrations`、`webhook_outbox_migrations_with_tables`、`WEBHOOK_OUTBOX_TABLE` |

`task`、`event`、`resident`、`dispatch` 以及 `seaorm-*` 下的 `audit`、`tenant`、`lock_version` 同时存在于宏命名空间与模块命名空间，互不冲突。各内置能力的底层 `Plugin` 与 `Settings` 类型不经门面重导出，自定义组装请直接依赖对应 capability crate。上表由 `docs-check` 对照源码导出逐名核验。

prelude 只放写 handler、Task、Resident 与监听服务时常用的名字：

| 类别 | 名字 |
|---|---|
| 宏 | `dispatch`、`event`、`handles`、`on`、`resident`、`task`、`query`、`mutation`、`subscription`，`Serialize`、`Deserialize`、`Validate`、`CallFailure` 与 `ConfigSection` derive |
| 类型 | `App`、`AppCtx`、`AppErr`、`SideEffectFailure`、`ConfigLoader`、`ConfigSection`、`DispatchError`、`TaskCtx`、`NormalTask`、`TaskFailure`、`CronSchedule`、`CronMisfire`、`CronOverlap`、`Resident`、`Handles`、`ResidentCtx`、`Socket`、`Msg`、`Topic`、`Conn`、`CloseReason`、`Command`（trait 与 derive）、`Output`、`usage_error`，以及开任一 `seaorm-*` feature 时的记录绑定 `Found` |
| 匿名引入的 trait | `AppCtxAccess`（含 `ctx.http_drain_signal()`）、`AppCtxCrypto`（`ctx.app_key()`、`ctx.app_keyring()`、`ctx.crypto()`、`ctx.signer()`、`ctx.webhook::<S>()`、`ctx.encrypt_secret*`、`ctx.decrypt_secret*`）、`AppCtxSite`、`AppCtxTasks`、`AppCtxEvent`、`AppCtxResidents`（`ctx.resident(id)`、`ctx.residents()`）、`AppCtxProcedures`（`ctx.call(..)`、`ctx.system()`、`ctx.is_dry_run()`、`ctx.expected_version()`）、`AppCtxPush`、`AppCtxPublish`、`AppCtxPresence`、`AfterSideEffect`、`CallFailure`、`ExposeSecret`、`WsExt`，打开 `auth`、`batch-ingest`、`cache`、`client-meta-device`、`client-meta-ip`、`domain-events`、`http-client`、`i18n`、`ledger`、`livecell`、`mail`、`notify`、`object-store`、`redis`、`rollups`、`search`、`security`、`session`、`settings`、`state-machine`、`templates`、`seaorm-*` feature 时另有 `AppCtxAuth`（`ctx.default_guard()`、`ctx.password_verifier()`、`ctx.auth_sessions()`、`ctx.auth_sessions_of(guard)`、`ctx.two_factor_login()`、`ctx.two_factor_login_of(guard)`、`ctx.totp_setup(accounts)`、`ctx.totp_setup_of(guard, accounts)`、`ctx.recent_auth()`，再开任一 `seaorm-*` 时的 `ctx.accounts()`）、`AppCtxBatchIngest`（`ctx.batch_ingest()`）、`AppCtxCache`（`ctx.cache()`、`ctx.cache_scope()`）、`AppCtxDevice`（`ctx.device_detector()`）、`AppCtxDomainEvents`（`ctx.domain_events()`）、`AppCtxFeatures`（`ctx.features()`）、`AppCtxHttp`（`ctx.http()`）、`AppCtxI18n`（`ctx.i18n()`、`ctx.site_i18n()`、`ctx.i18n_for_site(..)`）、`AppCtxIp`（`ctx.ip_info(ip)`）、`AppCtxLedger`（`ctx.ledger()`）、`AppCtxLivecell`（`ctx.livecell()`，再开 `livecell-fly` 时的 `ctx.fly_accounts()` 与 `ctx.fly_two_factor()`，再开 `livecell-object-store` 时的 `ctx.livecell_uploads()`）、`AppCtxMail`（`ctx.mailer()`）、`AppCtxNotify`（`ctx.notify(..)`、`ctx.notifications(..)`）、`AppCtxNsh`（`ctx.nsh()`）、`AppCtxObjectStore`、`AppCtxRedis`（`ctx.redis()`）、`AppCtxRollups`（`ctx.rollups()`、`ctx.rollup_mark::<R>(..)`、`ctx.report_cutoff()`）、`AppCtxSearch`（`ctx.search()`）、`AppCtxRateLimiter`（`ctx.rate_limiter()`）、`AppCtxSession`（`ctx.session_scope()`、`ctx.session_reader()`）、`AppCtxSettings`（`ctx.settings::<T>()`、`ctx.save_settings(..)`）、`AppCtxStateMachine`（`ctx.state_machine()`）、`AppCtxTemplates`（`ctx.render_template(..)`）、`AppCtxDatabase`（`ctx.db()`、`ctx.db_of(name)`、`ctx.db_dialect()`、`ctx.db_connections()`、`ctx.transaction(attempts, work)`、`ctx.transaction_of(name, attempts, work)`）、`AppCtxList`（`ctx.list(spec, &input)`）、`PaginateJson`（`find()` 链上的 `paginate_json`、`cursor_json`、`cursor_json_desc`）、`TenantScoped`（泛型代码的 `E::scoped(&ctx)`）、`FilePartStore`（`file.store(&stores, &path)`）、`BeginWrite`（开 `task-sqlite`、`task-postgres`、`task-mysql` 或 `seaorm-*` 时 sea-orm 连接上的 `db.begin_write()`，`.within(&txn)` 的事务用它开） |
| 其他 | `tokio`、`Json`、`Form`、`Path`、`Query`（解析拒绝见[第 5.1 节](#51-http)），分页 `PageQuery`、`CursorQuery`、`Collection`，procedure 类型 `Streamed`、`TaskRef`、`error_code`、`UploadRef`、`Id`、`WithId`、`ListInput`、`OptionsInput`，`ToSchema` 与 `utoipa`，连接与多站点元信息 `ClientIp`（可信代理见[第 3.2 节](#32-官方插件和请求-pipeline)，`bucket()` 聚合来源）、`RequestOrigin`（`scheme`/`host`/`origin`/`url_builder`/`resolve_path`）、`RequestScheme`（`Http`/`Https`）、`PeerAddr`、`RawRequestUri`、`HostCaptures`、`SitePolicy`、`SiteSessionPolicy`、`SiteSessionCookieOverride`、`SiteSameSite`、`SiteSecurityPolicy`、`SiteCsrfPolicy`、`SiteLocalePolicy`、`SiteTemplatePolicy`，路由方法 `get`、`post`、`put`、`patch`、`delete`、`head`、`options`，统一授权契约 `AccessPrincipal`、`AccessResource`、`ActionSet`、`AuthContext`、`Authorizer`、`AuthzDecision`、`AuthzError`、`FilterPlan`、`PrincipalUid`、`RouteAuthDecl`，多租户 `tenant_route`、`CurrentTenant`，加密与验签 `Cookies`、`Cookie`、`require_signature`、`VerifiedWebhook`、`WebhookSource`、`WebhookScheme`，错误上报 `ErrorEvent`、`ErrorReporter`，`StatusCode`，`Bytes` |

匿名引入的 trait 仅挂载上下文方法，不占用用户类型命名空间；未注册对应插件时调用其方法统一返回 500 `state_not_registered`。`kxed::prelude::tokio` 即 tokio 本身，prelude 与门面均不暴露任何 Fabric 节点层 API。

### 示例与多进程验证

全部可运行示例清单见 [`examples/README.md`](../examples/README.md)，界面组件行为见 [`LIVECELL.md`](../crates/livecell/docs/LIVECELL.md) 与 [`FLY.md`](../crates/livecell/docs/FLY.md)。其中三个示例直接承担真实多进程门禁验证：

- **[`examples/full-backend`](../examples/full-backend)（`cargo xtask task-cluster-smoke`）**：双进程 `placement.quorum=2` 验证跨节点 Task 查询/取消、亲和 Task 检查点与推迟、执行者 SIGKILL 后接管续跑，以及 Cron 跨节点取消不复活。
- **[`examples/livecell-cluster`](../examples/livecell-cluster)（`cargo xtask livecell-cluster-smoke`）**：验证多进程 Pinned 会话归址、跨节点透明转发、共享对象存储上传与节点故障后的快照重挂。
- **[`examples/fly-tenant`](../examples/fly-tenant)（`cargo xtask fly-cluster`）**：验证多租户后台登录、行级权限隔离与跨节点会话重挂。

### 2.1 命令进程

同一个应用二进制根据启动参数自动进入常驻服务、离线命令或启动档命令进程：

```mermaid
flowchart TD
    bin["应用 binary 入口 #[kxed::main]"] --> arg{"命令行参数"}
    arg -->|"无参数或 serve"| srv["服务进程：按原配置启动 Fabric 与全部 Plugin，接流量并监听信号"]
    arg -->|"离线档子命令（about / routes / config check 等）"| off["只读编译期声明与配置文件，不启动 Plugin，输出结果退出"]
    arg -->|"启动档子命令（migrate / task / auth 等）"| cmd["命令进程：裁剪执行面配置（关公网端口、Task 执行、Resident 承载与集群加入）"]
    cmd --> boot["启动全部 Plugin（注入 CommandProcess 标记） -> 执行 check/run -> 逆序停机退出"]
```

启动档命令复用服务进程的同一份配置加载器，但在启动前强制覆盖以下执行面配置：

- 将 `tasks.execution.enabled`、`tasks.scheduling.enabled`、`residents.hosting.enabled`、`server.public.enabled` 全部置为 `false`。
- 清空 `fabric.seeds`、`fabric.cluster.bind`、`fabric.gossip.bind`，将 `fabric.discovery.mode` 设为 `"none"`，将 `expected_nodes` 与 `quorum` 设为 `1`，并清空 `fabric.psk*`、各 `advertise`、`pod_ip` 与 `fabric.advertise_cidr`。
- 将 HTTP 绑到 `127.0.0.1:0`，关闭独立运维端口与独立 WebSocket 端口，清空 `server.addr_file`，且跳过 `App::cron` 计划注册。

因此命令进程不接外部流量、不跑后台任务、不承载 Resident、也不加入集群；已注册插件照常启动并可通过框架状态 `CommandProcess` 识别当前环境（如 Search 停用后台 relay、SeaORM 跳过自动迁移、Livecell 不起转发器）。

在命令进程中调用各能力的结局如下：

| 调用接口 | 命令进程内的行为与返回 |
|---|---|
| `ctx.submit(task)`、`TaskService` 死信与 Cron 管理 | 正常生效：写入共享 Task 存储，交由在线的服务进程领取执行 |
| `ctx.emit(event)` | `durable` 订阅者正常写入持久 Task；仅有普通或 `every_process` 订阅者时返回 `EmitError::Emit(Reject::Closed)`（code `closed`，退出 69）；混合订阅时命令成功并写 warn；带 `.within(..)` 时提交后由服务进程统一派发 |
| `ctx.push(uid, event)` | 拒绝：返回 `Rejected(Reject::Closed)`（503 `closed`，退出 69）；命令进程没有任何连接 |
| `ctx.broadcast(topic, event)` | 拒绝：返回 `Rejected(Reject::Closed)`，同上 |
| `ctx.resident::<R>(id)` 的 `call` 与 `notify` | 拒绝：立即返回 `ResidentCallError::Closed`（code `resident_closed`，退出 69），不等待重试 |
| `#[dispatch]` 函数 | 拒绝：返回 `DispatchError::NoExecutor`（code `dispatch_no_executor`，退出 69），不在命令进程自己的状态上执行函数体 |
| `is_online`、`online_count`、`topic_members` | 返回空视图（`false`、`0`、空列表），结束时向 stderr 输出一行提示（`--json` 下不输出） |
| 进程内 Moka `Cache`、`RateLimiter`、内存 `ObjectStore` | 只作用于命令进程自己的副本，进程退出即销毁，服务进程不可见；切为 Redis 或外部存储时读写共享数据 |

官方内建运维命令遇到未共享的进程内存储时一律以退出码 69 拒绝执行（不伪造空列表）：

- 无共享 Task 存储（未打开存储、显式内存模式或 `sqlite::memory:`）时，`task`、`cron` 与本机 `stat` 拒绝执行。
- 认证或会话采用内存后端时，`auth` 与 `session` 命令拒绝执行。
- `database.url` 为内存 SQLite 时，`migrate`、`search` 与 `fly` 命令拒绝执行；自定义数据库命令可在开头调用 `DatabaseCapability::require_shared(ctx)?` 复用同一检查。

---

## 3. App 组合根

单个进程内同时只运行一个 `App` 实例，所有协议监听、状态依赖与插件都在 `App` 上装配：

| Builder 方法 | 作用与约束 |
|---|---|
| `routes` | 用 kxed `Router` 挂载 HTTP 路由与 WebSocket 路由 |
| `axum_router` | 合入原生 axum `Router` 或 `GrpcRoutes`（丢弃传入 Router 自带的 fallback；需保留其 fallback 作全局兜底时在 `routes` 内调 `Router::merge_axum`） |
| `ws` | 注册自定义 WebSocket 处理函数 `Fn(Ws) -> Future<Output = Result<(), AppErr>>` |
| `tcp(name, TcpService)` | 注册具名业务 TCP 监听，配置 codec、单帧上限与可选监听地址（[第 6.1 节](#61-业务-tcp)） |
| `udp(name, UdpService)` | 注册具名业务 UDP 监听与数据报处理函数（[第 6.2 节](#62-业务-udp)） |
| `config(ConfigLoader)` | 指定配置来源，默认 `ConfigLoader::new()`（加载 `config/**/*.toml`、环境覆盖、`.env*` 与 `KXED__*`，见 [配置参考](CONFIGURATION.md#来源与优先级)） |
| `provide(value)` / `provide_with(\|config\| ..)` | 免写 Plugin 注入单例状态；同类型重复注入或与插件状态撞型时，预检与 `start` 均报 `plugin state .. is provided by both ..` |
| `config_rule(\|config\| ..)` | 注册同步应用级配置校验闭包，在 `config check` 与 `start` 中双重执行 |
| `webhook::<S>()` | 登记入站 Webhook 来源，在预检与启动期提前核验 `webhooks.<name>` 密钥合法性（见[加密与签名](#加密与签名)） |
| `uses_config::<S>()` | 声明应用代码自行读取某个插件配置段，使其通过严格命名空间归属检查 |
| `plugins_with(\|config\| async { .. })` | 异步构造需先连库才能实例化的插件元组；离线命令仅按返回类型做静态配置检查，启动档命令与服务进程执行该闭包 |
| `version` | 设置应用版本号，写入 `kxed_build_info{app_version}` 与启动日志 `kxed ready` |
| `revision` | 设置业务应用 VCS 修订号，写入 `kxed_build_info{revision}`、`about` 与启动日志 `kxed ready`（未传时回退使用编译期冻结的 `KXED_BUILD_REVISION`） |
| `http_bind`、`ws_bind`、`management_bind` | 在代码内覆盖公网 HTTP、独立 WebSocket 与独立运维端口的绑定地址 |
| `task_store` / `task_concurrency` | 注入自定义 `TaskStore`；覆盖本进程 Normal Task 并发度（`1..=4096` 且不小于 `tasks.map.per_root_in_flight`） |
| `cron(schedule, task)` / `cron_named(name, schedule, task)` | 登记静态 Cron 计划，全部插件就绪后按序同步到存储并自动退役已删计划（动态计划名请在运行后调 `declare_cron`） |
| `udp_idle_timeout` | 覆盖 UDP Presence 绑定空闲超时（`> 0` 且 `<= 1h`） |
| `metrics_renderer` / `metrics_text` | 向 `/metrics` 末尾追加自定义文本指标（回调在异步 worker 上同步运行，严禁阻塞或查库） |
| `maintenance_page(\|message\| ..)` | 定制维护模式下的 503 响应内容（重复注册返回 `DuplicateState`） |
| `plugin` / `plugins` / `declare_plugin::<P>()` | 注册单个自定义插件、插件集合，或仅按类型声明插件供配置预检识别 |
| `logging(Logging)` / `without_logging()` | 定制或关闭 `run` / `supervise` 默认安装的全局日志订阅器（[第 14 节](#14-可观测性)） |
| `report_errors` / `dont_report` / `report_sample` | 注册脱敏错误上报器、忽略指定错误码、设置采样率（`0..=1`） |
| `check_config()` | 不起插件不绑端口，静态校验全量配置、公网暴露安全基线与未认领配置段，返回 `ConfigReport` |
| `run` / `supervise` / `start` | `run` 分发命令行或阻塞运行至停机信号（配置错误退出 78）；`supervise` 返回带信号句柄的 `Supervised`；`start` 返回嵌入式 `Running`（不装日志） |

装配期冲突拦截、声明分工与运行句柄规则如下：

- **单值方法防重与路由冲突拦截**：`config`、`version`、`http_bind` 等单值设置器重复调用返回 `App::<method> was called more than once; each App takes a single <method>`（`metrics_text/metrics_renderer` 共槽）。路由冲突与分组违例在 `config check` 与 `start` 统一返回结构化错误：同路径 WS 重复返回 `duplicate WebSocket route <path>`，HTTP 冲突返回 `conflicting HTTP route <path>: ..`，axum 冲突返回 `conflicting axum router: ..`，路径漏前导斜杠返回 `path <path> must start with '/'`。
- **宏登记声明、Builder 负责接线**：`#[task]`、`#[event]`、`#[on]`、`#[dispatch]`、`#[resident]`、`#[handles]` 通过编译期 `inventory` 自动收集并在 `start` 一次性核验重名、上限（`MAX_STORE_DECLARATIONS = 1024`）与 128 位事件编码碰撞；监听、路由、插件与 Cron 排程通过 `App` 方法显式接线。
- **预检与运行句柄 `Running`**：`./app config check` 直接输出 `check_config()` 报告（详见 [配置预检](CONFIGURATION.md#配置预检)）。`App::start()` 返回的 `Running` 提供各协议实际监听地址与 `app() -> &AppCtx`；配置 `server.addr_file` 后，就绪瞬间以原子 rename 写出包含全部端口与 `pid` 的 JSON 文件供 `AddrFile::read` 读取。
- **预留探针路径保护**：框架保留 `GET /healthz`（存活）、`GET /readyz`（就绪）与 `GET /metrics`（指标）的全部 HTTP 方法，绕过业务鉴权并受独立 4096 字节与 5 秒超时保护。`/readyz` 未就绪返回 503，首行是 `not ready`，后续输出 `reason: <原因>`（涵盖 `starting`、`draining`、`fabric not accepting`、`plugin <name>`、`plugin admission closed`、`health check <name>`、`placement degraded`、`resident takeover pending`、`runtime task failed`、`transport task exited`）；`App::health_check` 连败达阈值软摘除，恢复即回 200。

### 3.1 Plugin 系统

默认组装、底座顺序与独立 SPI 边界如下：

- **统一容器与底座分层**：`App::new()` 在同一个 `PluginManager` 中装配 Presence、Event、Resident、Task、RuntimeView、Mailbox 与 Transport。`FabricKernel` 作为更底层的通信底座先于所有 Plugin 启动、晚于所有 Plugin 停止，不出现在 `Running::plugin_statuses()` 中。
- **静态类型身份与公开 SPI**：每个 Plugin 以自身具体 Rust 类型为唯一标识（多实例用 newtype 包装）。不走门面组装时，可直接调用 `kxed-core` 的 `PluginRegistry`、`PluginManager`、`PublicHttpGraphs`、`SealedHttpPipeline` 与 `WsRoutes` 完整复现生命周期。

`Plugin` trait 包含 3 个静态判定方法与 7 个运行期生命周期钩子：

| 钩子方法 | 上下文参数 | 阶段职责与约束 |
|---|---|---|
| `declare` | `&mut PluginDeclaration` | 注册期声明强依赖 `require::<P>()`、能力契约 `require_capability` / `provide_capability`、软顺序 `after::<P>()`、停机屏障 `completion_barrier` 及预检共享元数据 `publish(value)` |
| `process_local_surfaces` | `&ProcessLocalProbe` | 静态上报当前配置下选用的进程内存储面，交由 `ProcessTopology::check_process_local` 拦截多节点状态分裂 |
| `check_config` / `check_type_config` | `&ProcessLocalProbe` | 不连外部服务，仅凭配置与构造参数静态校验合法性（`check_type_config` 为无 `self` 关联函数，供 `plugins_with` 与 `declare_plugin` 预检调用） |
| `build` | `&mut PluginBuild` | 同步读取校验配置并注入同步状态，严禁绑定端口或派生协程 |
| `start` | `PluginRun` | 按依赖正序建立连接池、注入异步状态、派生受管任务并挂载 HTTP 中间件层 |
| `ready` | `PluginRun` | 执行真实外部依赖连通性探测；HTTP 流水线封存 `seal_http_pipeline` 仅在此阶段可用 |
| `begin_drain` | `PluginStop` | 按逆拓扑第一轮通知停止接纳新工作，但保持底层资源可用供上游排空 |
| `drain` | `PluginStop` | 按逆拓扑第二轮等待本插件在途工作自然结束 |
| `shutdown` | `PluginStop` | 按逆拓扑释放连接与句柄；无论前序插件是否超时失败都必定执行，超时阶段记录在 `abandoned()` |

跨阶段误调 `provide` 或 `seal_http_pipeline` 返回 `PluginError::WrongPhase`；三类运行上下文均提供 `require_state::<T>() -> PluginResult<Arc<T>>`。

#### 六阶段退出

完整生命周期为 `build -> start -> ready -> begin_drain -> drain -> shutdown`：

- **两轮逆序分离**：全图先逆序跑完所有插件的 `begin_drain`（总预算占剩余时间的 25% 并按插件数均分，防止单个慢钩子吞掉后续排空时间），再逆序执行 `drain`。
- **超时宽限与图校验**：单阶段超时先触发 `stop_token()` 再留 `min(250ms, 预算 10%)` 宽限；启动前静态拦截重复插件、缺失依赖与环路，Transport 固定置于图末以便停机最先摘监听，`start` / `ready` 失败自动逆序回滚已启动节点。

#### service task 与 work task

插件后台异步任务受统一配额与健康联动管理：

- **常驻 `spawn` 与动态 `tasks()`**：`PluginRun::spawn(name, future)` 在全图 ready 后先做一次受控预轮询（早退或报错立即回滚启动），运行期异常退出或 panic 会将 `PluginHealth` 置为 failed 并摘除 `/readyz`。动态任务通过 `PluginRun::tasks()`（单插件上限 1024 个）在健康期派生，停机超时自动 abort 并逐一 join。
- **非阻塞轮询铁律与 `detachable`**：任何异步 handler 与受管任务单次 `poll` 严禁执行同步阻塞 I/O 或长锁。需在请求取消后继续跑完收尾的协程使用 `PluginTasks::detachable`（正常等待零额外开销，请求中途丢弃时自动移交受管池兜底）。

#### PluginTasks::spawn_blocking

同步重计算或阻塞系统调用必须放入有界阻塞池 `PluginTasks::spawn_blocking`（工作线程数 `1..=32`，全局排队上限 `1024`，满队同步返回 `PluginError`）：

- **句柄丢弃不取消**：客户端断连丢弃外层请求后，已入队的闭包仍会执行并占满配额；需按请求限流时应把信号量许可移入闭包内持有。
- **不可抢占与停机边界**：Rust 无法强行中断已开始运行的同步 `FnOnce`，闭包自身必须限制最大耗时。停机到期后框架取消未开始的排队项，对仍在运行的闭包不再等待（记录超时后继续释放其余插件，闭包捕获的值随其自然返回后析构）。

#### task 失败记录与停机预算

故障留痕与全局停机切片规则如下：

- **有界故障历史**：单条失败信息按 UTF-8 边界截断至 1024 字节，每类最多保留 64 条（停机超时保留独立专槽不被普通错误挤出），累计总数由饱和计数器导出。
- **共享截止线与屏障豁免**：所有插件共享 12 秒 `shutdown_timeout` 并通过 `slice(fraction, floor)` 切分子预算：

| 停机阶段条件 | 框架处置行为 |
|---|---|
| 全局 deadline 已耗尽但仍有钩子未跑 | 剩余钩子仍按逆序创建并免费 `poll` 一次（同步释放动作立即生效，挂起才取消），绝不跳过后续插件 |
| 常规钩子超时被取消 | 记录 `PluginError::LifecycleTimeout{plugin, phase, timeout}` 并计入退出错误 |
| 注册了 `CleanupBarrier::Drain` 或 `Shutdown` 的核心插件 | 豁免外层截断，由内部 Transport 与双门控 Task 屏障自行完成强制 abort 与逐个 join |
| `PluginManager` 全部清理完毕 | `FabricKernel` 使用独立的 3 秒预算收口底层会话、成员与内部协程 |

#### activation、admission 与 operational

运行时内部通过三个独立布尔门控协调启停时序：

- **`activation`**：全图通过 `ready` 且常驻任务预检无误后开启，放行后台服务循环。
- **`admission`**：控制是否接纳新入站网络请求与外部新提交的根 Task，停机第一步立即关闭。
- **`operational`**：保持底层连接池与内部子任务通道可用，支撑已接纳请求与任务图在排空窗口内顺利收尾。

### 3.2 官方插件和请求 pipeline

官方插件既可经 `kxed` feature 从 `kxed::plugins::<name>` 引入，也可直接依赖对应 `kxed-plugins` crate，统一用 `App::plugin(..)` 显式挂载：

| Facade feature | 插件类型 | 配置段 | 核心能力摘要 |
|---|---|---|---|
| `security`、`security-redis` | `SecurityPlugin::new()` | `security` | 请求体上限、CORS、WS Origin 核验、无状态 CSRF、安全响应头、可信代理 IP 还原（转发头上限 2048 字节）及全局/按路径限流（支持 `with_rate_limit_key` 自定义限流键） |
| `session`、`session-redis`、`session` + `seaorm-*` | `SessionPlugin::new()` / `sql` / `backend` | `session` | 会话过期管理、签名/加密 Cookie；`session.backend` 支持 `memory`（默认）、`redis`、`database`（库内仅存会话 ID 的 SHA-256 摘要）、`cookie`（AES-256-GCM 客户端加密会话）；提供同步器令牌 CSRF（失败回 403 `csrf_token_mismatch`） |
| `auth`、`auth-session`、`auth-sqlite/postgres/mysql` | `AuthPlugin::new()` | `auth` | 可撤销令牌与会话、JWT、有界并发 Argon2、`with_sessions()` Cookie 登录与 Cedar 授权引擎 |
| `authz` | `AuthorizationPlugin` | `authorization` | 依赖 `AuthCapability`，提供按 guard 隔离的域级 RBAC、显式拒绝优先与默认拒绝（自动放行 `public` procedure 及其 REST 路由） |
| `cache`、`cache-sql`、`cache-redis` | `CachePlugin::new()` | `cache` | 发布 `Cache` 句柄（键上限 1024 字节）；`cache.backend` 选双维有界 Moka `memory`、SeaORM SQL `database`（别名 `sql`）或集群共享 `redis`（别名 `valkey`）（超限写入回 `ValueTooLarge` 并淘汰旧值） |
| `consensus` | `ConsensusPlugin::new()` | `consensus` | 复制状态机与 Raft 共识引擎（单机 `standalone` 零配置直通、多节点 `cluster` 走 Raft），内置顺序追加 WAL、快照压缩、ReadIndex 线性一致读与平滑切主 |
| `redis*`、`cluster-backends` | `RedisPlugin` | `redis` | Fred 连接池、超时与健康检查、TLS/Sentinel/副本支持（`redis.url` 为空串时静默跳过）；`cluster-backends` 展开全部 10 项 Redis 后端（`redis`、`task-redis`、`auth-redis`、`session-redis`、`cache-redis`、`security-redis`、`state-machine-redis`、`reliable-push-redis`、`batch-ingest-redis`、`mesh-iam-redis`） |
| `object-store`、`object-store-tus`、`livecell-object-store` | `ObjectStorePlugin::new()` / `with_stores` | `object_store` | 对接 S3 兼容桶或本地目录，支持多块具名盘 `disks`、镜像双写、流式分片传输、Range 下载、图片缩略图生成与 TUS 1.0 断点续传协议 |
| `http-client` | `HttpClientPlugin::new()` | `http_client` | 共享出站连接池，自动透传 `x-request-id` 与 `traceparent` 并受当前 `AppCtx::deadline()` 约束，测试期自动接入 `HttpFake` |
| `mesh`、`mesh-iam`、`mesh-iam-sql`、`mesh-iam-redis` | `MeshPlugin::new()` | `mesh` | 多 kxed 应用内外网全双工 WebSocket / `wss://` 对等互联（默认 `/_mesh/v1`，子协议 `kxed-mesh-v1`），支持同步 RPC、异步通知、全实例扇出、信用背压双向流、PSK 轮转、Nonce 防重放、私有 CA `wss://`、可选应用层 E2E AEAD 加密、来源 IP/CIDR 白名单、自适应帧压缩、多连接池化、EWMA RTT 感知负载均衡与滚动排水切流；`mesh-iam` 附加 Hub-Spoke 跨应用统一身份与 RBAC（Moka 缓存 + 推送失效），`mesh-iam-sql` 提供 SeaORM 持久化，`mesh-iam-redis` 提供 Redis/Valkey 持久化 |
| `templates`、`templates-autoreload` | `TemplatesPlugin` | `templates` | MiniJinja 模板渲染，按后缀自动开启 HTML/XML 转义并设置对应 `Content-Type`，支持自定义 HTML 错误页 |
| `openapi` | `OpenApiPlugin::new()` | `openapi` | 聚合 `Router::api` 路由与对外 procedure 生成 OpenAPI 3.1 JSON、Scalar 文档页及 `/asyncapi.json` |
| `inspect` | `InspectPlugin::new()` | `inspect` | 内存环形缓冲记录最近请求与脱敏 SQL，在独立运维端口挂载 `GET /inspect/requests` |
| `notify`、`notify-webpush`、`notify-fcm` | `NotifyPlugin::new()` | `notify` | 依赖 `SeaOrmPlugin`，统一编排站内信（支持 `.within(&txn)`）、在线推送与带租约重试的自定义通道 outbox（内置 HTTP/SMTP/Web Push VAPID/FCM HTTP v1 通道与失效退订 `ChannelOutcome::Dropped`） |
| `features` | `FeaturesPlugin::new()` | `features` | 依赖 `SeaOrmPlugin`，按「作用域覆盖 -> 全局覆盖 -> 代码放量比例」判定功能开关，后台定时热刷新 `kxed_features` |
| `settings` | `SettingsPlugin::new()` | `settings` | 依赖 `SeaOrmPlugin`，将 `#[derive(SettingsGroup)]` 结构化配置带乐观锁版本存入 `kxed_settings` 并定时热刷新 |
| `i18n` | `I18nPlugin::new()` / `I18nPlugin::with_locales(..)` | `i18n` | 加载 Fluent 多语言目录或声明式内存 bundle（`with_bundle`/`with_bundles`/`with_dir`），提供 `RequestLanguage` 自动协商与 ICU4X 本地化格式器 |
| `seaorm-postgres/mysql/sqlite`、`seaorm-migration` | `SeaOrmPlugin` | `database` | 数据库连接池、健康探针、跨节点串行迁移，以及自动带租户与软删除过滤的路由模型绑定 `Found<E>` / `FoundWithTrashed<E>` |
| `reliable-push`、`reliable-push-sql`、`reliable-push-redis` | `ReliablePushPlugin::new()` | `reliable_push` | 为 `delivery = "reliable"` 订阅流分配单调序号并按 `retention` 与 `ttl` 保留事件（支持 `memory`、`database` / `sql` 与 `redis` / `valkey` 后端，含 `resume_from > latest` 重置保护），并提供通用持久化签名 Webhook Outbox（`SignedWebhookOutbox`、`WebhookSigner`、`mask_headers`、`SqlWebhookOutboxStore`） |
| `domain-events`、`domain-events-sql`、`domain-events-mesh` | `DomainEventsPlugin::new(..)` | `domain_events` | 跨服务事务 Outbox（`kxed_domain_outbox`）、多实例租约 Relay、死信重投、Mesh 事件扇出（`_kxed.domain_event.v1`）、幂等 Inbox（`kxed_domain_inbox`）、乱序版本水位裁决（`kxed_domain_watermark`）与历史事件重放（`_kxed.domain_event.replay.v1`） |
| `state-machine`、`state-machine-redis` | `StateMachinePlugin::new()` | `state_machine` | 声明式持久化有限状态机，支持守卫、异步回调、CAS 并发控制与幂等重放（支持 `memory`、`database` 与 `redis` 后端） |
| `ledger`、`ledger-sql` | `LedgerPlugin::new()` | `ledger` | Sans-I/O 复式账本状态机、按 `group_id` 分片的攒批运行时与局内子账本（支持 `memory`、`wal` 与 `sql` 后端） |
| `search` | `SearchPlugin` | `search` | 依赖 `SeaOrmPlugin`，提供强制带 `Scope` 的全文检索回表、UTC 时间分桶分析聚合与版本化索引同步（外部搜索引擎故障不摘除主进程 `/readyz`） |
| `device-lease` | `DeviceLeasePlugin::new()` | 无（复用 `cache`） | 基于 `Cache` CAS 与 Presence 断连通知的单账号多设备排他操作权租约 |
| `draw` | 无（纯函数工具模块） | 无 | 拒绝采样无偏随机、Fisher-Yates 洗牌与 blake3 承诺揭示（commit-reveal） |
| `client-meta`、`client-meta-ip`、`client-meta-device`、`client-meta-update` | `ClientMetaPlugin::new()` | `client_meta` | 统一请求画像插件：本地 MaxMind MMDB 地理与 ASN 查询、`require_country` 门禁、User-Agent 与 `Sec-CH-UA*` Client Hints 设备/OS/浏览器/WebView/Bot 识别及共享远程校验原子热更新 |
| `livecell`、`livecell-sdui`、`livecell-fly`、`livecell-fly-seaorm` | `LivecellPlugin::new()`、`FlyAccountPlugin` | `livecell`、`fly` | 服务端驱动界面引擎、SDUI 通用组件库、Fly 多租户 CRUD 管理后台及跨节点透明转发 |
| `rpc-ts`、`rpc-java`、`rpc-php` | 无（CLI 生成器命令） | 无 | 分别注册 `./app rpc ts`、`java`、`php` 子命令，从契约描述生成强类型多端客户端 |
| `rpc-grpc` | `GrpcProceduresPlugin::new()` | 无 | 从对外 Procedure 自动构造 Protobuf 描述符并在 `POST /kxed.rpc.Kxed/{Method}` 提供 gRPC 桥接 |
| `rpc-jsonrpc` | `JsonRpcPlugin::new()` | 无 | 在 `POST /jsonrpc` 暴露 JSON-RPC 2.0 单条/批量与通知端点并复用 8 步流水线；配合 `http-client` 提供 `JsonRpcClient` 出站调用 |
| `rpc-mcp` | `McpPlugin::new()` | 无 | 将对外 `#[query]` 与 `#[mutation]` 暴露为 `POST /mcp` 上的 Streamable HTTP MCP 工具端点，支持 `.with_governance_mode()` 双元工具治理模式及 `McpPlugin::restricted(...)` 显式只读查询注册模式 |
| `rollups` | `RollupsPlugin::new()` | `rollups` | 依赖 `SeaOrmPlugin`，基于 SeaORM 强类型派生宏提供 5 分钟刻度增量预聚合、一致快照、水位线缓存、写入护栏与 `FactFeed` |
| `spreadsheet`、`spreadsheet-xlsx` | `SpreadsheetPlugin::new()` | `spreadsheet` | CSV/XLSX 流式导入导出、Zip Bomb 防护、公式注入消毒、错误回执与 SeaORM/Fly 可插拔集成 |
| `mail` | `MailPlugin::new()` | `mail` | 异步 SMTP 连接池、STARTTLS/SMTPS 强护栏、HTML 模板与对象存储附件，可配 `NotifyPlugin` 的 `SmtpChannel` |
| `batch-ingest`、`batch-ingest-redis` | `BatchIngestPlugin::new()` | `batch_ingest` | 高吞吐三触发有界攒批写入、背压、毒丸二分隔离、优雅停机排空与可选 Redis Streams 崩溃接管 |

官方插件在业务代码中均可直接 `?` 传播错误，自动保留 `CallFailure` 分类并转换为标准 `AppErr`：

- **对象存储、数据库、会话与两步登录快捷转换**：
  - `ObjectStoreError`：网络超时、存储 5xx 或磁盘满转 503 `object_store_unavailable`，读写缓冲配额耗尽转 503 `object_store_busy`（均为 `NotExecuted`）；分片合并确认超时转 504 `object_store_commit_unknown`（`Indeterminate`）；缺失转 404 `object_store_not_found`，写只读盘转 500 `object_store_write_forbidden`，镜像写失败转 500 `object_store_mirror_failed`，图片格式非法转 422 `object_store_invalid_image`，其余错误转 500 `object_store_failed`（均为 `Settled`）。
  - `sea_orm::DbErr`：建连失败转 503 `database_unavailable`，锁冲突或等待超时转 503 `database_busy`（`NotExecuted`）；执行中断连转 504 `database_connection_lost`，未归类错误转 500 `database_failed`（`Indeterminate`）；唯一键与外键冲突转 409 `database_unique_violation` / `database_foreign_key_violation`，查无记录转 404 `not_found`，后端不支持转 500 `database_backend_unsupported`（`Settled`）。
  - `SeaOrmPlugin` 自有错误：`ctx.db_of(name)` 未配置回 500 `database_connection_missing`，`#[lock_version]` 乐观锁冲突回 409 `database_version_conflict`。
  - `SessionError` 与两步登录：会话存储故障转 503 `session_unavailable`，记录超限（`record_too_large`）转 500 `session_record_too_large`，后端不支持（`unsupported`）转 500 `session_unsupported`，其余序列化损坏转 500 `session_invalid`，`session_block` 锁等待超时转 429 `session_busy`（附 `Retry-After: 1`）。两步登录 challenge 篡改、过期或安全戳已变转 401 `invalid_login_challenge`，输错超限转 429 `rate_limited`，验证码不符转 401 `invalid_two_factor`；Livecell 运行期错误经 `runtime_error_of` 转换。

其余官方插件错误枚举到 `AppErr` 的精确映射表如下：

| 错误 | 变体 | HTTP 状态 | code |
|---|---|---|---|
| `CacheError` | `Unavailable`：读或幂等写失败、命令未发出即被拒或进程内锁表已满（`NotExecuted`） | 503 | `cache_unavailable` |
| `CacheError` | `Indeterminate`：Redis 后端 `increment` 或 `insert_if_absent` 发出后断连超时，不可盲目重发（`Indeterminate`） | 504 | `cache_indeterminate` |
| `CacheError` | `LockTimeout`：`block` 在等待窗口内未拿到锁，确定未执行（`NotExecuted`） | 503 | `cache_lock_timeout` |
| `CacheError` | `ValueTooLarge`、`KeyTooLarge`、`NotACounter`、`InvalidArgument` | 413、400、409、400 | `cache_value_too_large`、`cache_key_too_large`、`cache_type_mismatch`、`cache_invalid_argument` |
| `DeviceLeaseError` | `Taken`、`Lost`、`Conflict`：操作权在别处、本机租约被顶替或抢占 CAS 冲突（均为 `Settled`） | 409 | `device_lease_taken`、`device_lease_lost`、`device_lease_conflict` |
| `DeviceLeaseError` | `Cache`：透传底层缓存的状态码与机器码 | 同 `CacheError` | 同 `CacheError` |
| `RedisError` | `Unavailable`：经 `redis_error_of` 归类的未执行连接类错误（`NotExecuted`） | 503 | `redis_unavailable` |
| `RedisError` | `Indeterminate`：命令发出后超时、断连或无法判定是否已执行（`Indeterminate`） | 504 | `redis_indeterminate` |
| `RedisError` | `Rejected`、`NotFound`（两者均为 `Settled`） | 500、404 | `redis_rejected`、`not_found` |
| `SearchError` | `Unavailable` | 503 | `search_unavailable` |
| `SearchError` | `InvalidRequest`（message 直接面向调用方说明原因） | 400 | `search_invalid_request` |
| `SearchError` | `Unsupported`、`Engine`（`Engine` 响应体固定为 `internal error`，详情只写日志） | 501、500 | `search_unsupported`、`search_failed` |
| `FeaturesError` | `Denied`：`require_feature` 判定当前请求未命中开关，返回带 code 的 404 | 404 | `feature_denied` |
| `FeaturesError` | `InvalidScope`、`OverridesExhausted`（覆盖表行数达上限） | 400、409 | `feature_invalid_scope`、`feature_overrides_exhausted` |
| `FeaturesError` | `Unavailable`：开关表所在数据库不可达（`NotExecuted`） | 503 | `feature_unavailable` |
| `FeaturesError` | `UnknownFeature`（未声明的开关名）、`Storage`、`NotRegistered` | 500 | `feature_not_registered`、`feature_failed`、`state_not_registered` |
| `IpError` | `CountryDenied`：`require_country` 判定来源国家不在白名单或查无记录 | 403 | `ip_country_denied` |
| `IpError` | `Lookup`：MMDB 记录损坏无法解码 | 500 | `ip_lookup_failed` |
| `SettingsError` | `VersionConflict`：乐观锁版本号不匹配，未写入（`Settled`） | 409 | `settings_version_conflict` |
| `SettingsError` | `TooLarge`：序列化后超出 `MAX_SETTINGS_BYTES` | 422 | `settings_too_large` |
| `SettingsError` | `Unavailable`：连接获取失败或被锁等待/死锁拒绝，未生效（`NotExecuted`） | 503 | `settings_unavailable` |
| `SettingsError` | `Indeterminate`：保存语句发出后断连，需重读核对版本后再决定是否重试 | 504 | `settings_indeterminate` |
| `SettingsError` | `Storage`（响应体固定为 `internal error`） | 500 | `settings_failed` |
| `NotifyError` | `Unavailable` | 503 | `notify_unavailable` |
| `NotifyError` | `InvalidRequest` | 400 | `notify_invalid_request` |
| `NotifyError` | `Storage`、`NotRegistered` | 500 | `notify_failed`、`state_not_registered` |
| `WebPushError` | `InvalidConfig`、`InvalidSubscription`、`InvalidRequest`、`PayloadTooLarge`、`CryptoFailed`、`Rejected` | 422、413、500、502 | `notify_invalid_config`、`notify_invalid_subscription`、`notify_invalid_request`、`notify_webpush_too_large`、`notify_webpush_failed`、`notify_webpush_rejected` |
| `WebPushError` | `RateLimited`、`Unavailable`（`NotExecuted`）、`Timeout`（`Indeterminate`） | 503、504 | `notify_webpush_rate_limited`、`notify_webpush_unavailable`、`notify_webpush_timeout` |
| `FcmError` | `InvalidConfig`、`InvalidRequest`、`Denied`、`Rejected`、`CryptoFailed` | 422、502、500 | `notify_invalid_config`、`notify_invalid_request`、`notify_fcm_denied`、`notify_fcm_rejected`、`notify_fcm_failed` |
| `FcmError` | `RateLimited`、`Unavailable`（`NotExecuted`）、`Timeout`（`Indeterminate`） | 503、504 | `notify_fcm_rate_limited`、`notify_fcm_unavailable`、`notify_fcm_timeout` |
| `TusError` | `UnsupportedVersion`、`UnsupportedMediaType`、`InvalidHeader`、`InvalidMetadata`、`UnsupportedChecksum`、`ChecksumMismatch`、`TooLarge`、`OffsetConflict`、`NotFound`、`Forbidden`、`Rejected`、`ReadOnly`、`MultipartUnsupported` | 412、415、400、460、413、409、404、403、501 | `object_store_tus_version_unsupported`、`object_store_tus_media_type_unsupported`、`object_store_invalid_tus_header`、`object_store_invalid_tus_metadata`、`object_store_tus_checksum_unsupported`、`object_store_tus_checksum_mismatch`、`object_store_tus_too_large`、`object_store_tus_offset_conflict`、`object_store_tus_not_found`、`object_store_tus_forbidden`、`object_store_tus_rejected`、`object_store_write_forbidden`、`object_store_tus_multipart_unsupported` |
| `TusError` | `Busy`、`SessionUnavailable`（`NotExecuted`）、`InvalidConfig`、`SessionFailed`、`Store`（透传） | 503、500、透传 | `object_store_tus_busy`、`object_store_tus_unavailable`、`object_store_invalid_tus_config`、`object_store_tus_failed`、透传 |
| `AuthError` | `Invalid`、`Unauthorized`、`Capacity` | 400、401、429 | `auth_invalid_request`、`unauthorized`、`auth_capacity_exceeded` |
| `AuthError` | `Unavailable` | 503 | `auth_unavailable` |
| `PasswordVerifyError` | `InputTooLong`、`HashRejected` | 400、500 | `password_too_long`、`password_hash_rejected` |
| `PasswordVerifyError` | `Busy`、`Unavailable` | 503 | `password_busy`、`password_unavailable` |
| `TotpError` | `InvalidSecret`、`Unavailable`（系统熵源不可用，`NotExecuted`） | 500、503 | `totp_invalid_secret`、`random_unavailable` |
| `AuthzError` | `Unauthenticated`、`Forbidden`、`Unavailable`、`AuthorizerNotRegistered`、`InvalidEntityUid` / `InvalidSystemCall` / `InvalidRouteAuthDecl`、`AlreadySet` / `FilterTranslation` / `Schema` / `Internal` | 401、403、503、500、400、500 | `unauthorized`、`forbidden`、`authorization_unavailable`、`auth_authorizer_not_registered`、`invalid_request`、`internal_error` |
| `CsrfError` | `Rejected`、`Unavailable` | 403、503 | `csrf_token_mismatch`、`csrf_unavailable` |
| `RateLimitError` | `Limited`：超出限流配额，附向上取整秒数 `Retry-After`（`Settled`） | 429 | `rate_limited` |
| `RateLimitError` | `Unavailable`：Redis 超时报错或本地计数表满，附 `Retry-After: 1`（`NotExecuted`，业务未执行） | 503 | `rate_limit_unavailable` |
| `LedgerError` | `ForeignGroup`、`PlacementUnavailable`、`FenceStale`、`Indeterminate`、`Shutdown` | 421、503、409、503、503 | `ledger_foreign_rejected`、`ledger_placement_unavailable`、`ledger_fence_stale`、`ledger_commit_indeterminate`、`ledger_closed` |
| `LedgerError` | `Store`：透传底层 `StoreError` 状态码与机器码（`FenceStale` / `Unavailable` / `Corrupted` / `Io` / `Conflict`） | 409、503、500、500、409 | `ledger_fence_stale`、`ledger_store_unavailable`、`ledger_store_internal`、`ledger_store_failed`、`ledger_store_conflict` |
| `ConsensusError` | `NotLeader`、`NoQuorum`、`Draining`、`NotStarted`、`Transport`、`TransferFailed`（均为 `NotExecuted`） | 503 | `consensus_not_leader`、`consensus_no_quorum`、`consensus_draining`、`consensus_not_started`、`consensus_transport_failed`、`consensus_transfer_failed` |
| `ConsensusError` | `Timeout`、`LeadershipLost`（提案在途超时或切主，均为 `Indeterminate`） | 504 | `consensus_timeout`、`consensus_leadership_lost` |
| `ConsensusError` | `Codec`、`Config`、`Storage`、`Snapshot`（均为 `Settled`） | 400、400、500、500 | `consensus_codec_failed`、`consensus_config_failed`、`consensus_storage_failed`、`consensus_snapshot_failed` |
| `BatchIngestError` | `Overloaded`、`Draining`、`DeadlineExceeded`、`BackendUnavailable`、`Closed`（均为 `NotExecuted`） | 503 | `batch_ingest_busy`、`batch_ingest_draining`、`batch_ingest_timeout`、`batch_ingest_unavailable`、`batch_ingest_closed` |
| `BatchIngestError` | `PayloadTooLarge`、`PipelineNotFound`、`PipelineTypeMismatch`、`Serialization`、`NotRegistered`（均为 `Settled`） | 413、500、500、500、500 | `batch_ingest_too_large`、`batch_ingest_not_found`、`batch_ingest_mismatch`、`encode_failed`、`state_not_registered` |
| `DeviceError` | `InvalidRules`、`DigestMismatch`、`RulesIo`、`UpdateFailed` | 422、502、500、500 | `device_invalid_rules`、`device_digest_mismatch`、`device_rules_failed`、`device_update_failed` |
| `MeshError` | `NotRegistered`、`NotStarted` / `PeerOffline` / `PeerDraining` / `Overloaded`、`AuthFailed`、`PeerNotAllowed`、`FrameTooLarge`、`Config` / `Encode`（均为 `NotExecuted`） | 500、503、401、403、413、400 | `mesh_not_registered`、`mesh_not_started`、`mesh_peer_unavailable`、`mesh_peer_draining`、`mesh_busy`、`mesh_auth_failed`、`mesh_peer_forbidden`、`mesh_frame_too_large`、`mesh_config_rejected`、`mesh_encode_failed` |
| `MeshError` | `Timeout` / `Cancelled`、`ConnectionLost`（请求已发出但结局未知，均为 `Indeterminate`） | 504、502 | `mesh_timeout`、`mesh_cancelled`、`mesh_connection_lost` |
| `MeshError` | `Remote`、`MethodNotFound`、`Decode` / `StreamClosed` / `Protocol`（均为 `Settled`） | 透传、404、502 | `mesh_remote_failed`、`mesh_method_not_found`、`mesh_decode_failed`、`mesh_stream_closed`、`mesh_protocol_failed` |
| `MailError` | `AttachmentUnavailable`、`DeadlineExceeded`、`Unavailable`、`Transient`（均为 `NotExecuted`） | 503 | `mail_attachment_unavailable`、`mail_deadline_exceeded`、`mail_unavailable` |
| `MailError` | `Timeout`、`Interrupted`（发信在途超时或中断，均为 `Indeterminate`） | 504、502 | `mail_timeout`、`mail_interrupted` |
| `MailError` | `InvalidRequest`、`AttachmentNotFound`、`AttachmentFailed`、`TemplateFailed`、`Rejected`（均为 `Settled`） | 400、404、500、500、502 | `mail_invalid_request`、`mail_attachment_not_found`、`mail_attachment_failed`、`mail_template_failed`、`mail_rejected` |
| `RollupError` | `CutoffNotPublished`、`Unavailable`、`Busy`（均为 `NotExecuted`；事实流未发布时附 `Retry-After: 60`） | 503 | `database_unavailable`、`database_busy` |
| `RollupError` | `InvalidRequest`、`NotFound`、`StaleVersion`、`UnmarkedSourceWrite`、`Storage`、`NotRegistered`（`rollups check` 漂移报 409） | 400、404、409、409、500、500 | `invalid_rollup_request`、`not_found`、`database_stale`、`database_violation`、`database_mismatch`、`database_failed`、`state_not_registered` |
| `SpreadsheetError` | `SyncLimitExceeded`、`UnsupportedFormat`、`FormatMismatch`、`ZipBomb`、`TooManyColumns`、`TooManyRows`、`ExportLimitExceeded` | 413、422、422 | `file_too_large`、`invalid_format`、`invalid_limit` |
| `SpreadsheetError` | `EmptyHeader`、`BlankHeaderColumn`、`DuplicateHeaderColumn`、`MissingRequiredHeaders`、`InvalidUtf8`、`MalformedCsv`、`WorkbookRead`、`RowMapping`、`InvalidInput` | 422 | `spreadsheet_invalid` |
| `SpreadsheetError` | `Storage`、`WorkbookWrite`、`Database`、`Task`、`Notification`、`Io` | 503、500 | `object_store_unavailable`、`encode_failed`、`database_failed`、`task_failed`、`notify_failed`、`app_error` |
| `JsonRpcClientError` | `Transport`（透传 `HttpClientError`）、`Remote`、`Serialize`、`Deserialize`、`Protocol` | 透传、502、500、502、502 | 透传、`rpc_rejected`、`app_error`、`rpc_invalid` |

`McpPlugin` 治理模式下，`execute_tools` 遇到非法调用返回 `rpc_invalid`，对未标注 `dry_run` 的接口请求演练时在对应结果项返回 `rpc_dry_run_unsupported`；受限模式下单请求超时返回 `rpc_timeout`，响应体超限返回 `rpc_too_large`。

`AuthSyncHub` 处理 Mesh 清单注册调用时，若 `manifest.app_slug` 与已认证对端 `caller.peer_slug` 不一致，返回 403 与 `mesh_manifest_peer_mismatch`。

#### 请求流水线、安全拦截与多节点分裂预检

HTTP 请求在进入业务路由前穿过固定顺序的封存流水线，探针端点走独立旁路：

```mermaid
flowchart LR
    in["HTTP 入站请求"] --> br{"路径分流"}
    br -->|"/healthz /readyz /metrics 及独立运维端口"| ops["operations / scrape 信号量（4 KiB / 5s 保护，免鉴权）"]
    br -->|"公网业务与 WebSocket 路由"| maint["Maintenance（维护期回 503 maintenance）"]
    maint --> err["ErrorPages"] --> sec["Security"] --> sess["Session"] --> auth["Authentication"] --> authz["Authorization"] --> hooks["ApplicationHooks"] --> route["Router / Handler"]
```

- **单槽位封存与上下文传递**：`ErrorPages` 到 `Authorization` 五个阶段每阶段至多注册一个提供者，ready 期封存后热路径零锁；`RequestContext` 以共享 `Arc` 贯穿全程，跨进程任务身份使用只允许在 Task/Resident 解码的 `TaskIdentity`（`identity.for_task()`）。

`SecurityPlugin` 各防线的判定合同如下（完整配置见 [`crates/plugins/docs/SECURITY.md`](../crates/plugins/docs/SECURITY.md)）：

| 安全检查条件 | 拦截响应与行为 | 计入指标 |
|---|---|---|
| 请求体超出 `security.max_body_bytes`（默认 2 MiB） | 返回 413，同步设为 axum `DefaultBodyLimit` | `kxed_security_reject_total{reason="body_limit"}` |
| 来源键超出全局或最长路径前缀分档速率 | 返回 429 附 `Retry-After`（`memory` 按单实例计，`redis` 全集群共享计数） | `{reason="rate_limit"}` |
| Redis 限流超时报错，或本地主表与网段溢出表（IPv4 `/24`、IPv6 `/48`）均满 | fail-closed 返回 503 附 `Retry-After: 1`，绝不因后端满载放行流量 | `{reason="rate_backend"}` |
| `trusted_proxy.policy` 为 `unset`（默认）或 `peer` | 取直连对端 IP 限流；若请求携带 `X-Forwarded-For` / `X-Real-IP` / `Forwarded` 则计数并每 60s 限频写 warn | `kxed_security_forwarded_header_ignore_total` |
| `trusted_proxy.policy = forwarded_headers` | 按 `cidrs` 从右向左剥离可信代理取首个外部 IP 写入 `ClientIp`；转发头总长超 2048 字节或格式非法直接回 503 | `{reason="forwarded_header"}` |
| `trusted_proxy.cidrs` 配置矛盾、格式非法或超 64 项；或公网监听未显式设 `policy` | `config check` 与启动直接失败（报错仅含下标不回显原值） | 无 |
| 非安全方法触发无状态 CSRF（`Sec-Fetch-Site` / `Origin` 跨站且不在白名单，或均缺但带 `Cookie`） | 返回 403（无 `Origin` 且不带 `Cookie` 的纯 API 请求放行） | `{reason="csrf"}` |
| WebSocket 升级缺 `Origin` 或跨源不在白名单（按 `Origin` 与 `Host` 主机端口比对） | 返回 403 | `{reason="websocket_origin"}` |
| `security.trusted_hosts` 非空且请求主机名不匹配、缺 `Host` 或带多个 `Host` 头 | 最先判定并返回 400 `http_host_denied`（配置超 64 项或格式非法在启动期拦截） | `{reason="host"}` |
| `security.trusted_proxy.origin_secret_header` 与 `origin_secret` 成对配置但入站请求缺失、多值或不匹配 | 返回 403 `http_origin_verification_failed`（常量时间比对，不消耗限流额度，自动标记敏感头） | `{reason="origin_secret"}` |

多节点部署（`N>1`）下，框架通过 `ProcessTopology` 自动拦截误用单机内存存储导致的跨进程状态分裂：

| 进程内存储面 | 启动时已在集群中 | 运行期动态加入集群 | `fabric.allow_process_local` 承认名 |
|---|---|---|---|
| Cache 内存后端 | 启动失败 | 写 warn，`kxed_cache_degraded = 1` | `cache` |
| Session 内存后端或内存 SQLite | 启动或构建失败 | 写 warn，`kxed_session_store_degraded = 1` | `session` |
| 限流器内存后端 | 启动失败 | 写 warn，`kxed_security_rate_limit_process_local_clustered = 1`（承认后仍为 1） | `rate_limit` |
| Task 存储为内存或相对路径 SQLite | `build` 阶段拒绝启动 | 写 warn，`kxed_task_storage_degraded = 1`（不摘 `/readyz`） | `task_storage` |
| Search `engine = memory` | 启动失败 | 写告警日志 | `search` |
| Auth `MemoryAuthStore` 或内存 SQLite | 启动失败 | 写 warn | `auth` |
| ObjectStore `memory()` 或本地目录 `local.root` | `build` 阶段拒绝启动 | 写 warn | `object_store` |
| ReliablePush `backend = "memory"` 或内存 SQLite | `build` 阶段拒绝启动 | 写 warn | `reliable_push` |
| Ledger `backend = "memory"` 或 `"wal"` | `build` 阶段拒绝启动 | 写 warn | `ledger` |
| Livecell `UploadHandler` 声明 `ProcessLocal` | 启动失败 | 写日志，`kxed_livecell_upload_store_degraded = 1` | 无承认名，必须改用共享存储 |

解决状态分裂只有两条路径：**切换为 Redis / 共享 SQL / S3 等集群共享后端**（推荐，各节点状态严格一致），或将上表承认名显式写入 `fabric.allow_process_local`（仅消除启动报错与告警，缓存摊薄、会话丢失与限流翻倍的物理后果不变）。

#### 统一持久化存储契约与动态表名规范

全仓 15 个 SQL 持久化模块均采用「公开 `Store Trait` + 可选默认 SQL 实现 + `<Module>Tables` 动态表名配置 + 零历史兼容单条建表迁移」架构：应用可注入自定义持久化后端（脱离默认 SQL / SeaORM 依赖），也可在启用默认 SQL 实现时通过插件 builder `.with_table_prefix(prefix)` 或 `.with_tables(tables)` 自定义物理表名；共享表名与索引名校验由 `kxed_core::database` 统一提供（`MAX_TABLE_NAME_LEN = 63`、标识符正则 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`、同组件表名 ASCII 大小写不敏感去重校验、派生索引名严格不超长，失败返回 `TableNameError` 或模块级 `*TablesError`）：

| 模块 | Store Trait | 默认 SQL 实现 | 动态表名配置 | 插件/入口配置方式 |
| --- | --- | --- | --- | --- |
| `task` | `TaskStore`（`CronStore` + `GraphStore` + `DeadLetterStore`） | `SqlTaskStore` | `TaskTables` | `.with_table_prefix` / `.with_tables` |
| `ledger` | `LedgerStore` | `SqlLedgerStore` | `LedgerTables` | `LedgerPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `session` | `SessionBackend` | `SqlSessionStore` | `SessionTables` | `SessionPlugin::backend` / `.with_table_prefix` / `.with_tables` |
| `state_machine` | `StateMachineStore` | `SqlStateMachineStore` | `StateMachineTables` | `StateMachinePlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `domain_events` | `DomainEventStore` | `SqlDomainEventStore` | `DomainEventTables` | `DomainEventsPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `auth`（有状态会话与 Cedar 授权） | `AuthStore`、`EntityStore` | `SqlAuthStore`、`SqlEntityStore` | `AuthTables`、`AuthzTables` | `AuthPlugin::with_store` / `.with_table_prefix` / `.with_tables` / `.with_authz_tables` |
| `auth::oauth` | `OAuthIdentityStore` | `SqlOAuthIdentityStore` | `OAuthTables` | `AuthPlugin::with_oauth_store` / `.with_oauth_table_prefix` / `.with_oauth_tables` |
| `reliable_push` | `ReliablePush` | `SqlPush` | `ReliablePushTables` | `ReliablePushPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `webhook` | `WebhookOutboxStore` | `SqlWebhookOutboxStore` | `WebhookTables` | `WebhookPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `seaorm::audit` | `AuditLogStore` | `SqlAuditLogStore` | `AuditTables` | `AppState` / `FlyDatabaseAccountPlugin` / `SqlAuthzAuditSink` 注入自定义 `AuditLogStore` 或 `AuditTables` |
| `settings & flags` | `SettingsStore`、`FeatureFlagStore` | `SqlSettingsStore`、`SqlFeatureFlagStore` | `SettingsTables` | `SettingsPlugin::with_settings_store` / `.with_feature_store` / `.with_table_prefix` / `.with_tables` |
| `notify` | `NotifyStoreBackend` | `SqlNotifyStore` | `NotifyTables` | `NotifyPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `cache` | `CacheBackend` | `SqlCacheStore`（别名 `SqlCacheBackend`） | `CacheTables` | `CachePlugin::with_backend` / `.with_table_prefix` / `.with_tables` |
| `rollups` | `RollupLedgerStore` | `RollupStore` | `RollupTables` | `RollupsPlugin::with_store` / `.with_table_prefix` / `.with_tables` |
| `search::sync` | `SearchSyncStore` | `SqlSearchSyncStore` | `SearchSyncTables` | `SearchPlugin::with_sync_store` / `.with_sync_table_prefix` / `.with_sync_tables` |
| `i18n::db` | `TranslationStore` | `SqlTranslationStore` | `I18nTables` | `I18nPlugin::with_translation_store` / `.with_table_prefix` / `.with_tables` |

所有模块建表迁移统一收敛为单条干净建表语句（不保留历史补列、删旧索引或数据库方言兼容补丁）；默认表名保持向后一致，启用自定义前缀或逐表覆写时，索引名与触发器名同步随物理表名派生以支持同库多租户或多实例隔离。

#### 测试套件（`testing` feature）

开启 `testing` feature 后，门面公开插件级 `PluginHarness`、恶意跳转测试集 `HOSTILE_RETURN_PATHS` 与全栈 `TestApp`：

- **零外部干扰隔离配置**：`TestApp::start(app)` 默认使用 `kxed::testing::config()`（全部端口绑 `127.0.0.1:0`，隔离本地配置文件与环境变量，无库时 Task 用内存 SQLite）；需复用配置目录时用 `ephemeral(loader)`。
- **HTTP 客户端与链式断言**：支持 `get`/`post`/`put`/`patch`/`delete` 及 `*_json`，提供匿名 `client()`、自动签发真实令牌的 `acting_as*` 与自动维护 Cookie 和同源 `Origin` 的 `session_client()`。`TestResponse` 内置 `assert_status`、`assert_json`、`assert_json_path`、`assert_error_code`、`assert_header`、`assert_see`、`assert_dont_see` 与 `assert_redirect`。
- **异步副作用核验与逻辑时钟 `TestClock`**：内置 `submissions::<T>()`、`drain_tasks()`、`perform(task)`、`broadcasts::<E>(topic)`、`pushes::<E>(uid)`、`wait_until` 以及统一的 `assert_submitted*` / `assert_emitted*` / `assert_broadcast*` / `assert_pushed*` 断言族。`app.clock()` 控制签名、身份、数据库会话、进程内限流与延迟 Task 到期时刻（租约与外部 Redis TTL 仍走物理时间，持久 Cron 调 `sync_cron_clock()` 同步游标）。
- `FlyAccounts` 和 `FlyAdmin` 返回带状态码的 `AppErr`。`admin_of(&viewer).await?` 校验身份和凭据范围，并绑定审计操作者。应用须在写入前检查业务权限。命令与种子脚本可通过 `admin()?` 获取不绑定登录者的管理接口。

---

## 4. 入站执行模型

普通入站流量遵循「落在哪台进程，就在哪台进程执行」的直通原则，框架绝不在后台悄悄把普通 HTTP 请求或长连接代理改写为跨节点远程调用：

```mermaid
flowchart LR
    client["客户端"] --> proxy["反向代理 / 负载均衡"] --> process["kxed 进程"] --> handler["本机 Handler"] --> response["直接写回响应"]
    handler --> work["按需发起 Task / dispatch / Event / Resident"]
    handler --> push["按需调用 push / broadcast"]
```

- **连接与数据报本地归属**：HTTP 请求在收包进程直接生成响应；WebSocket 与业务 TCP 连接终生固定在接受握手的进程（节点退出由客户端重连）；单个 UDP 数据报仅在收包进程触发一次 handler。未调用 `App::tcp` 或 `App::udp` 登记的名字不会绑定端口。
- **强制要求 `panic = "unwind"`**：所有协议与后台 handler 的故障隔离均建立在 `catch_unwind` 之上（HTTP panic 回 500、计 `kxed_handler_panic_total` 并上报脱敏 `ErrorOrigin::Panic`，当前连接继续服务）。严禁在 Cargo profile 设置 `panic = "abort"`，否则单次 panic 会直接击穿整个进程（以此编译的二进制启动时会打印 `kxed::runtime` warn）。

### 4.1 procedure：query、mutation 与 subscription

`#[query]`、`#[mutation]` 与 `#[subscription]` 统称 procedure：用一份后端函数声明同时服务进程内调用、浏览器 `/_rpc`、REST 路径、Livecell 页面、Tauri 桌面 IPC、gRPC 与 MCP：

- **防旁路单元类型封装**：过程宏将原 `async fn` 转换为同名单元结构体，函数体封闭在私有常量块内，杜绝业务代码绕过鉴权与校验流水线直接裸调函数（注意避免局部变量或闭包参数与 procedure 重名，见 [procedure 教程](guide/02-procedures.md#同名的局部变量与参数)）。
- **复用标准派生宏**：输入要求 `Serialize + DeserializeOwned + Validate + ToSchema`（中文字符长度校验需写 `#[garde(length(chars, ..))]`），输出与流元素要求 `Serialize + DeserializeOwned + ToSchema`，返回 `Result<O, AppErr>`（流式返回 `Result<Streamed<T>, AppErr>`）。

无论从哪个传输适配器进入，每次调用都严格按以下 8 步走同一条 `execute` 流水线，前序任一步失败都不会执行函数体：

```mermaid
flowchart LR
    s1["1. 解析身份 (401/503)"] --> s2["2. 暴露检查 (404)"] --> s3["3. role / permission (403)"] --> s4["4. recent_auth / rate_limit (403/429)"]
    s4 --> s5["5. input 与 UploadRef 校验 (422/403)"] --> s6["6. Found 记录绑定 (404)"] --> s7["7. Policy can 授权 (403/404)"] --> s8["8. 目标位置执行函数体"]
```

1. **解析身份**：进程内调用沿用 `ctx` 身份；对外入口取认证层身份；Livecell 与 Tauri 携带待核验凭据向认证存储实时核对（失效回 401，存储故障回 503）。
2. **暴露面隔离**：外部客户端（`Remote` / `Local`）只能调非 `internal` 接口，系统身份（`ctx.system()`）只能调 `internal` 接口，进程内 `ctx.call`（`InProcess`）可调全部；越界访问与未知名字返回完全一致的 404。
3. **角色与权限**：一次性拉取授权集合逐组核验，不满足返回 403。
4. **近期密码确认与入口限流**：仅在最外层对外入口执行一次（嵌套 `ctx.call` 不重复扣配额），排在角色权限之后以防未授权请求消耗正常限流池。
5. **输入结构与上传令牌校验**：执行 `garde` 规则（失败回 422 `violations`），并经 `UploadService` 校验 `UploadRef` 归属当前调用者（不符回 403 `rpc_invalid_upload`，未装服务回 500 `rpc_upload_verifier_not_registered`）。
6. **模型记录绑定**：`Found<E>` 按输入 `id` 查询实体（自动附带多租户与软删除过滤），不存在返回 404。
7. **对象级 Policy `can` 判定**：`Decision::NotFound` 直接回 404；`Decision::Deny` 时先复核同一记录的 `view` 权限，连 `view` 都无权时同样伪装为逐字节一致的 404，防止攻击者根据 403/404 枚举业务主键。
8. **执行函数体**：按位置属性分派到本机或目标节点运行。

宏属性完整对照表如下（同属性写列表为「或」，写多次及跨属性为「且」；用了 `Found<E>` 必须配 `can`，否则编译报错）：

| 声明属性 | 语义与适用范围 | 拦截响应或启动检查 |
|---|---|---|
| 缺省（不写访问属性） | 要求已登录身份 | 未登录回 401 |
| `public` | 允许匿名调用（与 `role`、`permission`、`can`、`recent_auth` 及执行位置属性互斥） | 无 |
| `role = "admin"` / `["admin", "ops"]` | 具备任一指定角色 | 403 |
| `permission = "order.view"` | 具备任一指定权限（支持通配符） | 403 |
| `can = "update"` | 对 `Found<E>` 绑定的记录执行对象级 Policy 校验 | 403 或防枚举 404 |
| `rate_limit = QUOTA` | 按认证主体（匿名按客户端 IP）执行入口限流，额度写入 `_describe` | 429 |
| `recent_auth = "15m"` | 要求在有效期内完成过密码确认（HTTP 读 `X-Password-Confirmation` 头；未装 `AuthPlugin` 启动失败） | 403 `auth_password_confirmation_required` |
| `idempotent` | 标注 mutation 可安全重发（query 与 subscription 恒为 `true`）；UDP 等不可靠传输仅放行幂等调用 | 无 |
| `errors = [ORDER_PAID, ..]` | 声明可能抛出的业务错误码（`error_code!` 定义），同步写入描述文档与 OpenAPI | 无 |
| `delivery = "ordered" \| "lossy" \| "reliable"` | 仅用于流：默认有序背压 `ordered`；允许丢帧 `lossy`（唯一支持 UDP 的流）；断线按序号补发 `reliable` | 传输不支持时回 400 `procedure_not_supported_on_transport` |
| `topic = "order.{id}"`（可配 `emits = E`） | 仅用于 subscription：绑定含单个 `{field}` 占位的推送主题，发布端调 `ctx.publish::<E>(key, event)` | 同一事件被多个订阅抢用时启动失败 |
| `internal` | 仅允许进程内 `ctx.call` 或后台 `ctx.system().call` 调用 | 对外入口统一回 404 |
| `get` / `post` / `put` / `patch` / `delete = "/..."` | 在 `/_rpc/{name}` 之外额外挂载标准 REST 路由（可配 `status = 201` 等 2xx 状态码，`204` 要求返回 `()`） | 方法不匹配编译报错，路由冲突启动失败 |
| `name = "orders.create"` | 显式指定对外与跨进程名称 | 重名在启动期报错 |

传输层通过 `procedure::Session::open(ctx, origin, credential, capabilities)` 对接流水线，内置 `HTTP`、`TAURI`、`LIVECELL`、`WS`、`TCP`、`UDP` 六档传输能力矩阵，不满足调用要求时统一返回 400 `procedure_not_supported_on_transport`。进程内直接调 `ctx.call` 的标准写法如下：

```rust,no_run
use kxed::plugins::seaorm::{AppCtxList, Found, ListSpec};
use kxed::prelude::*;

mod note {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};
    use kxed::plugins::seaorm::RouteBinding;
    use kxed::prelude::{utoipa, ToSchema};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize, serde::Deserialize, ToSchema)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    impl RouteBinding for Entity {}
}

const NOTE_LIST: ListSpec = ListSpec::new().sort(&["id", "title"]).search(&["title"]);

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
pub struct Rename {
    #[garde(length(chars, min = 1, max = 64))]
    pub title: String,
}

/// 进程内调用：沿用调用方身份，对方的 permission、`can` 与校验照常执行，不扣限流。
#[mutation(permission = "note.write", can = "update")]
async fn rename_note(
    ctx: &AppCtx,
    note: Found<note::Entity>,
    input: Rename,
) -> Result<String, AppErr> {
    Ok(input.title)
}

#[query(permission = "note.view")]
async fn notes(ctx: &AppCtx, input: ListInput) -> Result<Collection<note::Model>, AppErr> {
    ctx.list::<note::Entity>(&input, &NOTE_LIST).await
}
```

调用参数约定：仅含 `Found<E>` 时传 `Id<K>`，同时含输入结构体时传 `WithId::new(id, input)`（JSON 线上平铺为同一对象），无参传 `()`。在后台 Task/Cron/Event 中调用 `internal` 接口写 `ctx.system().call(..)`（多租户实体链式加 `.for_tenant(tenant)`，缺失回 403 `tenant_required`；代特定用户执行写 `.on_behalf_of(&identity)`）。

#### 执行位置

非流式 query 与 mutation 可通过宏属性指定跨进程执行位置（与 `public` 及 `Streamed<T>` 互斥，query 禁写 `task`）：

| 位置属性 | 实际执行节点 | 调用方拿到的返回值 |
|---|---|---|
| 缺省 | 收到请求的当前进程 | 业务结果值 `O` |
| `dispatch` | 集群内负载最低的有资格执行节点（wire 名 `procedure.<name>`） | 业务结果值（query 对未知错误最多重发 3 次，mutation 不自动重发） |
| `task` / `task(queue = "..", ..)` | 持久队列 Task worker（任务名 `procedure.<name>`） | 签名令牌 `TaskRef<R>`（JSON 为 `{"task": "<签名串>"}`） |
| `resident(Room, key = "room")` | 承载 `<租户或 guard>:<input.room>` 的唯一 Resident 节点 | 业务结果值（函数签名为 `(ctx, state: &mut Room, input)`） |

跨进程委托的安全重检规则：接收节点先完成全套入口校验，随后将发起人 `TaskIdentity` 与凭据有效期封入载荷；实际执行节点在跑函数体前**重新核验**发起人的角色、权限、`Found` 与 `can`（排队期间被封禁或撤权的账号在执行刻立即拦截，超过凭据有效期返回 401 `authentication_stale`）。`task` 位置返回的 `TaskRef` 需要配置 `app.key` 签名，配套内建 `task.status` 与 `task.cancel` 接口（越权、伪造或不存在统一返回防枚举 404）。

### 4.2 对外传输 `/_rpc`

存在对外 procedure 时，内置 `ProcedurePlugin`（API 版本由 `App::api_version(n)` 指定，默认 `1`）自动挂载以下 HTTP 与 WebSocket 端点：

| 挂载端点 | 协议行为与载荷格式 |
|---|---|
| `POST /_rpc/{name}` | 接收 `application/json` 请求体，成功返回 200 JSON 结果（`()` 返回 `null`），失败返回标准 `AppErr` 状态码与 JSON |
| `<METHOD> <path>`（REST 投影） | 声明了 HTTP 方法路径时同步挂载：`GET` / 无体 `DELETE` 解析查询串并与路径参数合并，其余方法合并 JSON 体与路径参数（路径参数优先） |
| `GET /_rpc/_describe` | 登录可见的完整契约元数据（含规范化 schema、幂等性、限流额度、错误码字典与 `api_version`，隐藏内部 `role` / `permission` / `can` 策略名） |
| `GET /_rpc/_client.js` | 同版本内嵌浏览器客户端脚本 `$kxed.rpc` |
| `GET /_rpc/ws` | 单连接多路复用通道：按客户端 `corr` 并发承载 `call`、`cancel`、`auth` 上行帧与 `item`、`error`、`done` 下行帧（支持子协议或首帧 Bearer 认证） |

流式响应、可靠续订与传输层拦截细则如下：

- **SSE 与 `reliable` 断点续订**：HTTP 上的流式 procedure 返回 `text/event-stream`（附 `X-Kxed-Kind` 响应头，准入失败仍回普通 JSON）。声明 `delivery = "reliable"` 时每帧附单调 `seq`（SSE 同步写 `id:`），重连携带 `resume_from` / `Last-Event-ID` 即可由 `ReliablePushPlugin` 先补发缺失帧再无缝接实时流；落后超出保留上限时以 503 `topic_lagged` 结束通知客户端重拉全量快照。
- **三类流的推进、取消与权限复查**：统一经容量 16（`STREAM_BUFFER`）的有界通道推进。客户端断开时，流式 query 与 subscription 立即停止，流式 mutation 在两次 `yield` 之间的元素边界安全停止。连接存活期间 `GuardedStream` 每秒复查身份（失效回 401 `authentication_expired`，存储连败 3 次回 503 `authentication_unavailable`，停机回 503 `unavailable`），流式 query 与 subscription 另每 15 秒（`AUTHZ_RECHECK_EVERY`）合并复查角色权限与记录可见性（撤权回 403 `forbidden` 或 404 `not_found`）。
- **传输层前置拒绝码**：

| 违规情形 | 状态码 | 机器码 `code` |
|---|---|---|
| Cookie 会话写请求跨站且 `Origin` 不在 CORS 白名单（跨源 SPA 请用 Bearer 令牌） | 403 | `rpc_cross_site_denied` |
| Cookie 请求漏传 `Content-Type`，或请求的 `Content-Type` 不是 `application/json` | 415 | `unsupported_media_type` |
| `Idempotency-Key` 为空或含不可见非 ASCII 字符 | 400 | `task_invalid_idempotency_key` |
| 可靠 SSE 订阅的 `Last-Event-ID` 不是有效的非负整数序号 | 400 | `invalid_last_event_id` |
| 客户端显式版本低于服务端 `rpc.min_api_version` | 426 | `rpc_upgrade_required` |
| `/_rpc/ws` 上行帧类型未知或 JSON 结构损坏 | 400 | `rpc_invalid_frame` |

最低版本检查读取请求头 `X-Kxed-Api` 或 WebSocket、TCP 调用帧的 `api_version`。JSON-RPC 使用错误码 `-32026`，gRPC 使用 `FAILED_PRECONDITION`，MCP 工具调用返回 HTTP 426。未提供版本的客户端保持兼容。

- **直传签发、CLI 诊断与客户端代码生成**：内建 `upload.begin` 对超 `livecell.uploads.direct_max_bytes` 回 400 `rpc_upload_rejected`、后端不支持预签名回 501 `rpc_upload_unsupported`。命令行提供 `./app rpc describe`、`rpc list`、`rpc plan` 与生成强类型前端 SDK 的 `./app rpc ts`（feature `rpc-ts`）；启动期自动对可能丢失 JS `number` 精度的无界 `int64` 字段打印 warn，并拦截同名异构的 schema 类型冲突。

### 4.3 放置：本机执行与转发远程

桌面混合应用或边缘节点可通过配置将部分 procedure 留在本机执行、其余透明转发至远端服务端：

```toml
[rpc]
remote = "https://api.example.com"   # 不写表示纯本机运行
local  = ["fs.", "device."]          # 配了 remote 时仍留在本机执行的名字前缀
```

分流与冲突预检规则（需开启 `procedure-client` feature）如下：

- **统一路由表**：命中 `rpc.local` 前缀及标有 `internal` 的接口在本机执行，其余由 `RpcRouter` 附带自身保管的 Bearer 令牌与 `X-Kxed-Api` 转发至远端（不采信本地 WebView Cookie），`ctx.call`、`/_rpc` 与 Tauri IPC 共用同一路由判定。
- **配置与运行期异常表**：

| 异常情形 | 框架处置结果 |
|---|---|
| 只配 `rpc.local` 未配 `rpc.remote`，或远端地址非 `http(s)://` | 配置错误，`config check` 与启动均直接拦截 |
| 某条 `rpc.local` 前缀未命中任何已注册对外 procedure | 启动与 `./app rpc plan` 失败，错误消息以 `rpc_placement_conflict:` 开头并列出悬空前缀 |
| 配了 `rpc.remote` 却未编译 `procedure-client` feature | 启动失败 |
| 桌面端首次登录后核对远端 `_describe` 发现本机前缀与远端重名，或某名字两边都无 | 登录失败，返回 500 `rpc_placement_conflict` |
| 远端网络不可达 | 立即返回 503 `unavailable`（`reason = "offline"`），不离线排队、不自动重发 mutation |
| 远端返回结构与本机声明的输出类型不兼容 | 返回 502 `rpc_remote_mismatch` |

---

## 5. HTTP 和 WebSocket

### 5.1 HTTP

HTTP 路由层基于 axum 构建，在保留完整组合灵活性的同时补齐结构化校验与安全边界：

- **路由与分组方法**：`Router` 提供 `route`、`get`/`post`/`put`/`patch`/`delete`/`any`、`group`、`layer`、`ws`、`ws_with_protocols`、`fallback` 及与原生 axum 互转的 `from_axum`、`into_axum`、`map_axum`、`merge_axum`、`nest_axum`。
- **`layer` 作用域规则**：无论写在顶层、分组还是单条 `MethodRoute` 上，`layer` 都包裹该范围的全部 HTTP 路由（外层先执行、同层按书写顺序执行，统一按 `route_layer` 生效，未匹配路径与 `fallback` 不经过它）。写了 `layer` 的同一层禁止混放 WebSocket 路由，也禁止在无 HTTP 路由的空层写 `layer`（需全局中间件与 WS 共存时，将 HTTP 路由与 `layer` 放进 `group("", ..)`）。
- **提取器与状态注入**：prelude 导出的 `Json`、`Form`、`Query`、`Path` 等提取器在解析失败时统一返回带机器码的 JSON（而非 axum 默认的纯文本报错）；`AppCtx` 必须写在消费请求体的提取器之前，业务单例统一用 `App::provide` 注入、`ctx.require_state::<T>()?` 读取。

#### 业务上下文

全框架各执行面的上下文均实现 `AsRef<AppCtx>`，引入 `kxed::prelude::*` 后共享一致的读写与出站调用体验：

| 上下文类型 | 出现位置 | 是否携带请求身份 |
|---|---|---|
| `AppCtx` | HTTP 提取器、`#[on]` 与 `#[dispatch]` 首参 | HTTP 请求内携带当前 `RequestContext`；事件与 dispatch 内无请求身份 |
| `Ws`（及 `Socket` 的 `Conn` / `EventCx`） | WebSocket 处理函数参数 | 继承握手请求身份；调 `require_identity().await` 等鉴权方法时自动按周期复查凭据有效性 |
| `Tcp`、`Udp` | 业务 TCP / UDP 处理函数参数 | 无内置身份，由业务自定义协议握手建立并 `bind(uid)` |
| `ResidentCtx` | Resident 的 `activate`、`handle`、`tick`、`deactivate` 参数 | 无请求身份 |
| `TaskCtx`、`MapCtx`、`ReduceCtx` | Task 处理函数与 `#[on(E, durable)]` 首参 | 无请求身份（审计操作者随持久记录自动传递） |
| `Running` | `App::start()` 返回值 | 无请求身份 |

- **读取依赖的两种姿势**：必填依赖调 `ctx.require_state::<T>()?`（未注册时返回 500 `state_not_registered`，响应固定为 `internal error`，日志打印缺失类型与代码行号）；可选依赖调 `ctx.state::<T>()` 返回 `Option<Arc<T>>`。各上下文刻意不实现 `Deref<Target = AppCtx>`，使无请求上下文在编译期就无法误调仅限 HTTP 的固有方法。

#### AppErr 与错误响应

`AppErr` 是全框架统一的业务与协议错误载体，在线上固定序列化为 `application/json` 的 `ErrorBody`：

| 触发条件 | JSON 响应体结构 | 自动附加响应头 |
|---|---|---|
| 任意 `AppErr` | `{"error": code, "message": .., "status": .., "fields": {..}, "violations": [..], "details": {..}, "retry_after": 秒, "failure": {"class": .., "executed": ..}}`（空集合与缺省项自动省略，未设 code 默认为 `app_error`） | 无 |
| 调过 `with_retry_after(d)` | 同上 | `Retry-After`（按秒向上取整，最小 `1`） |
| 未设 `with_retry_after` 且状态码为 `503` | 同上 | `Retry-After: 1` |
| 状态码为 `401` | 同上 | `WWW-Authenticate: Bearer realm="kxed"` |

- **内部详情脱敏**：`AppErr::internal(detail)` 以及由 `String`、`&str`、`io::Error`、`ConfigError` 经 `?` 转入的 500 错误，对外响应 message 固定为 `"internal error"`，真实原因仅以每调用点每 10 秒一条的限频写进服务端 `error` 日志。
- **静态错误码登记 `error_code!`**：如 `error_code!(pub ORDER_PAID = "order_paid", 409, "order is already paid")`，可用 `ORDER_PAID.err(msg)` 构造 `AppErr` 并挂入 `#[mutation(errors = [ORDER_PAID])]` 生成强类型前端错误分支。

认证、授权与多租户相关的全部框架拒绝码汇总如下：

| 拦截场景 | HTTP 状态 | 机器码 `code` | 触发位置 |
|---|---|---|---|
| 缺少目标 guard 的有效登录身份（含过期或已撤销） | 401 | `unauthorized` | `Authenticated<G>`、`ctx.require_identity*`、`AuthPlugin` / `AuthorizationPlugin` 及 WS 周期复查 |
| 已登录但角色、权限或对象 Policy 拒绝访问 | 403 | `forbidden` | `require_role`、`require_permission`、`AuthorizationPlugin`、`ctx.authorize` 返回 `Deny` |
| 对象 Policy 返回 `Decision::NotFound`（与查无记录逐字节相同） | 404 | `not_found` | `ctx.authorize`、`ctx.authorize_as` |
| 认证存储连接超时或故障导致无法核验身份 | 503 | `authentication_unavailable` | 各认证入口与 `IdempotencyKeyHeader` |
| 跨进程委托的 procedure 排队到执行时已超过原凭据有效期（`Settled`） | 401 | `authentication_stale` | 执行节点的 procedure 准入 |
| 角色权限查询数据源故障或超时 | 503 | `authorization_unavailable` | `ctx.grants*`、`AuthorizationPlugin`、`Decision::Unavailable` |
| `GuardAccess` 返回了格式非法的角色或权限名（`Settled`） | 500 | `authorization_invalid_grants` | `ctx.grants*`、`AuthorizationPlugin` |
| 调用 `ctx.authorize` 但目标资源类型未调 `App::policy` 登记策略 | 500 | `policy_not_registered` | `ctx.authorize*`、`ctx.can*`、`ctx.inspect*` |
| 请求绕过框架流水线导致缺少 `RequestContext` 或连接地址 | 503 | `request_context_unavailable` | `AppCtx`、`Authenticated<G>`、`ClientIp`、`PeerAddr` |
| 自定义 `Guard::NAME` 违反命名规则 / 重复注入身份 | 500 | `authentication_invalid_guard` / `authentication_internal` | `Authenticated<G>` / `RequestContext::set_identity*` |
| 当前身份无租户归属 / URL 路径租户参数与身份租户不匹配 | 403 | `tenant_required` / `tenant_mismatch` | `CurrentTenant`、`tenant_route`、`kxed::tenant` 读写接口 |
| `tenant_route` 指定的参数名不在路由模板中 | 500 | `tenant_invalid_route` | `tenant_route` |
| 构造 `Identity`、`TenantId` 或审计 `Actor` 传入空值或超长值 | 400 | `invalid_identity` / `invalid_actor` | `Identity::new`、`TenantId::trusted`、`Actor::new`（服务端脏数据请改调 `.map_err(AppErr::invariant)?` 转 500） |
| 请求路径无法规范化，或同时携带冲突的多份认证凭据 | 400 | `invalid_request_path`、`auth_credentials_conflict` | `AuthPlugin` / `AuthorizationPlugin` 中间件 |

框架内置 HTTP 提取器解析或校验失败时的响应对照表如下：

| 提取失败情形 | HTTP 状态 | 机器码 `code` |
|---|---|---|
| `Json<T>` 或 `Form<T>` 请求缺少对应的 `Content-Type` 头 | 415 | `unsupported_media_type` |
| JSON、表单、查询串或单路径参数反序列化失败 | 400 | `invalid_json`、`invalid_form`、`invalid_query`、`invalid_path` |
| 路由模板参数个数与 `Path<T>` 不匹配，或多参数路由上 `Found<E>` 未指明 `PARAM` | 500 | `invalid_path`（响应体固定为 `internal error`） |
| `Multipart` 缺少 boundary 或块格式损坏 | 400 | `invalid_multipart` |
| 读取请求体超出体积上限 / 客户端中途断连 | 413 / 400 | `invalid_body` |
| `PageQuery` 或 `CursorQuery` 页码越界、重复传参或游标损坏（附 `parameter`） | 400 | `invalid_page` |
| `Multipart::next_part` 单文件超限 / 字段总数超限 | 413 | `file_too_large` / `too_many_fields` |
| 上传文件头魔数不在白名单，或 `Valid<..>` 字段违反 `garde` 规则 | 422 | `validation_failed`（附 `fields` 与结构化 `violations`） |

#### 框架错误到 AppErr 的映射

底层有界投递拒绝 `Reject` 转为 `AppErr` 的映射表如下：

| `Reject` 变体 | HTTP 状态 | 机器码 `code` | 固定响应 `message` |
|---|---|---|---|
| `Busy` | 503（附 `Retry-After: 1`） | `busy` | `delivery capacity is exhausted` |
| `Closed` | 503（附 `Retry-After: 1`） | `closed` | `delivery path is closed` |
| `PeerDead` | 503（附 `Retry-After: 1`） | `peer_dead` | `target process is unavailable` |
| `NoRoute` | 404 | `no_route` | `no delivery route to the target` |
| `TooLarge` | 413 | `too_large` | `payload exceeds the delivery size limit` |
| `Encode` | 500 | `encode_failed` | `payload could not be encoded` |

`#[dispatch]` 框架层错误 `DispatchError` 的转换与重试分类如下：

| `DispatchError` 变体 | 触发场景 | HTTP 状态 | 机器码 `code` | `FailureClass` |
|---|---|---|---|---|
| `Unavailable` | 目标繁忙、关闭、断连或滚动升级对端暂不认识函数名且候选用尽 | 503 | `dispatch_unavailable` | `NotExecuted` |
| `NoExecutor` | 当前集群无任何开启任务执行门控的节点 | 503 | `dispatch_no_executor` | `NotExecuted` |
| `TooLarge` | 参数信封超过 64 KiB 单帧上限 | 413 | `dispatch_too_large` | `Settled` |
| `Encode` / `Decode` | 调用侧参数编码失败 / 执行侧参数解码失败 | 500 | `dispatch_encode_failed` / `dispatch_decode_failed` | `Settled` |
| `NotRegistered` | 本机未注册该函数（装配缺陷） | 500 | `dispatch_not_registered` | `Settled` |
| `Timeout` | 超过 `dispatch.timeout` 统一期限 | 504 | `dispatch_timeout` | `Indeterminate` |
| `Interrupted` | 请求发出后底层连接断开 | 502 | `dispatch_interrupted` | `Indeterminate` |
| `ReplyUndeliverable` / `ReplyUndecodable` | 应答超 64 KiB 上限 / 两端应答类型不兼容无法解码 | 502 | `dispatch_reply_undeliverable` / `dispatch_reply_undecodable` | `Indeterminate` |
| `ReplyEncode` / `Panic` / `Failed` | 应答序列化报错 / 执行函数 panic / 其他运行异常 | 500 | `dispatch_reply_encode_failed` / `dispatch_panic` / `dispatch_failed` | `Indeterminate` |

副作用保护与 `AppErr` 自带分类规则：

- **提交副作用后禁返 503（`.after_side_effect()`）**：若 handler 已经完成写库或扣款，后续附带动作（如发通知遇 `Reject::Busy`）切勿直接 `?` 透传出 503，否则上游会误判为「完全未执行」而重复发起请求。在该调用后链式加上 `.after_side_effect()?`，即可把 `NotExecuted` 的 503 自动降级为 500 `Indeterminate` 并剥离 `Retry-After`。
- **内部构造器分类**：`AppErr::wiring(detail)` 表示缺插件、缺密钥或不支持的 SQL 回读（如 MySQL 带冲突处理的 `exec_with_returning` 报 `database_backend_unsupported`），固定为未执行的 500 `Settled`；`AppErr::invariant(detail)` 表示库内脏数据违背不变量，固定为可能已执行的 500 `Settled`。
- **事件发布错误 `EmitError`**：`DurableStorageRequired` 与 `TransactionUnsupported` 转为 500 `event_durable_storage_required` / `event_transaction_unsupported`（`Settled`）；部分持久订阅接纳失败 `PartiallyAdmitted` 转为 504 `event_partially_admitted`（`Indeterminate`）。

#### HTTP 请求准入

所有入站 HTTP 请求在最外层通过三组无等待信号量（`try_acquire`）同步准入，满载直接返回无 `x-request-id` 的 503，绝不在进程内积压无界等待队列：

| 信号量通道 | 并发上限 | 保护范围 | 满载行为 |
|---|---|---|---|
| `request` | `server.http.max_in_flight`（默认 `4096`，上限 `65536`） | 全部公网业务 HTTP 请求与 WebSocket 握手请求（permit 随响应体流彻底释放才归还） | 立即返回 503 |
| `operations` | 固定 `64` | `/healthz`、`/readyz`、`/metrics` 及独立运维端口全部请求（停机 drain 期间保持放行） | 立即返回 503 |
| `scrape` | 固定 `48`（与 `operations` 原子同取） | `/metrics`、`/stat`、`/inspect/requests` 等非探针运维请求，确保始终为存活/就绪探针保底留出 16 个槽位 | 立即返回 503 |

#### 运维端口与公网暴露检查

生产环境安全暴露规则如下：

- **独立运维端口 `server.management.bind`**：配置后三个探针路径移至该端口（`server.public.enabled = true` 时同步从业务端口摘除），插件经 `ManagementRoutes` 挂载的调试端点（如 `/inspect/requests`）也仅在该端口暴露。
- **非回环公网监听四项强制预检**：当公网 HTTP 或 WebSocket 端口绑定在回环地址之外（含 `0.0.0.0` 与 `[::]`）时，启动与 `config check` 强制核验以下四项，缺一即拒绝启动（详见 [`SECURITY.md`](../SECURITY.md)）：
  1. 已注册 `SecurityPlugin`（或显式设 `server.http.allow_without_security = true`）。
  2. 已配置独立的 `server.management.bind`（无豁免开关）。
  3. 注册 `SecurityPlugin` 时已将 `security.trusted_proxy.policy` 显式设为 `peer` 或 `forwarded_headers`。
  4. 未显式设 `KXED_ENV` 时不能意外命中本地环境覆盖文件（release 构建即便绑回环也执行此项检查）。

#### 停机与 handler 内部等待

`request` 信号量许可覆盖 handler 内部的所有异步等待（数据库取连接、队列满等待、Resident 重试），下游变慢占满在途数时新请求在入口秒返 503；停机时先关信号量停监听，再在 HTTP 排空切片内等待已接纳响应写完，超期强制销毁连接与协程。

#### request id 与 handler 期限

取得准入许可后，框架为每个请求分配 `x-request-id`（入站头满足 `1..=128` 位合法 ASCII 时原样复用，否则生成跨节点唯一的 `<node8>-<gen8>-<seq016x>`）并注入 `http.request` 追踪 span（识别合法的 W3C `traceparent`）。

handler 从准入到产出响应头受 `server.http.handler_timeout`（默认 `30s`，上限 `1h`；读请求体耗时与升级后的长流不计入）保护：

| 超时或错误情形 | 响应行为 | 指标与限频日志 |
|---|---|---|
| 期限内未返回响应头 | 返回纯文本 504 附 `connection: close`（保留已登记的会话轮换 `Set-Cookie`），handler 可能已产生副作用 | `kxed_http_handler_timeout_total`，每 10s 限频一条 warn |
| handler 返回任意 5xx | 原样输出对应 5xx 响应 | `kxed_http_responses_total{class="5xx"}`，按路由每 10s 限频一条脱敏 warn，并触发 `ErrorReporter` |

#### 请求体与连接边界

连接层与请求体缓冲受多级硬上限保护：

- **单请求体与全进程在途字节预算**：单请求上限取 `server.http.max_body_bytes`（默认 2 MiB）与 `security.max_body_bytes` 较小值；全进程所有在途请求同时持有的请求体内存受 `server.http.max_in_flight_body_bytes`（默认 `max(64MiB, 单请求上限, gRPC 单消息上限)`）总量封顶，杜绝并发大包打爆容器内存。
- **连接槽与慢速攻击防护**：每个公网 HTTP 监听并发连接上限为 `2 × max_in_flight`（运维端口为 `128`；未分离运维端口时额外预留 16 条仅服务 `/healthz` 与 `/readyz` 的探针连接）：

| 边界触发条件 | 框架处置动作 | 计入指标 |
|---|---|---|
| 监听连接槽已满 | `accept` 后立即关闭套接字，不卡在内核队列 | `kxed_connection_admission_reject_total{protocol="http",reason="busy"}` |
| 30 秒内未读完请求头 / 请求头超 16 KiB | 超时直接断连 / 超长返回 431 并断连 | 无 |
| 读请求体帧间空闲超 `body_idle_timeout` 或总耗时超 `body_timeout` | 停止读取并返回 408 附 `Connection: close` | 无 |
| 累计读入超出单请求上限 `max_body_bytes` | 停止读取并返回 413 附 `Connection: close` | `kxed_http_responses_total{class="4xx"}` |
| 全进程在途请求体耗尽 `max_in_flight_body_bytes` | 返回 503 `http_request_body_budget_exhausted` 附 `Retry-After: 1` 与 `Connection: close` | `kxed_http_responses_total{class="5xx"}` |
| 响应写出持续停滞超过 `write_idle_timeout` | 强制关闭连接，防止慢读客户端永久钉死许可 | `kxed_connection_write_timeout_total{phase="write"}` |
| 服务端提前应答并关连接（RFC 9112 lingering close） | 在进程 256 个收尾槽内花至多 1s / 1 MiB 排空在途残留包再关 socket，防 RST 冲掉客户端响应（满槽跳过） | `kxed_http_linger_connections` / `kxed_http_linger_skip_total` |

#### TLS、HTTP/2 与 HTTP 层可选能力

- **进程内 TLS（`tls` / `tls-ring`）**：通过 `server.tls.*` 为公网 HTTP、独立 WS 与业务 TCP 开启加密（运维端口保持明文），证书按 `reload_interval` 热轮询平滑切换，无效新证书自动保留旧证书并写 warn；`server.tls.key_exchange_policy` 支持 `hybrid_preferred`（默认，在 `tls` 下优先 `X25519MLKEM768` 并保留经典 ECDHE 回退）、`hybrid_only`（仅允许 TLS 1.3 混合后量子密钥交换，`tls-ring` 或 `min_version = "1.2"` 时 fail-closed）与 `classic`，握手结果计入 `kxed_tls_handshakes_total{protocol,version,key_exchange}`。
- **HTTP/2（`http2`）**：仅作用于公网 HTTP 端口（TLS 下走 ALPN，明文 `h2c = true` 仅收 prior knowledge），内置 Rapid Reset 与本地重置帧限流防护（`max_pending_accept_reset_streams = 20`、`max_local_error_reset_streams = 64`）。
- **静态文件、压缩、上传、追踪与校验插件位置**：`static-files` 挂在安全与认证层之内（拒绝符号链接越界，支持强 ETag）；`compression` 包在最外层仅压缩已知长度的可压缩业务响应（排除 SSE 与 gRPC）。

#### 加密与签名

配置 `app.key`（及平滑换钥列表 `app.previous_keys`）后，上下文解锁对称加密、防篡改签名与入站 Webhook 验签：

- **`Crypto`、`Signer` 与统一应用前缀**：启动加载 `app.key`（及 `app.previous_keys`）后自动挂载到 `AppState`，`AppCtx` 直接提供 `ctx.app_key()?` 与 `ctx.app_keyring()?`（返回 `AppKeyRing`）；`ctx.crypto()?` 使用 AES-256-GCM 并把 `purpose` 绑定进认证附加数据（跨用途密文不可互解），提供 `Crypto::needs_reencrypt(token)` 识别旧版本或旧主密钥密文以便无感重加密迁移，且 `AppKey` 与派生中间缓冲实现 `ZeroizeOnDrop` 清零内存；应用级敏感字段加密原语 `kxed::crypto::{encrypt_secret, decrypt_secret, encrypt_secret_with_aad, decrypt_secret_with_aad, mask_secret}`（及 `AppCtxCrypto` 便捷方法 `ctx.encrypt_secret*` / `ctx.decrypt_secret*`）经独立 HKDF-SHA256 子密钥与随机 96-bit nonce 输出 `kxed:v1:...` 密文，防跨上下文挪用与篡改；`ctx.signer()?` 提供对路径与排序查询串签名的 `sign_url` 及带过期秒数的 `sign_token`（`require_signature()` 路由层自动核验原始请求 URI）；`Cookies` 提供签名与加密 Cookie，`cookies.scoped()` 返回 `ScopedCookies` 自动拼接 `app.slug`/`app.name` 前缀（并保持 `__Host-`/`__Secure-` 置顶）。`AppConfig` 同时提供 `effective_slug()`、`namespace()`、`prefixed_key()` 与 `redis_prefix()` 供 Cookie、Redis、Task 及未来 MQ 统一命名空间隔离。
- **出站签名 Webhook Outbox（`reliable-push` / `reliable-push-sql`）**：`kxed::plugins::reliable_push` 提供 `SignedWebhookOutbox`、`WebhookSigner`、`mask_headers`、`MemoryWebhookOutboxStore`、`SqlWebhookOutboxStore`（`webhook_outbox_migrations`）与 `HttpWebhookTransport`（开 `http-client`），实现「写库落队列 + `tokio::sync::Notify` 立即唤醒外呼 + HMAC-SHA256 签名头 + 指数退避重试 + 脱敏留痕（不落明文 secret/`Authorization`）」。
- **入站 Webhook 统一验签 `VerifiedWebhook<S>`**：按 `S::NAME` 读取 `webhooks.<name>` 密钥，按 `S::SCHEME` 常量时间核验 HMAC-SHA256 签名与 5 分钟防重放时间窗（`WEBHOOK_TOLERANCE`）：

| `WebhookScheme` | 校验请求头 | 签名拼接原文 | 密钥来源 |
|---|---|---|---|
| `kxed`（默认） | `Kxed-Signature: sha256=<hex>`、`Kxed-Timestamp` | `{timestamp}.{body}` | `secret` 原文，缺省由 `app.key` 按用途派生 |
| `stripe` | `Stripe-Signature: t=<ts>,v1=<hex>` | `{t}.{body}` | `secret` 原文（`whsec_...`） |
| `github` | `X-Hub-Signature-256: sha256=<hex>`（无时间戳） | `{body}` | `secret` 原文 |
| `standard_webhooks` | `webhook-id`、`webhook-timestamp`、`webhook-signature: v1,<b64>`（兼容 `svix-` 前缀） | `{id}.{timestamp}.{body}` | 剥离 `whsec_` 后解码 base64 |
| `shared_token` | 自定义固定请求头 | 仅常量时间比对头值（不保护请求体与时间戳） | 非空 `secret` 原文 |

- **幂等防重放 `Cache::once(&hook, future)`**：先写 60 秒处理中锁（`WEBHOOK_PROCESSING_TTL`），业务成功后转为保留期（带时间戳格式 10 分钟，无时间戳格式 72 小时），业务失败或取消自动撤锁允许上游重投。调 `App::webhook::<S>()` 可在 `config check` 与启动期提前拦截缺密钥错误（报以 `App::webhook at <位置> failed: webhooks.<name> uses scheme` 开头的诊断）。

加解密与验签错误到 `AppErr` 的映射如下：

| 错误来源 | HTTP 状态 | 机器码 `code` |
|---|---|---|
| URL/令牌签名无效或过期，`VerifiedWebhook` 缺头、验签失败或超出时间窗 | 403 | `signature_invalid` |
| `Crypto` 密文格式损坏、认证标签不符或用途不匹配 | 400 | `decrypt_failed` |
| 待签内容不可签名 / 明文序列化失败 | 500 | `signature_unsignable` / `encrypt_failed` |
| 系统随机数不可用（唯一可重试的 `NotExecuted`） | 503 | `random_unavailable` |
| Webhook 密钥为空或无法解码（不回显密钥原文） | 500 | `webhook_invalid_secret` |
| 未配置 `app.key` 却调用加密/签名，或 Router 未过 `CookieLayer` | 500 | `app_key_missing` / `cookies_unavailable` |

#### gRPC

开启 `grpc` feature 后，应用既可通过 `GrpcRoutes` 挂载标准 `.proto` tonic 服务（方法内调 `kxed::grpc::ctx(&req)?` 取 `AppCtx`、`kxed::grpc::status(err)` 映射错误码），也可挂载 `GrpcProceduresPlugin`（`rpc-grpc`）或 `McpPlugin`（`rpc-mcp`）将对外 procedure 零代码投影为 gRPC / MCP 接口。

一元与长流模式的限额由 `server.http.grpc.streaming` 切换：

| `server.http.grpc.streaming` | 体积与耗时限制 | 超限响应 |
|---|---|---|
| `false`（默认） | 整包受 `max_message_bytes` 约束，受 `handler_timeout` 总时限管辖 | HTTP 413（无 `grpc-status`） |
| `true`（需开 `http2`） | 豁免总包上限与 `handler_timeout`，保留帧间空闲超时并逐帧核验 `max_message_bytes`（默认 4 MiB） | `grpc-status: 8`（RESOURCE_EXHAUSTED） |

#### Server-Sent Events 与长响应

`Sse::new(&ctx, stream)` 自动处理 15s 心跳、停机重连帧（`event: kxed.drain`）与每秒登录态复查（凭据失效下发 `event: kxed.unauthorized` 后断流）。由于 SSE 与流式 gRPC 长期占用请求槽，框架将它们与 WebSocket、业务 TCP 一起纳入全局连接数 `server.connections.max` 与按源配额 `max_per_source`（IPv4 单 IP、IPv6 `/64`，回环网段 `exempt_sources` 默认豁免）：

| 连接配额满载条件 | SSE 响应 | 流式 gRPC 响应 | 计入指标 |
|---|---|---|---|
| 单来源连接数达 `max_per_source` | 429 `source_busy`（附 `Retry-After: 1`） | `grpc-status: 8`（RESOURCE_EXHAUSTED） | `kxed_connection_admission_reject_total{protocol="sse"\|"grpc_stream",reason="source_busy"}` |
| 全局连接数达 `server.connections.max` / 停机准入已关 | 503 `busy` / 503 `closed` | `grpc-status: 14`（UNAVAILABLE） | 同上，`reason="busy" \| "closed"` |

自定义其他流式响应须主动监听 `ctx.http_drain_signal()?` 在停机时优雅收尾，否则会在排空切片到期后被强行截断并记为停机错误。

### 5.2 WebSocket

WebSocket 默认在公网 HTTP 端口升级，也可通过 `server.websocket.bind` 或 `App::ws_bind` 绑定独立端口。连接建立后拥有独立的 `RequestContext`（取消令牌代表连接断开），单条连接仅占用一个 Tokio 协程同时驱动读泵、业务 handler 与批量写协程。

`Ws` 连接句柄提供的核心方法：

- **收发帧**：`recv()` 读取下一帧（对端正常关闭或静默掉线返回 `None`，帧超 64 KiB 或非法 UTF-8 回 400 `Err`）；`send(event)`、`send_bytes`、`send_text` 执行非阻塞有界入队；`send_text_wait(text).await` 最多等待 1 秒腾出配额；`sink()` 克隆跨协程发送面，`close()` 幂等触发 1 秒排空关闭。
- **在线与房间订阅**：`bind(uid)` / `unbind()` 维护 Presence；`join(topic)` / `join_with(topic, meta)` / `leave(topic)` 维护房间成员；`filter_outbound` 在广播入队前按连接动态裁剪消息；`require_identity().await` 按周期复查登录态。

读泵反压、出站公平预算、慢读驱逐与连接配额规则如下：

- **预读 1 帧反压与固定 Ping**：读泵自动应答底层 Ping/Close，但最多预读 1 条数据帧等 `recv()` 取走（不调 `recv()` 会通过 TCP 窗口反压客户端并暂停后续控制帧读取）。服务端按 `min(15s, read_idle_timeout / 4)` 固定发 Ping，超 `read_idle_timeout`（默认 60s）无入站帧则断连并计 `kxed_connection_read_timeout_total`。单帧与重组消息硬上限均为 **65536 字节**（超限以 1009 `message_too_big` 关连接）。
- **连接与全局双层出站预算**：单条 WS/TCP 连接出站上限为 **256 帧与 1 MiB**，全进程所有连接共享 **64 MiB** 出站预算。当全局余量低于 16 MiB（1/4）且某连接已占满 256 KiB（单连接上限 1/4）时，该连接的新 `try_send` 直接返回 `Reject::Busy`，防止大流量连接饿死其他轻载连接。
- **120 秒慢读客户端自动驱逐**：队首帧积压超 120 秒，或连接持续占用 `>= 256 KiB` 达 120 秒仍未排空时，立即判定为慢读对端强制断开并释放配额，计入 `kxed_connection_stall_evict_total`。
- **全局与按源连接准入（WS 与业务 TCP 共用 `server.connections.max`，默认 4096）**：带 `Upgrade: websocket` 的请求在跑认证查库前先做零开销余量快检；全局满回 503（TCP 直接关 socket，计 `reason="busy"`），单来源超 `max_per_source`（默认 `min(256, max)`）回 429（计 `reason="source_busy"`）。

WebSocket 上的强类型 `Event` 固定编码为不超过 65536 字节的 JSON 文本信封（单播为 `{"kind":"TypeName","body":{}}`，房间广播末尾多 `"topic":"orders.42"`，跨节点扇出共享同一份编码缓存零拷贝克隆）：

| 出站校验结果 | 返回行为 |
|---|---|
| 最终 JSON 文本超过 65536 字节 | 返回 `Reject::TooLarge` |
| serde JSON 序列化报错 | 返回 `Reject::Encode` |
| 正常通过 | 多连接共享同一块 `Utf8Bytes` 内存 |

#### 订阅帧

`App::socket(path, Socket::new().relay::<E>("room.{id}"))` 提供免手写循环的 JSON 频道协议：客户端在同一条连接上发送订阅控制帧与业务 relay 事件（带 primary guard 身份的连接在首帧前自动绑定 `<guard>:<subject>`，单连接最多订 256 个 topic）：

| 帧方向 | JSON 帧结构 |
|---|---|
| 客户端 -> 服务端（控制） | `{"type":"subscribe","topic":..,"ref"?:..,"resume"?:true}` 与 `{"type":"unsubscribe","topic":..,"ref"?:..}` |
| 客户端 -> 服务端（转发） | `{"kind":..,"body":..,"topic":..,"ref"?:..}`（向同 topic 其余连接透传，不附带发送方身份） |
| 服务端 -> 客户端（应答） | 带 `ref` 请求必回一帧 `{"type":"reply","ref":..,"ok":true,"lagged"?:true}` 或 `{"ok":false,"status":..,"error":..}`；无 `ref` 失败回 `{"type":"error",..}` |
| 服务端 -> 客户端（推送） | 房间事件带 `topic` 字段，单播 `push` 不带 `topic` 字段 |

上行帧格式错误统一回 400 `bad_frame` 且不断连；业务级拒绝码如下：

| 状态码与 `error` 码 | 触发条件 |
|---|---|
| 400 `bad_body` / 400 `missing_topic` | `body` 无法反序列化为 `E` / 事件帧未传 `topic` |
| 403 `not_subscribed` / 403 `relay_not_allowed` | 当前连接尚未订阅该 topic / topic 不匹配 `relay::<E>` 声明的模式 |
| 404 `unknown_event` | 事件 `kind` 未在当前 `Socket` 注册 |
| 413 `body_too_large` / 500 `reply_too_large` | 上行 `body` 超 4 KiB / 下行成功应答超 64 KiB |
| 429 `rate_limited` / 429 `topic_limit_exceeded` | 超出单连接 10 次/s 或本进程单 topic 50 帧/s 限速 / 订阅数超 256 个 |
| 其他业务错误或 panic | 取 `AppErr::code()`（panic 回 500 `internal`，连接继续存活） |

---

## 6. 业务 TCP 和业务 UDP

### 6.1 业务 TCP

业务 TCP 与集群内部 Fabric TCP 使用完全独立的端口与协议：

- **具名监听注册**：调用 `App::tcp(name, TcpService::new(handler))` 注册（名称限 `1..=64` 位 `[a-z0-9_]`，重名或配置未注册名在绑定前报错）。监听地址优先级为 `with_bind_addr(addr)` > `server.tcp.listeners.<name>.bind` > `server.tcp.bind`（默认 `127.0.0.1:9443`）。
- **连接上下文与 RPC 适配器**：`Tcp` 携带同格式 `RequestContext` 并实现 `AsRef<AppCtx>`，提供跨协程发送面 `sink()`。`TcpService::procedures()` 提供基于 CBOR 帧的多路复用 procedure 适配器（首帧 `auth` 携带可选 Bearer，单连接上限 64 个并发调用，支持 `reliable` 断点续订）。
- **两道自动读空闲期限**（仅在调用 `Tcp::recv` 等待对端数据时计时）：

| 超时阶段 | 框架处置动作 | 计入指标 |
|---|---|---|
| 建连后在 `server.tcp.first_frame_timeout`（默认 `10s`）内未收到首帧 | 关闭连接，`recv()` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| 后续相邻两帧间隔超过 `server.tcp.read_idle_timeout`（默认 `5m`） | 关闭连接，`recv()` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="read_idle"}` |

默认分帧采用 `u32 little-endian 长度前缀 + payload`（单帧上限 **65536 字节**，允许空帧；出站最多 32 帧合并执行一次零拷贝向量写 vectored-write）：

| `Tcp::recv()` 读取条件 | 返回结果 |
|---|---|
| 对端正常关闭（FIN/RST/超时/不可达）且读缓冲无半截残帧 | `None`（收到 FIN 即进入连接终止，不支持半关闭后继续回包） |
| 对端断开时读缓冲残留不完整半帧 | 400 `Err` |
| 本端底层套接字 I/O 错误 | 500 `Err` |

应用也可调用 `TcpService::with_codec(factory)` 替换为 `kxed::net::codec` 下的 `LinesCodec`、`LengthDelimitedCodec` 等自定义编解码器（`with_max_frame_len` 约束单帧总长，解码后载荷仍不得超过 65536 字节）。

### 6.2 业务 UDP

业务 UDP 与集群成员 gossip UDP 物理隔离：

- **监听与并发上限**：调用 `App::udp(name, UdpService::new(handler))` 注册（默认绑 `127.0.0.1:9444`）。每个入站数据报在本进程触发一次 handler，在途 handler 达 **256 个**时丢弃新包并计 `kxed_udp_drop_total{reason="handler_capacity"}`。
- **procedure UDP 适配器**：`UdpService::procedures()` 以单包承载单次匿名、`public` 且 `idempotent` 的值调用，按 `(来源地址, corr)` 在 60 秒 / 4096 条窗口内缓存首次应答防重放。
- **防反射放大保护**：`Udp` 的 `reply` / `reply_bytes` 只能回发给当前包的来源地址；未完成身份绑定的来源受 **3 倍放大预算**硬约束：

| 来源绑定状态 | 出站回复约束 | 计入指标 |
|---|---|---|
| 尚未调用 `bind(uid)`，单包累计回复字节超出入站包长度的 3 倍 | 超限的那次回复同步返回 `Reject::TooLarge` 并不发送 | `kxed_udp_reply_reject_total{reason="amplification"}` |
| 已完成 `bind(uid)` 认证绑定 | 解除 3 倍放大限制 | 无 |

出站队列与 UDP Presence 地址绑定预算如下：

| 资源项 | 硬上限 |
|---|---|
| 出站写队列深度 | `256` |
| 直接 `reply` 字节预算 / 单条 Presence 地址绑定字节预算 | 各 `1 MiB`（共同计入 Runtime 64 MiB 全局出站预算） |
| 单包可移植载荷上限 | `65507` 字节（65508 字节同步返回 `Reject::TooLarge`） |
| 单 Runtime 最大 UDP 绑定数 `server.udp.max_bindings` | 默认 `4096`（范围 `1..=262144`，满载返回 `Reject::Busy` 并计 `kxed_udp_binding_admission_reject_total`） |

同地址重复 `bind` 同一 uid 仅刷新活跃时间戳而不重发集群广播；默认连续 **30 秒**无入站包自动解绑（分 64 个分片定量清理，每轮单分片至多摘除 64 条，锁外执行 Presence 解绑，实现见 [DESIGN 第 8 节](DESIGN.md#8-业务-udp-实现)）。

---

## 7. Task、result dispatch 和 Event

后台异步与跨节点协作按「调用方等待什么」拆为三项独立原语，不揉成大一统消息总线：

- **Task**：返回可查状态、可取结果、可取消的持久生命周期句柄（完整合同见 [TASK](../crates/runtime/docs/TASK.md)，存储协议见 [Task 存储协议](../crates/runtime/docs/STORAGE.md)，并行分片汇总由 [TASK 第 3 节](../crates/runtime/docs/TASK.md#3-normalmap-和-mapreduce) 的 `MapReduceTask` 提供）。
- **Result dispatch（`#[dispatch]`）**：在线同步等待一次跨节点函数调用的返回值。
- **Event（`#[event]` / `#[on]`）**：发布即忘的有界通知扇出（完整合同见 [EVENT](../crates/runtime/docs/EVENT.md)）。

本节以下子节定义跨这几项原语共用的门面级合同。

### 7.8 Result dispatch

`#[dispatch]` 将异步函数包装为可跨节点负载均衡执行的 RPC，选路综合比较各执行节点的 Task 与 dispatch 在途负载并立即预占名额（同负载优先本机）：

- **单机与多机严格同构校验**：参数与 `Result<T, E>` 应答用 CBOR 编码，外层信封用 postcard，各自上限均为 **64 KiB**。本机调用虽不走 TCP，但对含自定义 serde 或 `#[serde(skip)]` 的复杂类型照常跑一轮内存编解码往返（纯基础类型直算精确长度省分配），确保 N=1 与 N>1 得到分毫不差的值与边界错误：
  - 请求信封超 64 KiB：函数不执行，返回 413 `dispatch_too_large`。
  - 应答超 64 KiB / 应答无法解码：函数**已经执行**，分别返回 502 `dispatch_reply_undeliverable` 与 502 `dispatch_reply_undecodable`，调用方切勿当作未执行盲目重试。
  - 参数序列化报错：返回 500 `dispatch_encode_failed` 并写 warn。
- **审计操作者透传与期限截断**：信封自动携带当前 `current_actor()`（无上下文为 `system`，见 [`AUDIT.md`](AUDIT.md)）；信封损坏或函数名不符在执行前拦截，计入 `kxed_dispatch_schema_mismatch_total{reason="decode|name|version"}` 并返回 503 `dispatch_unavailable`。调用侧与接收侧共用全集群一致的 `dispatch.timeout`（默认 `5s`），超时返回 504 `dispatch_timeout`（不代表远端未执行，带副作用的 result dispatch 必须幂等）；远端 panic 返回 500 `dispatch_panic`（`Indeterminate`）而不中断底层连接。

`#[dispatch]` 首参必须写共享引用上下文 `ctx: &AppCtx`（生成的调用入口泛化为接受任意 `&impl AsRef<AppCtx>`，错误类型 `E` 须实现 `From<DispatchError>`），首参写错在编译期精确报错：

- 缺首参时报 `#[dispatch] requires the first parameter to be the context; write ctx: &AppCtx`。
- 首参按值传递或是 `&mut` 时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; take the context by shared reference: write `ctx: &AppCtx` ``。
- 首参用了单段类型别名时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the type path must end in `AppCtx`, a type alias is not accepted``。
- 首参是其他无关类型时报 ``#[dispatch] first parameter must be `&AppCtx`, found `<实际类型>`; the first parameter is the context, write `ctx: &AppCtx` before the other arguments``。

通用重试器 `CallRetry::new(attempts).backoff(d).idempotent().run(|| call())`（查尝试次数用 `run_counted`）严格按 `CallFailure::class()` 决定是否重发。自定义业务错误枚举可用 `#[derive(CallFailure)]` 声明各变体语义：

| 枚举变体属性 | `code()` | `class()` | `may_have_executed()` 与转换生成规则 |
|---|---|---|---|
| `#[call_failure(code = "x")]` | `"x"` | `Settled` | `true`（函数执行后抛出的业务定论错误） |
| `#[call_failure(code = "x", executed = false)]` | `"x"` | `Settled` | `false`（前置校验直接拒绝） |
| `#[call_failure(code = "x", class = not_executed)]` | `"x"` | `NotExecuted` | `false`（映射 HTTP 时固定绑定 503） |
| `#[call_failure(code = "x", class = indeterminate)]` | `"x"` | `Indeterminate` | `true`（附加 `after_side_effect` 可自动承接 `.after_side_effect()?`） |
| `#[call_failure(transparent)]`（可加 `from`） | 取内层字段 | 取内层字段 | 委托唯一内层字段（加 `from` 同步生成 `From`） |
| 附加 `status = 4xx/5xx` 与 `message = ".."` | 不变 | 不变 | 自动生成 `From<E> for AppErr`、`Display` 与 `std::error::Error` |

### 7.10 载荷编码与兼容

跨节点与落库的全部业务载荷（Task 输入/输出/错误/检查点、Event 载荷、Resident 消息/应答/错误、`#[dispatch]` 参数/应答）统一采用自描述的 **CBOR** 编码，框架内部控制头仍用紧凑的 postcard：

- **编码器一致性与大整数防御**：Event 与 dispatch 使用 `kxed-core` 零分配快路径 CBOR 编解码器（输出与 ciborium 逐字节一致，遇复杂 tag 自动回退 ciborium 裁决）；不定长字节串形式的大整数（CBOR tag 2/3）一律按解码失败拒绝，防止跨存储往返后类型漂移。
- **二进制字段写法**：结构体含大块字节时务必用 `Bytes`（prelude 已导出）或标 `#[serde(with = "serde_bytes")]`；裸写 `Vec<u8>` 会被 serde 当作整数数组逐字节编码，导致体积翻倍、提前撞上 64 KiB 上限。
- **滚动升级兼容矩阵**（各宏禁止写 `version` 参数，Fabric 握手交换的 `wire_shapes()` 指纹仅写 `kxed_fabric_wire_shape_mismatch_peers` 诊断告警而不阻断收发）：

| 数据结构演进操作 | 滚动升级新旧节点互通结果 |
|---|---|
| 新增字段并标注 `#[serde(default)]` | 双向互通：旧节点忽略未知新字段，新节点读旧数据时填默认值 |
| 新增字段但未标 `#[serde(default)]` | 新节点解不开旧节点发来的载荷，按下表触发解码失败 |
| 删除旧字段 | 新节点忽略旧数据残留字段；旧节点仅在该字段原标有 `#[serde(default)]` 时能解开新数据 |
| 修改字段名、字段类型或发送对端未知的枚举变体 | 确定性解码失败，绝不发生按字节错位张冠李戴 |

不同能力面遇到载荷解码失败时的归类差异如下：

| 发生位置 | 失败分类与处置结局 |
|---|---|
| Task 输入解码失败（handler 未运行） | `NotExecuted`：按重试策略退避重跑（期待滚动升级后由新节点领走），耗尽进死信 |
| Task 输出或 `durable` 事件载荷解码失败 | `Settled`：确定不可恢复，直接记失败或进死信 |
| 普通跨进程 Event 解码失败 | 丢弃该次投递并递增 `kxed_event_decode_reject_total` |
| `#[dispatch]` 参数 / Resident 消息解码失败 | `Settled`（500 `dispatch_decode_failed` / `ResidentCallError::Codec`）：在线调用不自动盲目重发 |

### 7.12 跨进程名字与改名

跨进程路由与持久化记录统一靠声明名字查找处理函数。所有宏均使用 `name` 参数，缺省取类型名或函数名，不带 crate 前缀，也不带模块路径，因此重构移动文件或拆分模块不会破坏线上兼容性：

| 声明宏 | 缺省名字来源 | 支持 `aliases` | 线上直接改名且不配别名的后果 |
|---|---|---:|---|
| `#[task]` | 结构体类型名 | 是 | 存储中旧名字的在途记录无人认领 |
| `#[dispatch]` | 函数名 | 否 | 滚动升级混跑期新旧节点互拒（503），调用方改投或回退 |
| `#[event]` | 结构体类型名 | 否 | 新旧节点互丢该事件，WebSocket 客户端收到的 `kind` 改变 |
| `#[on(E, durable)]` | 订阅函数名 | 是 | 在途投递记录找不到订阅者，重试耗尽后进入死信 |
| `#[resident]` | 结构体类型名 | 否 | 等同于新建一类实体，放置哈希与 wire 键全部改变 |
| `#[handles]` | 消息类型末段名 | 否 | 未注册该消息的 owner 收到新名字返回 `ResidentCallError::NotRegistered` |

命名校验与已上线声明平滑改名三步法：

- **编译与启动双重防撞**：名字限 `1..=256` 位无空白可见 ASCII（`kxed.` 前缀归框架内部保留；旧参数 `identity`、`namespace`、`message`、`version`、`kind` 编译报错）。同一二进制内重名或 64 位 `key_of` 哈希碰撞在启动前直接拦截（Task 与 dispatch 重名分别以 `Task name` / `dispatch name` 开头、以 `give one of them #[task(name = "..")]` / `#[dispatch(name = "..")]` 结尾）。
- **平滑改名三步走**：
  1. 用 `name = "旧名字"` 锁死原名；若确需换新名，在 `#[task]` 或 `#[on(E, durable)]` 上补 `aliases = ["旧名字"]`（仅给原缺省函数补写显式 `name` 时，`durable` 订阅会自动兜底匹配原函数名）。
  2. 发版前对新旧二进制分别执行 `./app config check`，比对报告 `name:` 段落确认无意外消失的 `task` 或 `durable` 条目。
  3. 发版完成后调用 `TaskService::requeue_dead` 重放升级窗口落入死信的记录。

---

## 8. Presence、push 和 broadcast

Presence 维护全集群连接位置索引，支撑单播 `ctx.push(uid, event)`、房间广播 `ctx.broadcast(topic, event)`、全端踢下线 `ctx.disconnect_user` 与在线成员查询。容量上限、混合逻辑时钟 LWW、收敛期有界扇出与权威快照自愈合同见 [PRESENCE 第 1 节](../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)。

---

## 9. Resident：有状态长期实体

Resident 为业务提供集群级单实例有状态实体：任意时刻每个 `(NAME, ResidentId)` 至多在一个节点上激活，同一实体的消息在私有邮箱内严格串行，归属由放置视图经 HRW 现算而不依赖外部锁表。节点迁移时框架不拷贝内存，新 owner 一律经 `activate` 从业务数据库重建并在 `deactivate` 按单调围栏 `ctx.fence()` 条件写回：

```mermaid
stateDiagram-v2
    [*] --> Absent
    Absent --> Activating: call / notify 到达且通过接管门控
    Activating --> Active: activate 从存储重建成功
    Activating --> Absent: activate 失败
    Active --> Active: 串行执行 handle 与周期 tick
    Active --> Deactivating: 空闲到期 / 视图迁移 / 停机 drain
    Deactivating --> Absent: deactivate 落盘完成或超时回收
```

核心编程接口与一致性规则（完整细节见 [`RESIDENT.md`](../crates/runtime/docs/RESIDENT.md)）：

- **声明与强类型消息分派**：在 `impl Resident for T` 上标 `#[resident(..)]` 编写 `activate`、`tick`、`deactivate`；每种消息单独实现带 `#[handles]` 的 `impl Handles<M> for T`（漏写 `#[handles]` 时首个报错是 E0277 `` `impl Handles<M> for T` is missing `#[kxed::handles]` ``）。调用写一行 `ctx.resident::<R>(id).call(msg).await?`，直接拿到该消息对应的 `Reply` 类型。
- **周期回调 `tick` 与空闲隔离**：标 `#[resident(tick = "5s")]` 开启周期回调，与 `handle` 在同一循环串行共享 `&mut self`；`tick` 不重置空闲计时（常驻实体须写 `idle = "0s"`），报错或 panic 只计 `kxed_resident_tick_error_total` 而不销毁实例。
- **框架自动重试与调用方分类**：`call`、`call_until` 与 `notify` 按 `residents.call_retry.*` 对确定未进过 handler 的 `Unavailable` 与 `Busy` 做带截止保护的半程抖动重试（计 `kxed_resident_call_retry_total`），对可能已执行的 `Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` 绝不自动重试。
- **视图 quorum、双钟租约与接管门控**：候选集须满足 `fabric.placement.quorum` 个节点探针指纹一致才有效；失联或冻结节点在 `lease_duration` 内租约过期自动停服，恢复前强制清场。新 owner 冷激活前必须通过接管门控（向全部前任完成 release 握手或等满默认 7.5s 离开保持期，并吸收前任 `fence` 高水位）；承载 Resident 的节点在首次门控放行前及连续 degraded 超 30 秒时自动摘除 `/readyz`。

---

## 10. N=1、N>1 和进程能力

### 10.1 N=1

零配置启动时（`fabric.discovery.mode` 省略且 `fabric.seeds` 为空，归入 `"none"`），Fabric 在回环随机端口拉起本地底座，成员视图仅含本实例，不发任何外部探测包；所有协议与后台能力走内存快路径（本地 Task 仍做一次有界编码校验以保持行为完全一致）。默认监听地址如下：

| Config key | 默认值 |
|---|---|
| `server.http.bind` | `127.0.0.1:8080` |
| `server.websocket.bind` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `127.0.0.1:9443`，`server.tcp.listeners.<name>.bind` 的缺省 |
| `server.udp.bind` | `127.0.0.1:9444`，`server.udp.listeners.<name>.bind` 的缺省 |
| `fabric.cluster.bind` | 空：未配 `fabric.cluster.bind` 且未配 `fabric.seeds` 时默认取 `127.0.0.1:0`（内核分配端口，同机多个应用互不冲突），配置 `fabric.seeds` 非空时取 `127.0.0.1:7900` |
| `fabric.gossip.bind` | 空，取 cluster bind 的同一 IP、端口加 1；cluster 端口为 0 时也取 0 |

### 10.2 N>1

按环境在 `fabric.discovery.mode` 中选定组网方式（`"multicast"` 本机/局域网组播、`"storage"` 云 VPC 共享控制表、或 `"seeds"` 搭配 `fabric.seeds`）并配好私网 `bind` / `advertise`（或 `fabric.advertise_cidr`）后，多实例通过成员面收敛存活视图并维持全网状双向加密 TCP Session：

- **无锁成员投影**：每 100ms 采样队列深度与连接数，取 `NodeId` 最小的至多 32 个节点生成不可变的 `MembershipProjection` 经 `ArcSwap` 发布，选路热路径零锁读取。
- **内存与持久任务选路分工**：默认持久 Task 由共享存储按租约竞争领取；显式内存模式 Task 与 `#[dispatch]` 读取成员负载快照选最小队列深度节点投递（队列深度含本机排队、本机运行及已占槽的远端入站执行）。
- **32 活实例上限与超限局部熔断**：受全网状会话与每 tick 探针 `O(N²)` 成本限制，集群支持至多 **32 个活实例**（详见 [扩容指南](SCALING.md#32-个活进程上限)）。若观测到活节点超过 32 个，`kxed_fabric_over_capacity` 置 `1` 并写 error 日志，仅令依赖全局一致候选集的 Resident 与显式内存 Cron 进入 `over_limit` 拒绝新激活；普通 HTTP/WS/TCP/UDP、持久 Task 与持久 Cron 全部照常服务，已收敛节点的 `/readyz` 保持 200 不雪崩。

### 10.3 配置派生能力

框架不设硬编码的「节点角色枚举」，而是由三个默认均为 `true` 的正交布尔开关派生进程能力掩码：

| Config key | 业务 HTTP/WS/TCP/UDP | Task execution | Task scheduling |
|---|---:|---:|---:|
| `server.public.enabled` | 是 | 不影响 | 不影响 |
| `tasks.execution.enabled` | 不影响 | 是 | 不影响 |
| `tasks.scheduling.enabled` | 不影响 | 不影响 | 是 |

- **灵活拆合**：三项全开即全功能节点；关掉 `server.public.enabled` 即纯后台 worker（仅保留探针与指标监听）；关掉后两项即纯接入网关（仍可向共享存储提交持久 Task，由后台 worker 领取执行）。`residents.hosting.enabled` 额外要求开启任务执行能力（见 [配置参考](CONFIGURATION.md#推导默认值与键间约束)）。
- **双端资格防御**：跨节点投递在占槽前先做本地资格预检（不符直接回 `Busy`），接收端二次核验能力位，误达帧直接丢弃并计 `kxed_task_remote_reject_total{reason="busy"}`。

---

## 11. 统一 Config Repository

全框架、官方插件与业务代码共用同一个不可变的 `ConfigRepository`：

- **单一声明宏 `#[derive(Deserialize, ConfigSection)]`**：配置段名默认取结构体名去掉 `Config` 后缀的 `snake_case`，字段用 `#[config(default = ..)]` 指定编译期类型安全的默认值，未标默认值的字段自动成为必填项；支持 `check = f` 自定义跨字段校验、`owners = [P]` 绑定所属插件及 `cluster_consistent = ["key"]` 标记集群一致键。业务中调 `ctx.config::<MyConfig>()?` 读取。
- **启动期 fail-closed 拦截**：任何拼写错误、缺必填项或悬空配置段均在启动任何插件前直接阻断（不静默回退默认值）：

| 配置异常条件 | 返回错误变体与处置 |
|---|---|
| 显式指定了 `KXED_ENV`，但配置目录下既无对应环境子目录、无加密凭据也无 `.env.<env>` | `ConfigError::MissingEnvironment` |
| 在 `.env.<env>` 覆写文件内部再次定义环境选择键 `KXED_ENV` 或 `KXED_CONFIG_DIR` | `ConfigError::EnvironmentSelector` |
| `credentials/<env>.toml.enc` 存在但缺 `KXED_CREDENTIALS_KEY`、密钥错误、密文被篡改或环境名不匹配 | `ConfigError::Credentials`（报错绝不泄露明文或密钥） |
| 存在无任何 `ConfigSection` 认领的未知顶层配置段（`config.strict` 默认 `true`） | `ConfigError::UnclaimedNamespaces`（设 `false` 降级为 warn） |
| 为某个插件写了配置值，但当前 `App` 并未注册该插件且未调 `uses_config` 声明自用 | `ConfigError::UnregisteredOwners`，文案以 `config sections are read by plugins this App does not register: <namespace> (<plugin>)` 开头 |
| `residents.*` 取值越界或违反跨字段时序公式 | 按公开键名报错（见 [`RESIDENT.md` 第 8 节](../crates/runtime/docs/RESIDENT.md#8-配置)） |

配置加载完成后，框架向 `kxed::config` 打印一条仅含文件路径与来源（不含任何配置值）的 `configuration loaded` info 日志，代码内可调 `ConfigRepository::sources()` 审计配置来源。

---

## 12. 有界接纳和错误语义

kxed 全链路严禁使用无界队列掩盖背压：Fabric 本机邮箱限 4096 条 / 16 MiB，每条远端 Session 收发各限 256 条 / 8 MiB（最后 1 个槽专供 24 字节放置探针），Reply 槽预留 256 个（单槽按 67630 字节计），所有连接、Task、Event 与 UDP 通道均受条目数与字节数双重配额管辖。

同步投递拒绝统一由 `#[non_exhaustive]` 的 `Reject` 表达，任一变体均证明目标 handler **确定未执行**：

| `Reject` 变体 | 物理含义 | `class()` | `code()` |
|---|---|---|---|
| `Busy` | 目标有界队列、字节预算或传输信用已满 | `NotExecuted` | `busy` |
| `Closed` | 本进程或目标通道正在停机关闭 | `NotExecuted` | `closed` |
| `PeerDead` | 目标远端 Session 不存在或投递前断开 | `NotExecuted` | `peer_dead` |
| `NoRoute` | 目标路由或 kind 不存在（门面 `push` 已将用户离线转为 `Ok(false)`） | `Settled` | `no_route` |
| `TooLarge` | 超出单帧上限（Fabric/TCP/WS 为 65536B，UDP 为 65507B，未绑 UDP 放大超 3 倍，uid 超 65408B） | `Settled` | `too_large` |
| `Encode` | 本机序列化报错 | `Settled` | `encode_failed` |

跨进程投递保证分为清晰的三层，调用方不得混淆：

1. **同步拒绝（第 1 层）**：帧未能进入本地发送队列，目标 100% 未执行。
2. **入队接纳（第 2 层）**：`emit`、`broadcast` 与已知路由 `push` 返回 `Ok`，仅代表发送队列已收下（Fabric 内部 `tell_acked` 代表已进入对端有界接收队列，不代表业务 handler 已跑完；`PushError::Unconfirmed` 处于 1、2 层之间，归为 `Indeterminate`）。
3. **业务执行完毕（第 3 层）**：仅由 `#[dispatch]`、`ResidentRef::call` 与 `TaskHandle::output` 等等待应答的接口提供。

底层 Fabric 帧边界、信用回收与取消协议不变式：

- **整帧原子读取与溢出策略**：Session 读取器仅在收齐完整长度头、帧体并通过 AES-256-GCM 认证后才入队（半截 EOF 直接拆毁该 Session）。信用在 `0..=256` 严格流转：

| Session 异常边界 | 读取器处置行为 | 计入指标 |
|---|---|---|
| 收到越界溢出的 `Credit` 控制帧 | 立即断开该异常 Session | 无 |
| 极端信用失步导致 256 槽入站队列已满 | 淘汰队首最旧一帧释放配额（Ask 回结构化 `Busy`，Tell 按至多一次丢弃），保持连接不断 | `kxed_fabric_inbound_drop_total` |
| 8 MiB 入站字节预算不足 | 直接拒绝当前新帧，不淘汰已入队旧帧 | 无 |
| 对端先发 `Departing` 优雅断开 / 意外断连 | 优雅断开照常消费剩余 Tell；意外断连丢弃残留帧并记指标 | `kxed_fabric_inbound_drop_total{reason="session_closed"}` |

- **零拷贝批量加密与 RAII 取消**：跨节点广播在进入各 Session 写缓冲前共享同一份 `Bytes` 载荷，由写协程按批次拼包加密写出。远端 `Ask` 调用方丢弃 Future 或超时会自动经高优先级控制通道发送 `CancelAsk` 释放对端最多 1024 个在途槽位中的对应协程与内存租约。

### 12.1 跨能力调用一览

在任意业务上下文（[第 5.1 节](#业务上下文)）中发起跨能力调用的入口、写法与返回错误类型总表如下：

| 扩展 Trait / 入口 | 标准调用写法 | 返回错误类型 |
|---|---|---|
| `AppCtxTasks` | `ctx.submit(task)`（链式 `.at`/`.after`/`.key`/`.retry`/`.within`）`.await`；`lookup_task`、`schedule_cron`、`declare_cron`、`cron_schedules`、`lookup_cron` | `TaskSubmitError`、`TaskLookupError`、`CronScheduleError`、`CronReadError`、`CronLookupError` |
| `TaskHandle` / `CronHandle` | `status().await`、`output().await`、`outcome().await`、`cancel().await`、`occurrences(cursor, limit).await` | `TaskStatusError`、`TaskOutputError<E>`、`ResultReadError`、`TaskControlError`、`CronControlError`、`CronReadError` |
| `MapCtx` | `emit_child(key, child).await`、`emit_children(children).await`、`seal().await`、`ChildKey::new` | `MapEmitError`、`TaskKeyError` |
| `AppCtxEvent` | `ctx.emit(event)`（链式 `.key(k)` / `.within(&txn)`）`.await`；持久订阅内 `ctx.delivery_key()` | `EmitError` |
| `AppCtxResidents` | `ctx.resident::<R>(id).call(msg).await`、`call_until(..).await`、`notify(msg).await` | `ResidentCallError<E>` |
| `AppCtxPush` | `ctx.push(uid, event).await`、`ctx.broadcast(topic, event).await`、`ctx.subscribe_topic(topic)` | `PushError`、`BroadcastError`、`Reject` |
| `AppCtxPresence` | `is_online`、`is_online_local`、`online_count`、`online_count_local`、`topic_connection_count_local`、`has_topic_subscribers_local`、`topic_members(topic, limit).await`、`topic_presence(topic, limit)`、`has_topic_presence(topic)`、`topic_presence_count(topic)`、`disconnect_user(uid, reason)`（见 [PRESENCE 第 1 节](../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)） | 前六项无错（服务停止后回离线/0/false）；成员与 presence 查询回 `TopicMembersError`；`disconnect_user` 回 `PushError` |
| `#[dispatch]` 函数 | `func(&ctx, arg1, arg2).await` | 业务错误 `E`（框架错误经 `From<DispatchError>` 转入） |

所有框架与官方插件错误均通过 `CallFailure::class()` 汇聚为三种标准重试决策，贯穿 `CallRetry`、Task 重试、持久事件、HTTP/gRPC 状态码与 Fly 后台：

| `FailureClass` | 业务执行事实 | `can_retry(idempotent)` | 映射 HTTP 状态码 | 典型机器码示例 |
|---|---|---|---|---|
| `NotExecuted` | 100% 未执行业务逻辑，原样重发安全 | 恒为 `true` | 固定 `503`（自动补 `Retry-After: 1`） | `busy`、`closed`、`peer_dead`、`task_storage_unavailable`、`task_storage_busy`、`resident_unavailable`、`resident_busy`、`dispatch_unavailable`、`database_unavailable`、`database_busy` |
| `Indeterminate` | 请求已发出或运行中异常，副作用可能已落库 | 仅 `idempotent = true` 时为 `true` | `504`、`502` 或 `500`（绝不用 `503`） | `task_commit_unknown`、`task_timeout`、`resident_timeout`、`resident_interrupted`、`dispatch_timeout`、`dispatch_panic`、`push_unconfirmed`、`database_connection_lost` 及普通 500 |
| `Settled` | 结果已成定局，原样重发结果不变 | 恒为 `false` | 对应 4xx 或确定性 500 | `not_found`（404）、`too_large`（413）、`task_idempotency_conflict`（409）、`resident_invalid_id`（400）、`encode_failed` 与 `task_origin_forbidden`（500） |

---

## 13. 生命周期

`App::supervise()` 在启动前注册 SIGINT 与 SIGTERM 监听（`App::run()` 等价于 `supervise()` 后立即调 `wait()`）。启动期收到信号会安全中止并逆序回滚已启动插件；运行期遇到任何插件终局故障或 Fabric 核心协程异常退出时，触发 `plugin failed terminally: ...` 完整停机并以非零状态码退出交由宿主机拉起。

信号停机期间若收到**第二次信号**，立即调 `std::process::exit(1)` 强制终止（不刷残余异步日志缓冲，排查停机卡死以 Prometheus 最后抓取的 `/metrics` 与编排器耗时记录为准）。

完整优雅停机按 9 个阶段有序推进，严控在 30 秒容器默认终止窗口之内：

```mermaid
flowchart LR
    p0["阶段 0：SIGTERM 摘流等待 (5s)"] --> p1["阶段 1-7：Plugin 排空与释放 (12s 绝对预算)"]
    p1 --> p2["阶段 8：Fabric 收尾 (3s)"] --> p3["Runtime 阻塞池兜底 (2s)"]
    p3 --> p4["总计 <= 22s（30s 窗口留 8s 余量）"]
```

0. **摘流缓冲（仅 SIGTERM 触发）**：`/readyz` 立即翻为 503 `draining`，但业务端口继续正常接纳请求达 `server.shutdown.drain_delay`（默认 5 秒，设 `0s` 跳过），等入口负载均衡器摘除本节点流量（SIGINT 与代码调 `shutdown()` 直接跳过此步）。
1. **关闭外部准入**：新 HTTP 请求回 503，广播 `work_intake=false` 退出 Task 与 dispatch 候选集（陈旧路由到达接收侧回 `Closed` 触发上游改投），Resident 暂保承载以服务上游在途请求。
2. **全图逆序 `begin_drain`**：所有插件关闭新工作入口（Resident 停止新冷激活与接管），不阻塞等待。
3. **传输层并发排空**：HTTP 排空窗口（`server.shutdown.http_drain`，默认 5s）与长连接窗口（`server.shutdown.connection_drain`，默认 3s）同时起算。HTTP/2 发 GOAWAY，SSE 主动发 `kxed.drain` 正常结束，流式 gRPC 在窗口末尾发 `CANCELLED`（计 `kxed_http_grpc_stream_drain_cancel_total`）；到期未完的长连接 WebSocket 发送 `Close(1012, "service_restart")` 引导客户端重连其他节点，停机计数分别记入 `kxed_shutdown_reject_total`、`kxed_shutdown_cancel_total` 与 `kxed_shutdown_redirect_total`。
4. **Task 根门控关闭**：停止从数据库领取新任务与扫描 Cron，允许本机已领在途任务图跑完子任务与结算。
5. **Task 执行排空**：在 12 秒共享预算内等待本机在途任务完成，到期取消协程并释放配额；持久任务保持未完成状态留在库中等待其他节点按租约恢复，绝不因停机误标为取消。
6. **Mailbox 与 Resident 排空**：清理远程消息通道，随后 Resident 撤销 `resident_hosting`、以 `Shutdown` 停用落盘全部激活实体，并向对端回复交接握手。
7. **全图逆序 `shutdown`**：所有上游异步工作归零后，依次释放 Presence（限时 1s 流式发 Evict 与最终 `Empty` 快照，遇已崩溃对端自动放弃计 `kxed_presence_final_snapshot_abandon_total` 而不卡死退出）、Event、数据库连接池与自定义状态。
8. **底座与阻塞池兜底**：`FabricKernel` 用独立 3 秒预算关闭全网状会话与 gossip；最后 `#[kxed::main]` 对多线程 Tokio 运行时执行至多 2 秒的 `shutdown_timeout` 回收残余文件读取阻塞线程。

**进程总终止预算核算**：5 秒摘流等待、12 秒 Plugin 生命周期、3 秒 Fabric 收尾与这 2 秒共 22 秒，30 秒部署窗口仍留 8 秒调度余量；EC2 systemd、Docker Compose 与 Kubernetes 部署清单均对齐这一 30 秒窗口（无需额外配置 Kubernetes `preStop` sleep）。

---

## 14. 可观测性

配置独立运维端口 `server.management.bind` 后，节点额外暴露只读自省端点 `GET /stat`（加 `?cluster=1` 由当前节点在 2 秒期限内并发采集全集群存活成员快照，并发重入回 429，与 `/metrics` 共用 `HTTP_SCRAPE_CAPACITY` 信号量），以及长任务预排空控制端点 `GET /drain/tasks`（查询 `{"draining", "in_flight"}`）与 `POST /drain/tasks`（停止领取新任务与 Cron 触发并激活在途任务 `drain_token`；未启用 `TaskPlugin` 时安全返回 `{"draining": false, "in_flight": 0}`）。

`GET /metrics` 始终输出带完整 `# HELP` 与 `# TYPE` 的核心 Prometheus 指标族（应用经 `kxed::metrics` 宏打的业务指标自动排在核心指标之后、`metrics_renderer` 追加文本之前）：

- **Runtime 与 Procedure**：`kxed_ready`、`kxed_build_info{kxed_version,app_version,hello_version,revision,kxed_revision,panic_strategy}`、`kxed_handler_panic_total`、`kxed_handler_slow_polls_total{surface}`、`kxed_log_line_drop_total`、`kxed_error_report_drop_total`、`kxed_dispatch_schema_mismatch_total`、`kxed_procedure_calls_total` 与 `kxed_procedure_stream_frames_total`。
- **连接与 HTTP 请求**：连接池 `kxed_connection_*` 与监听 `kxed_listener_error_total`；HTTP 请求 `kxed_http_request_*`、`kxed_http_responses_total`、`kxed_http_handler_timeout_total`、`kxed_http_request_duration_seconds`（1024 路由模板上限，溢出归 `overflow`）及运维通道 `kxed_http_operation_*`。
- **Task 与 Cron**：队列水位 `kxed_task_ready_*`、`scheduled_*`、`running_items`、`roots`、`children`、`results_*`；执行统计 `kxed_task_start_total`、`terminal_total`、`reject_total`、`attempt_total`、`panic_total`、`duration_seconds`、`queue_wait_seconds`；存储健康 `kxed_task_storage_*` 与未认领记录 `kxed_task_unregistered_name_records`；定时调度 `kxed_task_cron_*`。
- **Fabric、Presence、Event 与 Resident**：传输信用与会话 `kxed_fabric_*`（含峰值节点 `kxed_fabric_peak_live_nodes`，缩容后可调 `Running::reset_fabric_peak_live_nodes()` 复位）、PSK 轮换 `kxed_fabric_psk_accept_total`、放置探针 `kxed_fabric_placement_*`；在线路由 `kxed_presence_*` 与房间广播 `kxed_topic_*`；事件扇出 `kxed_event_*`；有状态实体 `kxed_resident_*` 与放置门控 `kxed_placement_*`。
- **可选界面、官方插件与 TLS**：开启对应 feature 时分别输出 `kxed_livecell_*`、`kxed_security_*`、`kxed_session_*`、`kxed_auth_*`、`kxed_authz_*`、`kxed_i18n_*`、多节点进程内存储分裂告警 gauge（`kxed_security_rate_limit_process_local_clustered`、`kxed_session_store_degraded`、`kxed_cache_degraded`）以及证书过期时间戳 `kxed_tls_certificate_expiry_timestamp_seconds`（标签全集见 [DESIGN 第 18.2 节](DESIGN.md#182-metrics)）。

#### Task 指标的计数口径

跨节点求和即可得到集群全局精确任务统计：

- **执行尝试与耗时直方图**：`attempt` 计每次实际运行（含重试前失败）；`kxed_task_duration_seconds` 统计从接纳到终态的完整墙钟秒数，`kxed_task_queue_wait_seconds` 统计 Normal 任务从到期可跑到被 worker 领走的实际排队等待秒数（桶边界覆盖 `5ms..3600s`）。
- **终态唯一次数 `kxed_task_terminal_total`**：持久模式下仅在存储层 `finish` 提交胜出时记 1 次，租约丢失、停机让出与直接库内取消（另计 `kxed_task_cancel_total`）均不重复记终态；`Map/MapReduce` 图任务另以 `kxed_task_graph_phase_*` 分阶段记录 `prepare|map|children|reduce|settle` 耗时。

#### Plugin 健康与运行时日志

- **依赖探测软摘除**：Redis 与 SeaORM 后台健康检查连续失败达阈值（默认 3 次）时置 `not_ready_soft`，使 `/readyz` 返回 503 且 `kxed_plugin_ready = 0`，但不关闭进程准入；探测恢复自动回置为 1。
- **零载荷隐私日志纪律**：框架自身输出的所有网络、Task、Event、Resident 与 panic 日志仅包含结构化元字段（`category`、`status`、`protocol`、`request_id`、`TaskId` 与源码 `location`），**绝不打印请求体、任务载荷、uid 原文、`AppErr` 业务文本或 panic 字符串**。

#### 启动提示与协议错误分级

进程启动期针对常见安全与环境隐患输出单次 target `kxed::runtime` 诊断：

| 触发条件 | 级别 | 日志原文 |
|---|---|---|
| 全图就绪开始接流量 | INFO | `kxed ready`（附版本、节点 ID 与全部监听地址字段） |
| 公网端口绑在非回环地址、未装 `SecurityPlugin` 且显式开了 `allow_without_security = true` | WARN | `<key> <bind> is reachable beyond loopback without SecurityPlugin (server.http.allow_without_security = true): no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit; only server.http.max_body_bytes bounds request bodies` |
| 开启公开连接、未装 `SecurityPlugin` 但监听在回环地址 | INFO | `HTTP listener is bound to loopback without SecurityPlugin: no CSRF check, WebSocket Origin check, CORS policy, security headers or rate limit in this process; if a reverse proxy on this host serves it publicly, register SecurityPlugin (facade feature security)` |
| 装了 `SecurityPlugin` 绑在回环但 `trusted_proxy.policy` 仍为 `unset` | WARN | `HTTP listener is bound to loopback while security.trusted_proxy.policy is unset: if a reverse proxy on this host serves it, every client shares the proxy IP and one rate-limit bucket; set it to "forwarded_headers" when that proxy sets X-Forwarded-For, or "peer" when clients connect directly` |
| 关闭公开连接的后台进程把 HTTP 探针端口绑到了通配或公网地址 | WARN | `this process has server.public.enabled = false but its HTTP listener is bound to a wildcard or public address: /metrics, /healthz and /readyz are served there without authentication; bind it to loopback or a private network address, or probe server.management.bind instead` |
| 使用 `panic = "abort"` 编译 | WARN | 见[第 4 节](#4-入站执行模型) |
| Linux glibc 环境未设置 `MALLOC_ARENA_MAX` | INFO | `MALLOC_ARENA_MAX is not set; glibc creates up to 8 malloc arenas per core, set it (for example to 2) to bound resident memory` |

长连接与数据报协议无 HTTP 响应状态码承载错误（HTTP 未出响应前断连计入 `kxed_http_request_abandon_total{reason="client_gone|shutdown_abort"}`），统一按下表分级限频记日志：

| 协议与错误来源 | 对应状态码 | 日志级别与限频计数 | 结构化字段 |
|---|---|---|---|
| WS 入站超限/协议违规/坏 UTF-8；TCP 解码失败或半帧断开；WS/TCP/UDP handler 返回 4xx | 400 / 4xx | `DEBUG`（TCP codec 若给 5xx 则升为 `ERROR`） | `category="client_error"`、`lifecycle="finished" \| "decode"` |
| WS / TCP / UDP handler 返回非 503 的 5xx | 5xx | `ERROR`（每协议每 30s 一条附 `suppressed`，计 `kxed_protocol_error_total`） | `category="app_error"`、`lifecycle="finished"` |
| WS / TCP / UDP handler 返回 503 过载拒绝 | 503 | `WARN`（每 30s 一条，计 `kxed_protocol_busy_total`） | `category="overload"`、`lifecycle="finished"` |
| 远端 Tell 被本机邮箱拒收 / 慢读连接满 120s 被驱逐 | `Reject` / 无 | `WARN`（拒收每 30s 一条；驱逐计 `kxed_connection_stall_evict_total`） | `kind`、`reject` / `status="evicted"` |
| 自定义 TCP codec `encode` 失败；任意协议或 `#[dispatch]` handler（含析构）panic | 500 / 504 | `ERROR`（panic 计 `kxed_handler_panic_total`，不拆毁 Fabric Session） | `category="panic"`、`location` |
| 单次写出卡顿超 60s（或 HTTP `write_idle_timeout`）/ 终止后 1s 排空超时 | 无 | `WARN`（计 `kxed_connection_write_timeout_total{phase="write"\|"drain"}` 并关 socket） | `category="io" \| "timeout"`、`handler="writer"` |
| WS/TCP 对端正常离开（`recv` 回 `None`）/ TCP 写遇对端断开 / UDP 远端不可达 | 无 | 对端正常离开不记日志；后两者记 `DEBUG`（UDP 本端错误每 30s 记 `WARN`） | `handler="writer"` |
| 监听套接字 `accept` / `recv` 遇本机句柄耗尽（`EMFILE` / `ENOBUFS`） | 无 | `ERROR`（计 `kxed_listener_error_total`，休眠 1 秒后自愈重试不退出监听） | `status="retrying"`、`handler="listener"` |
| WebSocket 写协程丢弃未过出站校验的帧 | `Reject` 状态码 | 4xx 记 `WARN`，5xx 记 `ERROR` | `category="validation"`、`lifecycle="encode"` |

#### panic hook 的作用域

`App::start` 与 `App::run` 安装进程级 panic hook：凡发生在 HTTP/WS/TCP/UDP handler（含 Future 析构）、TCP codec、`#[dispatch]`、Event、Task（Normal/Map/Reduce）与 Resident 生命周期回调作用域内的 panic，均由框架拦截脱敏记录源码行号，不向 stderr 倾倒 panic 原文；作用域之外（如业务自行 `tokio::spawn` 的野生协程）的 panic 仍透传给原默认 hook。

#### 告警规则与抓取边界

配套 Prometheus 告警规则分四个文件维护在 [`deploy/observability/README.md`](../deploy/observability/README.md)，Grafana 面板位于 [`grafana-kxed.json`](../deploy/observability/grafana-kxed.json)。所有生产部署模板均在入口反向代理屏蔽 `/metrics`，仅允许从本机回环或私网 Pod IP 抓取。

---

## 15. 安全和部署示例

网络加密与安全责任边界（完整威胁模型与密钥轮换见 [`SECURITY.md`](../SECURITY.md) 与 [`FABRIC-TRANSPORT.md`](../crates/runtime/docs/FABRIC-TRANSPORT.md#安全与可观测性)）：

- **集群私网双向加密**：Fabric TCP 采用 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手与前向保密记录层，gossip UDP 逐包使用 AES-256-GCM 认证防重放；监听或广播地址离开回环时强制要求配置至少 32 字节的 `fabric.psk`，部署侧同时用安全组或 NetworkPolicy 将 `7900/tcp` 与 `7901/udp` 收敛在应用私网内。
- **应用层纵深防御分工**：框架内置配额与官方安全插件负责抵御协议洪水、CSRF、跨源劫持与暴力破解，不能替代业务自身的密钥托管、自定义 TCP/UDP 协议握手鉴权、参数语义校验与原生 SQL 租户过滤。

仓库提供四套与 `examples/full-backend` 联动的开箱部署清单，并支持随时零代码改回单机 `N=1`（清空 `fabric.seeds` 且关闭 `fabric.discovery.mode` 保留单副本与原 Task 数据库，在途任务与 Cron 游标无缝续跑）：

- **[`deploy/ec2`](../deploy/ec2/README.md)**：systemd 单元、NGINX / Caddy 反向代理、私网广播与四层端口隔离。
- **[`deploy/compose`](../deploy/compose/README.md)**：单机 `N=1`、前后台角色拆分及 PostgreSQL + Redis 全栈编排。
- **[`deploy/k8s`](../deploy/k8s/README.md)**：Kustomize 编排、Gateway API 四层/七层路由与两阶段平滑缩容（仓库维护者本地验证仅限显式指定 `--context orbstack`）。
- **[`deploy/observability`](../deploy/observability/README.md)**：指标抓取拓扑、Prometheus 规则与看板。

---

## 16. 完成和验收

框架每次修改达到可交付状态必须同时通过以下九项硬性验收标准：

1. **代码形状门禁（`cargo xtask code-shape`）**：单个源码文件不超过 350 物理行，连续注释不超过 3 行，严禁在 `crates/core/src/testing/limits.rs` 之外私自重定义测试超时常量。
2. **工作区基础编译与静态检查**：根工作区 `cargo fmt`、严格 Clippy、全量单元测试与 `rustdoc` 全部 PASS。
3. **外部独立打包消费验证（package gate）**：全部库 crate 成功打出 `.crate` 归档，并在仓库外独立编译运行「仅依赖 `kxed = "=0.0.19-alpha"` 默认门面」与「直接组合 `kxed-core` + `kxed-plugins`」两类真实消费者工程。
4. **全量示例构建与场景覆盖**：[`examples/README.md`](../examples/README.md) 登记的所有示例全部构建通过，覆盖信号优雅退出、四大协议、三种 Task 模式、自定义分帧、插件逆序停机与缺密钥 fail-closed 拦截。
5. **跨进程真实故障演练**：`cargo xtask task-cluster-smoke` 与三大存储适配器完整覆盖双进程跨节点查询取消、检查点续跑、SIGSTOP/SIGKILL 租约接管 fencing 与 Cron 调度移交。
6. **前端脚本打包一致性与会话重挂**：`crates/livecell` 经 `vp check`、`vp test`、`vp run bundle` 重建后与提交的 `assets/` 逐字节一致；`livecell-cluster-smoke` 通过双进程 Pinned 转发与 owner SIGKILL 快照幂等重挂。
7. **多进程压测与延迟门禁**：release 构建下的 Fabric 门禁及 `N >= 10` 真实操作系统进程编排全面达标 [`BENCH.md`](../benchmark/docs/BENCH.md)。
8. **部署清单静态校验与零漏洞审计**：`deploy/` 通过 Compose、EC2、Kustomize 与入口隔离静态 QA；根锁文件、`fuzz/Cargo.lock` 与 `third_party/` 补丁合成锁文件三次 `cargo audit` 零忽略、零漏洞（见 [`SECURITY.md`](../SECURITY.md)）。
9. **文档与实现零漂移**：[`DESIGN.md`](DESIGN.md)、[`MODEL.md`](MODEL.md)、[`BENCH.md`](../benchmark/docs/BENCH.md)、[`LAYOUT.md`](LAYOUT.md) 与本规格通过 `cargo xtask docs-check` 全量核验。
