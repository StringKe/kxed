# 官方插件

## 快速接入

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

## Integration Plugin

表中 feature 由[主包](../../kxed/Cargo.toml)提供。注册多个插件可参考 [plugin-stack](../../../examples/plugin-stack/README.md)。

### 身份与安全

| 插件 | feature | 用途 |
| --- | --- | --- |
| [认证（`auth`）](AUTH-README.md) | `auth`、`auth-session`、`auth-oauth`、`auth-passkey`、`auth-otp`、`auth-sync` | [登录凭据](AUTH.md)、[Cedar 授权](AUTHZ.md)、[一次性验证码](OTP.md) |
| [会话（`session`）](SESSION.md) | `session`、`session-redis`、`session-sql`、`session-lease` | Cookie、表单回显、CSRF 和[设备租约](DEVICE-LEASE.md) |
| [安全（`security`）](SECURITY.md) | `security`、`security-redis` | 请求限流、来源检查和安全响应头 |
| [客户端识别（`client_meta`）](DEVICE.md) | `client-meta-device`、`client-meta-ip`、`client-meta-update` | 设备识别与 [IP 归属地](IP.md) |

### 数据与文件

| 插件 | feature | 用途 |
| --- | --- | --- |
| [数据库（`seaorm`）](SEAORM.md) | `seaorm-sqlite`、`seaorm-postgres`、`seaorm-mysql` | 连接池、事务、迁移与租户隔离 |
| [Redis（`redis`）](REDIS.md) | `redis` | 供业务和其他插件共享 Redis 或 Valkey 连接 |
| [缓存（`cache`）](CACHE.md) | `cache`、`cache-sql`、`cache-redis`、`cache-http` | 缓存数据或响应，按键互斥、去重 |
| [检索（`search`）](SEARCH.md) | `search` | 全文检索与[索引同步](SEARCH-SYNC.md) |
| [分析（`analytics`）](ANALYTICS.md) | `analytics`、`analytics-clickhouse`、`analytics-lake` | 聚合查询与只读 SQL |
| [对象存储（`object-store`）](OBJECT-STORE.md) | `object-store`、`object-store-tus` | 本地或 S3 文件上传、下载与续传 |

### 业务规则与数据处理

| 插件 | feature | 用途 |
| --- | --- | --- |
| [状态机（`state-machine`）](STATE-MACHINE.md) | `state-machine`、`state-machine-redis`、`state-machine-sql` | 检查并持久化状态变更 |
| [共识（`consensus`）](CONSENSUS.md) | `consensus` | 通过 Raft 在多个节点复制状态 |
| [预聚合（`rollups`）](ROLLUPS.md) | `rollups` | 按时间段增量统计和回填 |
| [批量写入（`batch-ingest`）](BATCH-INGEST.md) | `batch-ingest`、`batch-ingest-redis` | 聚合高频写入，隔离失败记录 |
| [待发消息（`outbox`）](DOMAIN-EVENTS.md) | `outbox`、`outbox-sql` | 在事务提交后投递，失败重试 |

### 通知与外部服务

| 插件 | feature | 用途 |
| --- | --- | --- |
| [通知（`notify`）](NOTIFY.md) | `notify`、`notify-webpush`、`notify-fcm` | 站内信和多渠道推送 |
| [邮件（`mail`）](MAIL.md) | `mail`、`mail-imap`、`mail-pop3` | SMTP 发信，IMAP 或 POP3 收信 |
| [订阅补发（`reliable-push`）](RELIABLE-PUSH.md) | `reliable-push`、`reliable-push-sql`、`reliable-push-redis` | 客户端断线后按序号补发 |
| [出站 Webhook（`webhook`）](../../../examples/webhook/README.md) | `webhook`、`webhook-http`、`webhook-sql` | 对回调签名并重试失败的投递 |
| [HTTP 客户端（`http-client`）](HTTP-CLIENT.md) | `http-client` | 调用外部 HTTP 服务 |
| [应用互联（`mesh`）](MESH.md) | `mesh` | 应用间双向调用、通知和流传输 |
| [领域事件（`domain_events`）](DOMAIN-EVENTS.md) | `domain-events`、`domain-events-sql`、`domain-events-mesh` | 按业务事务发布事件，消费端去重 |

