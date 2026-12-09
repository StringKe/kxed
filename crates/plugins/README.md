# kxed-plugins

`kxed-plugins` 汇聚了 `kxed` 框架的全部官方插件，默认不启用任何 feature（`default = []`）。每个插件按 Cargo feature 独立开启，专属第三方依赖均通过 `optional = true` 与 `dep:` 绑定，未启用的插件不参与编译也不拉取其依赖。

- 文档与官网：[https://kxed.dev](https://kxed.dev)
- 源代码仓库：[https://github.com/StringKe/kxed](https://github.com/StringKe/kxed)
- Crates.io 主包：[https://crates.io/crates/kxed](https://crates.io/crates/kxed)

## 官方插件列表

| 模块 | Cargo feature | 说明 | 细粒度子 feature |
| --- | --- | --- | --- |
| `analytics` | `analytics` | OLAP 多维聚合 DSL、只读 SQL 防护与 ClickHouse / Lake 列式引擎 | `analytics-clickhouse`, `analytics-lake` |
| `auth` | `auth` | 身份认证、密码哈希、JWT、OAuth/OIDC 与账号体系 | `auth-session`, `auth-oauth`, `auth-redis`, `auth-sql`, `auth-sqlite`, `auth-postgres`, `auth-mysql` |
| `authz` | `authz` | 角色与权限策略校验 | 无 |
| `batch_ingest` | `batch-ingest` | 攒批写入、背压控制与失败恢复 | `batch-ingest-redis` |
| `cache` | `cache` | 进程内与分布式多级缓存（支持 Redis/Valkey 与 SQL） | `cache-redis`, `cache-sql`, `cache-http` |
| `consensus` | `consensus` | Raft 分布式共识与复制状态机（复用 `kxed-runtime::cluster_transport` 加密帧传输） | 无 |
| `device` | `device` | 从请求头识别设备、浏览器与操作系统 | `device-update` |
| `device_lease` | `device-lease` | 设备租约与在线状态续期 | 无 |
| `domain_events` | `domain-events` | 跨服务事务 Outbox/Inbox、Mesh 事件总线与历史重放 | `domain-events-sql`, `domain-events-mesh` |
| `http_client` | `http-client` | 统一 HTTP 客户端与重试超时治理 | `testing` |
| `i18n` | `i18n` | 请求语言协商与多语言文案 | `i18n-db` |
| `inspect` | `inspect` | 运行时诊断与路由检查端点 | 无 |
| `ip` | `ip` | GeoIP 查询与库热更新 | `ip-update` |
| `ledger` | `ledger` | 复式记账与不可变账本 | `ledger-sql` |
| `livecell` | `livecell` | Livecell 服务端实时界面宿主插件 | `livecell-sdui`, `livecell-fly`, `livecell-fly-seaorm`, `livecell-auth`, `livecell-security`, `livecell-object-store`, `testing` |
| `mail` | `mail` | SMTP 发信与 IMAP / POP3 收信 | `mail-imap`, `mail-pop3` |
| `mesh` | `mesh` | 多 kxed 应用跨进程/跨网段 WebSocket 双向对等互联（RPC、通知、广播、双向流与跨应用统一身份 IAM） | `mesh-iam`, `mesh-iam-sql`, `mesh-iam-redis` |
| `notify` | `notify` | 站内信、邮件、Webhook 与移动端推送通知投递 | `notify-http`, `notify-webpush`, `notify-fcm` |
| `object_store` | `object-store` | 本地与 S3 对象存储、直传与断点续传 | `object-store-multipart`, `object-store-s3`, `object-store-tus` |
| `openapi` | `openapi` | OpenAPI / AsyncAPI 文档与 Scalar 交互页 | 无 |
| `otp` | `otp` | 短信/邮件一次性验证码与一次性链接令牌 | 无 |
| `redis` | `redis` | Redis / Valkey 连接池、哨兵与集群拓扑 | `redis-tls`, `redis-tls-ring`, `redis-sentinel`, `redis-replicas`, `redis-unix-sockets` |
| `reliable_push` | `reliable-push` | 面向客户端的可靠消息推送 | `reliable-push-sql`, `reliable-push-redis` |
| `rollups` | `rollups` | 按时间分组的数据预聚合与历史回填 | 无 |
| `rpc` | `rpc-grpc`, `rpc-jsonrpc`, `rpc-mcp`, `rpc-ts`, `rpc-java`, `rpc-php`, `vite` | RPC 协议适配（gRPC / JSON-RPC 2.0 / MCP）与离线客户端代码生成（TS / Java / PHP / Vite 插件） | `rpc-grpc`, `rpc-jsonrpc`, `rpc-mcp`, `rpc-ts`, `rpc-java`, `rpc-php`, `vite` |
| `seaorm` | `seaorm` | SeaORM 数据库连接、审计、租户与乐观锁 | `seaorm-postgres`, `seaorm-mysql`, `seaorm-sqlite`, `seaorm-migration`, `seaorm-decimal`, `seaorm-time`, `seaorm-stream`, `seaorm-object-store`, `testing` |
| `search` | `search` | 全文检索与同步中继 | `search-http`, `search-elasticsearch`, `search-opensearch`, `search-meilisearch`, `search-typesense` |
| `security` | `security` | 限流、CORS、安全头与来源校验 | `security-redis` |
| `session` | `session` | 会话管理与吊销存储 | `session-redis`, `session-sql`（数据库驱动按需搭配 `seaorm-sqlite` / `seaorm-postgres` / `seaorm-mysql`） |
| `settings` | `settings` | 强类型运行时配置分组（`settings::groups`）与特性开关灰度（`settings::flags`） | `settings-fly` |
| `spreadsheet` | `spreadsheet` | 按统一模板导入与导出 CSV / XLSX 数据 | `spreadsheet-xlsx` |
| `state_machine` | `state-machine` | 持久化有限状态机与幂等流转 | `state-machine-redis`, `state-machine-sql`, `state-machine-sqlite`, `state-machine-postgres`, `state-machine-mysql` |
| `templates` | `templates` | MiniJinja 服务端模板渲染 | `templates-autoreload` |
| `webhook` | `webhook` | 出站签名 Webhook Outbox、脱敏留痕与退避重试 | `webhook-http`, `webhook-sql` |

## 使用示例

应用通常经由顶层门面 crate `kxed` 按需开启对应插件 feature；也可直接依赖 `kxed-plugins` 并精确勾选所需模块：

```toml
[dependencies]
kxed-plugins = { version = "0.0.19-alpha", features = ["auth-sqlite", "openapi", "redis"] }
```
