# 官方插件

按要完成的任务选入口。下方[插件目录](#integration-plugin)列出主包特性与实现模块，跨包类型可从[主包导出](../../kxed/src/plugins/mod.rs)核对。

| 我要做什么 | 从哪里开始 |
| --- | --- |
| 接入登录、授权与单点登录 | [身份与安全](#身份与安全) · [OAuth 登录](OAUTH.md) · [开放平台](OAUTH-PROVIDER.md) · [跨应用授权](AUTH-SYNC.md) |
| 接数据库、缓存、文件或检索 | [数据与文件](#数据与文件) · [事务超时](SEAORM.md#带超时的事务取消与回滚确认) · [同步索引](SEARCH-SYNC.md) |
| 后台汇总、批量写入或重试投递 | [业务规则与数据处理](#业务规则与数据处理) · [通知与外部服务](#通知与外部服务) |
| 对外提供协议或生成客户端 | [API 与客户端](#api-与客户端) · [TypeScript](RPC-TS.md) · [Java](RPC-JAVA.md) · [PHP](RPC-PHP.md) |
| 渲染页面、挂载后台或发布更新 | [Web 与界面](#web-与界面) · [Livecell 分层](#livecell-分层) |
| 查一次请求或调整运行参数 | [配置与调试](#配置与调试) · [功能开关](FEATURES.md) |

## 快速接入

仓库手册跟随源码。当前源码和 `v0.0.19-alpha` 标签使用相同版本号，两者的主包特性和部分注册入口不同。已发布项目按对应标签查阅。需要本地源码、迁移旧特性或核对补丁时，先看[升级指南](../../../docs/how-to/UPGRADING.md)。

在 `Cargo.toml` 选择功能，再在应用入口注册插件。以进程内缓存为例。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["cache"] }
```

<!-- 不编译：应用入口片段，需在 kxed 应用中构建 -->
```rust,ignore
use kxed::plugins::cache::CachePlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().plugin(CachePlugin::new()).run().await
}
```

通过 [Cache 句柄](CACHE.md#cache-句柄)读写数据。多实例共享缓存时，选用 SQL 或 Redis，按手册注册对应的存储插件。

### 配置示例写在哪个文件

手册中的 `database.url`、`security.cors.allow_origins` 表示完整配置键。默认从应用的 `config` 目录读取，文件名已提供第一层键。按示例首行的文件名分别保存，避免重复写入配置段名。

| 完整键 | 配置文件 | 写入内容 |
| --- | --- | --- |
| `database.url` | `database.toml` | 直接写 `url = "sqlite://app.db?mode=rwc"` |
| `security.cors.allow_origins` | `security.toml` | 在 `[cors]` 表下写 `allow_origins = ["https://app.example.com"]` |

用 `config check` 检查字段，用 `config show` 核实实际加载的文件和生效值。环境变量覆盖、凭据文件及自定义目录见[配置来源与优先级](../../../docs/reference/CONFIGURATION.md#来源与优先级)。

## Integration Plugin

表中列出[主包特性](../../kxed/Cargo.toml)。按需选择同一行中的可选项。特性决定编译哪些实现，注册插件和配置后端决定启动哪些服务。多个插件一起使用可参考 [plugin-stack](../../../examples/plugin-stack/README.md)。

### 身份与安全

| 插件 | feature | 用途 |
| --- | --- | --- |
| [统一身份底座（`identity`）](IDENTITY.md) | `identity`、`identity-sql`、`identity-sqlite`、`identity-postgres`、`identity-mysql` | 四表主体/标识/凭据/会话内核、多 Realm、三档删除再注册策略、标准路由与存量无损升级 |
| [认证（`auth`）](AUTH-README.md) | `auth`、`auth-session`、`auth-passkey`、`auth-otp` | [登录与令牌](AUTH.md)、[Cedar 授权](AUTHZ.md)、[一次性验证码](OTP.md) |
| [认证存储](AUTH-README.md) | `auth-redis`、`auth-sql`、`auth-sqlite`、`auth-postgres`、`auth-mysql` | 选择共享会话与账号存储。SQL 需配合驱动 |
| [用第三方账号登录](OAUTH.md) | `auth-oauth` | 发起授权、校验回调、关联本地账号 |
| [提供 OAuth 与 OIDC 服务](OAUTH-PROVIDER.md) | `auth-oauth-provider` | 管理客户端、签发令牌、发布公钥和撤销状态 |
| [跨应用授权同步](AUTH-SYNC.md) | `auth-sync` | 注册应用清单、同步授权快照、向总台核验个人令牌 |
| [会话（`session`）](SESSION.md) | `session`、`session-redis`、`session-sql`、`session-lease` | Cookie、表单回显、CSRF 和[设备租约](DEVICE-LEASE.md) |
| [安全（`security`）](SECURITY.md) | `security`、`security-redis` | 请求限流、来源检查和安全响应头 |
| [客户端识别（`client_meta`）](DEVICE.md) | `client-meta`、`client-meta-device`、`client-meta-ip`、`client-meta-update` | 识别设备与 [IP 归属地](IP.md)，按需更新数据文件 |

### 数据与文件

| 插件 | feature | 用途 |
| --- | --- | --- |
| [数据库（`seaorm`）](SEAORM.md) | `seaorm-sqlite`、`seaorm-postgres`、`seaorm-mysql` | 连接池、事务、多租户与 [TiDB](SEAORM.md#tidb-建表与索引) |
| [迁移和列类型](SEAORM.md#业务表迁移) | `seaorm-migration`、`seaorm-decimal`、`seaorm-time`、`seaorm-object-store` | 为已选驱动增加迁移、数值、时间或附件支持 |
| [Redis（`redis`）](REDIS.md) | `redis`、`redis-tls`、`redis-tls-ring`、`redis-sentinel`、`redis-replicas`、`redis-unix-sockets` | 共享 Redis 或 Valkey 连接，选择传输与拓扑 |
| [缓存（`cache`）](CACHE.md) | `cache`、`cache-sql`、`cache-redis`、`cache-http` | 缓存数据或响应，按键互斥、去重 |
| [检索（`search`）](SEARCH.md) | `search`、`search-elasticsearch`、`search-opensearch`、`search-meilisearch`、`search-typesense` | 全文检索、外部引擎与[索引同步](SEARCH-SYNC.md) |
| [分析（`analytics`）](ANALYTICS.md) | `analytics`、`analytics-clickhouse`、`analytics-lake` | 聚合查询与只读 SQL |
| [对象存储（`object-store`）](OBJECT-STORE.md) | `object-store`、`object-store-tus` | 本地或 S3 文件上传、下载与续传 |

### 业务规则与数据处理

| 插件 | feature | 用途 |
| --- | --- | --- |
| [状态机（`state-machine`）](STATE-MACHINE.md) | `state-machine`、`state-machine-redis`、`state-machine-sql` | 检查并持久化状态变更 |
| [共识（`consensus`）](CONSENSUS.md) | `consensus` | 通过 Raft 在多个节点复制状态 |
| [预聚合（`rollups`）](ROLLUPS.md) | `rollups` | 按时间段增量统计和回填 |
| [批量写入（`batch-ingest`）](BATCH-INGEST.md) | `batch-ingest`、`batch-ingest-redis` | 聚合高频写入，隔离失败记录 |
| [待发消息（`outbox`）](OUTBOX.md) | `outbox`、`outbox-sql` | 自定义投递循环、租约交接、失败重试和结果核对 |

### 通知与外部服务

| 插件 | feature | 用途 |
| --- | --- | --- |
| [通知（`notify`）](NOTIFY.md) | `notify`、`notify-webpush`、`notify-fcm` | 站内信和多渠道推送 |
| [邮件（`mail`）](MAIL.md) | `mail`、`mail-imap`、`mail-pop3` | SMTP 发信，IMAP 或 POP3 收信 |
| [订阅补发（`reliable-push`）](RELIABLE-PUSH.md) | `reliable-push`、`reliable-push-sql`、`reliable-push-redis` | 客户端断线后按序号补发 |
| [Webhook（`webhook`）](WEBHOOK.md) | `webhook`、`webhook-http`、`webhook-sql` | 验签、按事件去重、签名投递与死信处理 |
| [HTTP 客户端（`http-client`）](HTTP-CLIENT.md) | `http-client` | 调用外部 HTTP 服务 |
| [应用互联（`mesh`）](MESH.md) | `mesh` | 应用间双向调用、通知和流传输 |
| [领域事件（`domain_events`）](DOMAIN-EVENTS.md) | `domain-events`、`domain-events-sql`、`domain-events-mesh` | 按业务事务发布事件，消费端去重 |
| [CloudFront 多租户（`cloudfront`）](CLOUDFRONT.md) | `cloudfront` | 管理 CloudFront 多租户分配的租户：建租户、切换参数、托管证书、连接组与清缓存 |
| [DNS 记录与核验（`dns`）](DNS.md) | `dns`、`dns-verify` | 向 Cloudflare、Route53、阿里云写入带 owner 标记的 DNS 记录，逐跳核验 CNAME 链 |
| [AWS SigV4 签名（`aws_sigv4`）](DNS.md) | `aws-sigv4` | 通用 AWS 请求签名器，可调用 CloudFront、Route53 等接口 |

### API 与客户端

| 插件 | feature | 用途 |
| --- | --- | --- |
| [接口文档（`openapi`）](OPENAPI.md) | `openapi` | 生成 OpenAPI、AsyncAPI 和调试页 |
| [协议与客户端（`rpc`）](RPC.md) | `rpc-grpc`、`rpc-jsonrpc`、`rpc-mcp` | 通过 [gRPC](RPC-GRPC.md)、[JSON-RPC](RPC-JSONRPC.md) 或 [MCP](RPC-MCP.md) 调用 Procedure |
| [离线生成客户端](RPC.md#离线客户端代码生成与-vite-集成) | `rpc-ts`、`rpc-java`、`rpc-php`、`vite` | 用同一份过程描述生成客户端，开发时接入 [Vite](VITE.md) |

### Web 与界面

| 插件 | feature | 用途 |
| --- | --- | --- |
| [通用交付（`delivery`）](DELIVERY.md) | `delivery`、`delivery-sql` | OTA 热更新、底座发布、按需分包与吊销控制面 |
| [嵌入式 Web SSR（`web_ssr`）](WEB-SSR.md) | `web-ssr` | 基于 QuickJS-NG 与白名单 Web 标准库的进程内 SSR |
| [按主机名挂载站点（`site_mount`）](SITE-MOUNT.md) | `site-mount` | 按 Host 从对象存储提供站点产物，运行期切换版本并替换 HTML 占位 |
| [Livecell 宿主（`livecell`）](LIVECELL.md) | `livecell`、`livecell-sdui`、`livecell-fly`、`livecell-object-store` | 挂载实时页面与管理后台，接入文件存储 |
| [Native Shell（`nsh`）](NSH.md) | `nsh`、`nsh-sql`、`nsh-ssr` | 客户端更新、静态托管和服务端渲染 |
| [模板（`templates`）](TEMPLATES.md) | `templates`、`templates-autoreload` | 用 MiniJinja 渲染 HTML |
| [多语言（`i18n`）](I18N.md) | `i18n`、`i18n-db`、`i18n-delivery` | 选择语言、翻译文案和校验错误，向客户端发布文案 |

### 配置与调试

| 插件 | feature | 用途 |
| --- | --- | --- |
| [设置（`settings`）](SETTINGS.md) | `settings`、`settings-fly` | 管理运行时设置与[功能开关](FEATURES.md) |
| [请求调试（`inspect`）](INSPECT.md) | `inspect` | 查慢请求、SQL 耗时和告警日志 |
| [页面调试条（`debug_bar`）](DEBUG-BAR.md) | `debug-bar` | 按查看者权限在页面检查请求、SQL、渲染与日志 |

主包还提供[复式账本](../../ledger/docs/LEDGER.md)（`ledger`、`ledger-sql`）、[电子表格](SPREADSHEET.md)（`spreadsheet`、`spreadsheet-xlsx`）和[抽签](DRAW.md)（`utils-draw`）。

## Livecell 分层

| 模块 | feature | 用途 |
| --- | --- | --- |
| [引擎（`engine`）](../../livecell/README.md) | `livecell` | 渲染页面并同步组件状态 |
| [组件（`sdui`）](../../livecell/docs/SDUI.md) | `livecell-sdui` | 组合表单、表格和导航 |
| [后台（`fly`）](../../livecell/docs/FLY.md) | `livecell-fly`、`livecell-fly-seaorm` | [搭建多租户管理后台](../../livecell/docs/FLY-GUIDE.md) |

## 经 facade 使用

通过 `kxed::prelude::*` 导入应用上下文和常用扩展方法。手册里的 `kxed_plugins::cache` 对应主包的 `kxed::plugins::cache`。子包的部分底层接口只在直接依赖时可见，按[主包实际导出](../../kxed/src/plugins/mod.rs)选择导入路径。

### 特性已开启但运行时取不到句柄

1. 核对特性是否开在实际运行的应用包。存储扩展还需要选择数据库驱动或 Redis 连接方式。
2. 检查应用构建链上的 `.plugin(...)`。确认消费插件与它依赖的存储都已注册。应用可用的配置段见[配置参考](../../../docs/reference/CONFIGURATION.md)。
3. 核对实际运行进程和存储。内存状态只在实例内有效，需要跨实例读取时选择共享后端。

- `cluster-backends` 同时编译 Task、认证、会话、缓存、限流、状态机、补发与批量写入的 Redis 支持。运行时仍需选择后端。
- 进程内 HTTPS 的 `tls` 使用 aws-lc-rs，`tls-ring` 使用 ring。两者同开时选 aws-lc-rs。
- Redis 的 `redis-tls` 使用 aws-lc-rs，`redis-tls-ring` 使用 ring。两者同开时选 aws-lc-rs。认证、邮件和 Web Push 也使用 ring。

## 扩展与验证

独立宿主见 [kxed-plugins](../README.md)。自定义插件直接依赖 `kxed-core`，按[插件开发指南](../../core/docs/PLUGIN.md)测试依赖顺序、就绪和停机行为。
