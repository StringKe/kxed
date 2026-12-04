# kxed-plugins

`kxed-plugins` 汇聚了 `kxed` 框架的全部 31 个官方插件，默认不启用任何 feature（`default = []`）。每个插件按 Cargo feature 独立开启，专属第三方依赖均通过 `optional = true` 与 `dep:` 绑定，未启用的插件不参与编译也不拉取其依赖。

- 文档与官网：[https://kxed.dev](https://kxed.dev)
- 源代码仓库：[https://github.com/StringKe/kxed](https://github.com/StringKe/kxed)
- Crates.io 主包：[https://crates.io/crates/kxed](https://crates.io/crates/kxed)

## 官方插件列表

| 模块 | Cargo feature | 说明 | 细粒度子 feature |
| --- | --- | --- | --- |
| `auth` | `auth` | 身份认证、密码哈希、JWT 与账号体系 | `auth-session`, `auth-sql`, `auth-sqlite`, `auth-postgres`, `auth-mysql` |
| `authz` | `authz` | 角色与权限策略校验 | 无 |
| `cache` | `cache` | 进程内与分布式多级缓存 | `cache-redis` |
| `consensus` | `consensus` | Raft 分布式共识与状态复制 | 无 |
| `device_lease` | `device-lease` | 设备租约与在线状态续期 | 无 |
| `draw` | `draw` | 可验证承诺与公平抽奖 | 无 |
| `features` | `features` | 特性开关与灰度配置 | 无 |
| `http_client` | `http-client` | 统一 HTTP 客户端与重试超时治理 | `testing` |
| `i18n` | `i18n` | 请求语言协商与多语言文案 | 无 |
| `inspect` | `inspect` | 运行时诊断与路由检查端点 | 无 |
| `ip` | `ip` | GeoIP 查询与库热更新 | `ip-update` |
| `ledger` | `ledger` | 复式记账与不可变账本 | `ledger-sql` |
| `livecell` | `livecell` | Livecell 服务端实时界面宿主插件 | `livecell-sdui`, `livecell-fly`, `livecell-fly-seaorm`, `livecell-auth`, `livecell-authz`, `livecell-security`, `livecell-object-store`, `testing` |
| `mesh` | `mesh` | 多 kxed 应用内网双向对等互联（RPC、通知、广播与双向流） | 无 |
| `notify` | `notify` | 站内信、邮件与 Webhook 通知投递 | `notify-http` |
| `object_store` | `object-store` | 本地与 S3 对象存储与直传 | `object-store-multipart`, `object-store-s3` |
| `openapi` | `openapi` | OpenAPI / AsyncAPI 文档与 Scalar 交互页 | 无 |
| `redis` | `redis` | Redis 连接池、哨兵与集群拓扑 | `redis-tls`, `redis-tls-ring`, `redis-sentinel`, `redis-replicas`, `redis-unix-sockets` |
| `reliable_push` | `reliable-push` | 面向客户端的可靠消息推送 | `reliable-push-sql`, `reliable-push-redis` |
| `rpc_grpc` | `rpc-grpc` | gRPC 协议适配与反射 | 无 |
| `rpc_java` | `rpc-java` | Java RPC 客户端代码生成 | 无 |
| `rpc_mcp` | `rpc-mcp` | Model Context Protocol (MCP) 接入 | 无 |
| `rpc_php` | `rpc-php` | PHP RPC 客户端代码生成 | 无 |
| `rpc_ts` | `rpc-ts` | TypeScript RPC 客户端代码生成 | 无 |
| `seaorm` | `seaorm` | SeaORM 数据库连接、审计、租户与乐观锁 | `seaorm-postgres`, `seaorm-mysql`, `seaorm-sqlite`, `seaorm-migration`, `seaorm-decimal`, `seaorm-time`, `seaorm-stream`, `seaorm-object-store`, `testing` |
| `search` | `search` | 全文检索与同步中继 | `search-http`, `search-elasticsearch`, `search-opensearch`, `search-clickhouse`, `search-meilisearch`, `search-typesense`, `search-lake` |
| `security` | `security` | 限流、CORS、安全头与来源校验 | `security-redis` |
| `session` | `session` | 会话管理与吊销存储 | `session-redis`, `session-sql`（数据库驱动按需搭配 `seaorm-sqlite` / `seaorm-postgres` / `seaorm-mysql`） |
| `settings` | `settings` | 强类型运行时配置分组与持久化 | `settings-fly` |
| `state_machine` | `state-machine` | 持久化有限状态机与幂等流转 | `state-machine-redis`, `state-machine-sql`, `state-machine-sqlite`, `state-machine-postgres`, `state-machine-mysql` |
| `templates` | `templates` | MiniJinja 服务端模板渲染 | `templates-autoreload` |

## 使用示例

应用通常经由顶层门面 crate `kxed` 按需开启对应插件 feature；也可直接依赖 `kxed-plugins` 并精确勾选所需模块：

```toml
[dependencies]
kxed-plugins = { version = "0.0.14-alpha", features = ["auth-sqlite", "openapi", "redis"] }
```