### API 与客户端

| 插件 | feature | 用途 |
| --- | --- | --- |
| [接口文档（`openapi`）](OPENAPI.md) | `openapi` | 生成 OpenAPI、AsyncAPI 和调试页 |
| [协议与客户端（`rpc`）](RPC.md) | `rpc-grpc`、`rpc-jsonrpc`、`rpc-mcp`、`rpc-ts`、`rpc-java`、`rpc-php`、`vite` | 导出 Procedure 或离线生成客户端 |

### Web 与界面

| 插件 | feature | 用途 |
| --- | --- | --- |
| [通用交付（`delivery`）](DELIVERY.md) | `delivery`、`delivery-sql` | OTA 热更新、底座发布、按需分包与吊销控制面 |
| [嵌入式 Web SSR（`web_ssr`）](WEB-SSR.md) | `web-ssr` | 基于 QuickJS-NG 与白名单 Web 标准库的进程内 SSR |
| [Livecell 宿主（`livecell`）](LIVECELL.md) | `livecell`、`livecell-sdui`、`livecell-fly` | 挂载实时页面和管理后台 |
| [Native Shell（`nsh`）](NSH.md) | `nsh`、`nsh-sql`、`nsh-ssr` | 客户端更新、静态托管和服务端渲染 |
| [模板（`templates`）](TEMPLATES.md) | `templates`、`templates-autoreload` | 用 MiniJinja 渲染 HTML |
| [多语言（`i18n`）](I18N.md) | `i18n`、`i18n-db` | 选择语言、翻译文案和校验错误 |

### 配置与调试

| 插件 | feature | 用途 |
| --- | --- | --- |
| [设置（`settings`）](SETTINGS.md) | `settings`、`settings-fly` | 管理运行时设置与[功能开关](FEATURES.md) |
| [请求调试（`inspect`）](INSPECT.md) | `inspect` | 查慢请求、SQL 耗时和告警日志 |
| [页面调试条（`debug_bar`）](DEBUG-BAR.md) | `debug-bar` | 页面嵌入式调试条与插件自报全链路 trace 聚合 |

主包还提供[复式账本](../../ledger/docs/LEDGER.md)（`ledger`）、[电子表格](SPREADSHEET.md)（`spreadsheet`）和[抽签](DRAW.md)（`utils-draw`）。

## Livecell 分层

| 模块 | feature | 用途 |
| --- | --- | --- |
| [引擎（`engine`）](../../livecell/README.md) | `livecell` | 渲染页面并同步组件状态 |
| [组件（`sdui`）](../../livecell/docs/SDUI.md) | `livecell-sdui` | 组合表单、表格和导航 |
| [后台（`fly`）](../../livecell/docs/FLY.md) | `livecell-fly`、`livecell-fly-seaorm` | [搭建多租户管理后台](../../livecell/docs/FLY-GUIDE.md) |

## 经 facade 使用

应用用 `kxed::prelude::*` 导入上下文及扩展方法。手册中的 `kxed_plugins::cache` 等子包路径，对应主包的 `kxed::plugins::cache`。可用类型以[主包导出](../../kxed/src/plugins/mod.rs)为准。

- `cluster-backends` 同时编译 Task、认证、会话、缓存、限流、状态机、补发与批量写入的 Redis 支持。运行时仍需选择后端。
- 进程内 HTTPS 的 `tls` 使用 aws-lc-rs，`tls-ring` 使用 ring。两者同开时选 aws-lc-rs。
- Redis 的 `redis-tls` 使用 aws-lc-rs，`redis-tls-ring` 使用 ring。两者同开时选 ring。认证、邮件和 Web Push 也使用 ring。

## 扩展与验证

独立宿主见 [kxed-plugins](../README.md)。自定义插件直接依赖 `kxed-core`，按[插件开发指南](../../core/docs/PLUGIN.md)测试依赖顺序、就绪和停机行为。
