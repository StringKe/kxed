# 能力全景

[参考手册](README.md)

按「我要做什么」找 kxed 已有的能力。先在这里定位，再读链到的手册。编译开关和插件注册见[能力与 Cargo 特性](CAPABILITIES.md)，括号里是主包特性名。插件用 `App::plugin` 注册，只开特性不会启动服务。

最常用的能力先看[意图对照](INTENT-INDEX.md)。后台页面与组件看 [Fly](../../crates/livecell/docs/FLY.md) 和 [SDUI](../../crates/livecell/docs/SDUI.md)。锁、缓存、出站请求、对象存储、数据库与迁移看[插件清单](../../crates/plugins/docs/README.md)，任务与定时看 [Task 与 Cron](../../crates/runtime/docs/TASK.md)，跨实例长任务租约看 [`WorkerLease`](../../crates/plugins/docs/SEAORM.md#分布式任务租约)。

## 整页前端与服务端渲染

用于编辑器、画布、拖拽搭建、试玩页这类表单和表格拼不出来的界面，以及需要首屏 HTML 的页面。

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 后台里嵌一个自己构建的前端页面、iframe 整页 | `FrontendPage`、`Panel::frontend_page` | [自定义前端页面](../../crates/livecell/docs/FLY.md#自定义前端页面) |
| 后台自定义页面、用 Rust 组合积木 | `PageContract`、`Panel::fly_page`、`PageGrid` | [Fly](../../crates/livecell/docs/FLY.md) |
| 前端框架 SSR、同构首屏 | `WebSsrPlugin`、`SsrRenderer`（`web-ssr`） | [Web SSR](../../crates/plugins/docs/WEB-SSR.md) |
| 服务端渲染 HTML 模板、错误页 | `TemplatesPlugin`、`AppCtxTemplates::render_template`（`templates`） | [模板](../../crates/plugins/docs/TEMPLATES.md) |
| 在 Rust 里写类型安全的 HTML | `kxed::view`（`view`） | [视图](../../crates/view/README.md) |
| 接构建工具、热更新、指纹资源 | `vite plugin` 命令（`vite`） | [Vite](../../crates/plugins/docs/VITE.md) |

不要手写：iframe 页面的鉴权与 CSRF 桥、嵌入式 JS 运行时、HTML 字符串拼接。

## 站点、域名与公开页面

用于官网、落地页、按域名区分的多站点。

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 按 Host 分路由、通配子域名 | `Router::host`、`Router::host_pattern` | [站点](../../crates/web-site/README.md) |
| 某域名免登录、独立语言或模板 | `SitePolicy`、`Router::with_site_policy` | [按域名隔离登录策略](../../crates/web-site/README.md#按域名隔离登录策略) |
| 从对象存储按域名发布静态站、切版本 | `SiteMountPlugin`（`site-mount`） | [站点挂载](../../crates/plugins/docs/SITE-MOUNT.md) |
| meta、Open Graph、sitemap、robots、PWA 清单 | `PageHead`、`AssetManifest` | [站点](../../crates/web-site/README.md) |
| 写 DNS 记录、核验 CNAME | `DnsRecordClient`、`DnsVerifier`（`dns`、`dns-verify`） | [DNS](../../crates/plugins/docs/DNS.md) |
| CDN 分配租户、清缓存 | `CloudFrontClient`（`cloudfront`） | [CloudFront](../../crates/plugins/docs/CLOUDFRONT.md) |

不要手写：按 Host 判断的中间件、sitemap 拼接、DNS 与 CDN 的请求签名。

## 客户端、桌面壳与小游戏

仓库的 `clients/` 放现成的 TypeScript 包和 Rust 宿主。安装与版本见 [npm 包接入](../how-to/NPM-PACKAGES.md)。

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 前端查询、写入、订阅后端，PWA 安装与更新 | `@kxed/solid` 的 `createRpcQuery`、`createRpcMutation`、`createRpcStream` | [solid](../../clients/solid/README.md) |
| 前端多语言文案、在线换文案 | `@kxed/fluent` 的 `createFluentI18n` | [fluent](../../clients/fluent/README.md) |
| 游戏时钟、音频、宿主桥 | `@kxed/game-core` 的 `createMasterClock`、`createGameBridge` | [小游戏](../../clients/game/README.md) |
| 画布舞台、素材分包、倒计时与加载界面 | `@kxed/game-pixi`、`@kxed/game-web` | [小游戏](../../clients/game/README.md) |
| 打桌面包（已有 Tauri 工程） | `kxed-tauri` | [tauri](../../clients/tauri/README.md) |
| 自管窗口、iOS 或 Android WebView | `kxed-webview` | [webview](../../clients/webview/README.md) |
| 已有 Capacitor 移动端工程 | `@kxed/capacitor` 的 `initCapacitorShell` | [capacitor](../../clients/capacitor/README.md) |
| 原生宿主的身份、资源热更新与回滚 | `kxed-client-core` 的 `ClientHost`、`OtaManager` | [core](../../clients/core/README.md) |
| 嵌入第三方子应用 | `createSubAppHost`、`createSubAppBridge` | [嵌入子应用](../../clients/solid/README.md#嵌入子应用) |
| 版本发布、灰度、吊销 | `DeliveryPlugin`（`delivery`） | [交付](../../crates/plugins/docs/DELIVERY.md) |
| Native Shell 应用 | `NshPlugin`（`nsh`） | [NSH](../../crates/plugins/docs/NSH.md) |

不要手写：RPC 请求封装、断线重连、服务端时间校准、更新包验签。

## 生成调用方与对外协议

一份 `Procedure` 声明可以同时给浏览器、其他语言和工具调用。

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 生成 TypeScript、Java、PHP 客户端 | `rpc ts`、`rpc java`、`rpc php` 命令 | [客户端](../../crates/plugins/docs/RPC.md) |
| OpenAPI、AsyncAPI、调试页 | `OpenApiPlugin`（`openapi`） | [OpenAPI](../../crates/plugins/docs/OPENAPI.md) |
| JSON-RPC 服务端与客户端 | `JsonRpcPlugin`（`rpc-jsonrpc`） | [JSON-RPC](../../crates/plugins/docs/RPC-JSONRPC.md) |
| 把接口开放给 AI 工具（MCP） | `McpPlugin`（`rpc-mcp`） | [MCP](../../crates/plugins/docs/RPC-MCP.md) |
| gRPC | `GrpcProceduresPlugin`（`rpc-grpc`） | [gRPC](../../crates/plugins/docs/RPC-GRPC.md) |

不要手写：接口类型定义、第二套鉴权入口。

## 登录、身份与单点登录

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 账号密码登录、会话、个人访问令牌 | `AuthPlugin`、`PersonalAccessTokens`（`auth`） | [认证](../../crates/plugins/docs/AUTH.md) |
| 多身份合一、游客转正、注销后再注册 | `IdentityPlugin`（`identity`） | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| 第三方账号、Apple、Telegram 登录 | `OAuthClient`（`auth-oauth`） | [OAuth 登录](../../crates/plugins/docs/OAUTH.md) |
| 自己做授权服务器、OIDC、SSO 总台 | `OAuthProviderPlugin`（`auth-oauth-provider`） | [授权服务器](../../crates/plugins/docs/OAUTH-PROVIDER.md) |
| 多应用统一分配权限 | `AuthSyncHub`、`AuthSyncSpoke`（`auth-sync`） | [跨应用授权](../../crates/plugins/docs/AUTH-SYNC.md) |
| 多个后台共享一套登录 | 子站没有账号表时用 `FlyAccountPlugin::stateless_spoke`，其余用 `[accounts.sso]` 配置 | [共享登录](../../crates/plugins/docs/LIVECELL-HOST.md#多个后台共享登录) |
| 多应用切换器权限与防通配校验 | `app_access_policies`、`scoped_app_admin_policies`、`assert_no_wildcard_app_access` | [单点登录与应用切换](../how-to/FLY-SSO.md#在侧栏显示其他应用) |
| 短信或邮件验证码、一次性链接 | `OtpPlugin`（`auth-otp`） | [OTP](../../crates/plugins/docs/OTP.md) |
| 两步验证、通行密钥 | `AppCtxAuth::totp_setup`（`auth`、`auth-passkey`） | [接入认证](../../crates/plugins/docs/AUTH-SETUP.md) |
| 角色、权限、按对象授权 | `CedarAuthorizer`（`auth`） | [授权](../../crates/plugins/docs/AUTHZ.md) |

不要手写：密码哈希、TOTP、JWT 验签、权限判断的 if 链。

## 多租户

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 业务表按租户隔离 | `#[kxed::tenant]` | [多租户作用域](../../crates/plugins/docs/SEAORM.md#多租户作用域) |
| 从请求取可信租户、核对路径里的租户 | `CurrentTenant`、`tenant_route` | [认证](../../crates/plugins/docs/AUTH.md) |
| 多租户后台 | Fly 的 `Panel` 与 `TenantsResource` | [Fly](../../crates/livecell/docs/FLY.md) · [示例](../../examples/fly-tenant/README.md) |

不要手写：每条查询里的 `tenant_id` 过滤。

## 通知、邮件与推送

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 站内信、铃铛、多渠道通知 | `NotifyPlugin`、`Notification`、`AppCtxNotify::notify`（`notify`） | [通知](../../crates/plugins/docs/NOTIFY.md) |
| 短信选路、浏览器与手机推送 | `SmsRouter`、`WebPushChannel`、`FcmChannel` | [通知](../../crates/plugins/docs/NOTIFY.md) |
| 发邮件、收邮件 | `MailPlugin`、`AppCtxMail::mailer`（`mail`、`mail-imap`） | [邮件](../../crates/plugins/docs/MAIL.md) |
| 通知失败记录与渠道状态后台页 | `NotifyDeadLettersResource`、`NotifyChannelsResource` | [通知](../../crates/plugins/docs/NOTIFY.md) |

不要手写：通知表、投递重试队列、未读计数。

## 应用之间与实时消息

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 应用调应用、内网 RPC、广播 | `MeshPlugin`、`MeshClient`（`mesh`） | [Mesh](../../crates/plugins/docs/MESH.md) |
| 跨应用多级委托与归属作用域校验 | `MeshPeerClient::on_behalf_of`、`MeshDelegationGrant`、`MeshCaller::resolve_scope`（`mesh`） | [Mesh](../../crates/plugins/docs/MESH.md) |
| 跨服务业务事件，与写库同事务 | `DomainEventsPlugin`（`domain-events`） | [领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| 进程内发事件、多处理器订阅 | `kxed::event::Event` | [Event](../../crates/runtime/docs/EVENT.md) |
| 自定义待发消息表与投递循环 | `outbox::run_relay_loop`（`outbox`） | [Outbox](../../crates/plugins/docs/OUTBOX.md) |
| 接收第三方回调，密钥写在配置里 | `WebhookSource`、`App::webhook` | [接收 webhook](../guide/23-signing-webhooks.md#接收-webhook) |
| 发送回调；接收时密钥按来源动态查 | `WebhookPlugin`、`webhook::verify_inbound_webhook`（`webhook`） | [Webhook](../../crates/plugins/docs/WEBHOOK.md) |
| 推给在线用户、房间广播、在线状态 | `AppCtxPush::push`、`AppCtxPush::broadcast`、`AppCtxPresence::is_online`，默认已装配 | [Presence](../../crates/runtime/docs/PRESENCE.md) |
| 断线重连后补发 | `ReliablePushPlugin`（`reliable-push`） | [补发](../../crates/plugins/docs/RELIABLE-PUSH.md) |

不要手写：应用间 HTTP 客户端与签名、回调验签与去重、重试死信。

## 有状态对象与游戏服务端

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 房间、对局、按业务键串行处理消息 | `#[resident]`、`AppCtxResidents::resident`，默认已装配 | [Resident](../../crates/runtime/docs/RESIDENT.md) |
| 复式记账、余额扣减、批量转账 | `LedgerPlugin`（`ledger`） | [账本](../../crates/plugins/docs/LEDGER.md) |
| 抽奖、洗牌、可公开验证的随机 | `kxed::utils::draw`（`utils-draw`） | [抽取](DRAW.md) |
| 多节点复制状态 | `ConsensusPlugin`（`consensus`） | [共识](../../crates/plugins/docs/CONSENSUS.md) |

不要手写：房间归属路由、余额的读改写、自制随机算法。

## 业务数据能力

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 订单状态流转、多步骤流程、失败续跑 | `StateMachinePlugin`、`Flow`（`state-machine`） | [状态机](../../crates/plugins/docs/STATE-MACHINE.md) |
| 运营可改的参数、配置页 | `SettingsPlugin`、`SettingsPage`（`settings`、`settings-fly`） | [设置](../../crates/plugins/docs/SETTINGS.md) |
| 功能开关、灰度 | `AppCtxFeatures::features`、`FeaturesPage` | [功能开关](../../crates/plugins/docs/FEATURES.md) |
| 全文检索、索引同步 | `SearchPlugin`、`Searchable`（`search`） | [检索](../../crates/plugins/docs/SEARCH.md) |
| 报表预聚合、增量统计 | `RollupsPlugin`（`rollups`） | [预聚合](../../crates/plugins/docs/ROLLUPS.md) |
| 临时分析查询、只读 SQL | `analytics::AnalyticsQuery`、`analytics::RawQuery`（`analytics`） | [分析](../../crates/plugins/docs/ANALYTICS.md) |
| 高频埋点批量落库 | `BatchIngestPlugin`（`batch-ingest`） | [批量写入](../../crates/plugins/docs/BATCH-INGEST.md) |
| CSV、XLSX 导入导出 | `kxed::plugins::spreadsheet`（`spreadsheet`） | [电子表格](../../crates/plugins/docs/SPREADSHEET.md) |
| 审计字段、软删除、变更历史页 | `#[kxed::audit]`、`AuditLogResource` | [审计](AUDIT.md) · [Fly](../../crates/livecell/docs/FLY.md) |
| 识别设备、IP 归属 | `AppCtxDevice::detect_headers`、`AppCtxIp::ip_info`（`client-meta`） | [设备](../../crates/plugins/docs/DEVICE.md) · [IP](../../crates/plugins/docs/IP.md) |

不要手写：状态字段的 if 校验、灰度分桶、CSV 拼接与公式转义、操作日志表。

## 命令行与运维命令

`./app` 代表构建出的应用。自定义命令用 `#[derive(Command)]`，输出用 `kxed::command::Table`、`Record`。写法见[运维命令](../guide/04-commands.md#写一条命令)。

| 我要做什么 | 命令 |
| --- | --- |
| 写数据修复、对账脚本 | `#[derive(Command)]`，改数据的标 `#[command(destructive)]` |
| 上线前检查配置和依赖 | `config check`、`doctor`、`about` |
| 迁移与初始数据 | `migrate status`、`migrate up`、`db seed` |
| 查积压、重放死信、暂停队列 | `task list`、`task dead retry`、`task queue pause` |
| 手动跑定时任务 | `cron list`、`cron run` |
| 排空、维护模式 | `drain`、`down`、`up` |
| 管后台账号 | `fly user create`、`fly user password`、`fly member add` |
| 安装为系统服务 | `service add`、`service start`、`service status` |

完整清单见[内建命令](../guide/04-commands.md#内建命令)。不要手写：一次性的独立二进制脚本。

## 检查运行中的应用

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 查慢请求、SQL 条数、告警日志 | `InspectPlugin`，`GET /inspect/requests`（`inspect`） | [Inspect](../../crates/plugins/docs/INSPECT.md) |
| 让代理直接查运行中的错误和慢 SQL | `POST /inspect/mcp` | [Inspect](../../crates/plugins/docs/INSPECT.md) |
| 在业务页面看本次请求 | `DebugBarPlugin`（`debug-bar`） | [调试条](../../crates/plugins/docs/DEBUG-BAR.md) |
| 后台查看队列、死信、定时、请求 | `QueuesResource`、`DeadLettersResource`、`CronSchedulesResource`、`RequestsResource` | [Fly](../../crates/livecell/docs/FLY.md) |
| 存活、就绪、指标 | `/healthz`、`/readyz`、`/metrics`，`probe ready` | [health 与 readiness](../../crates/core/docs/PLUGIN.md#10-health-与-readiness) |
| 导出路由与应用契约 | `routes`、`ai describe` | [命令](../guide/04-commands.md) |
| 查同版本的后台组件文档 | `ai docs show` | [命令](../guide/04-commands.md) |

`/inspect/*` 没有认证，运维端口只绑回环或受限私网。

## 测试与自定义插件

| 我要做什么 | 入口 | 手册 |
| --- | --- | --- |
| 起一个测试应用发请求、控时间、断言任务与事件 | `kxed::testing::TestApp`（`testing`） | [集成测试](TESTING.md) |
| 替身掉出站 HTTP 与邮件 | `HttpFake`、`MailFake` | [HTTP 客户端](../../crates/plugins/docs/HTTP-CLIENT.md) · [邮件](../../crates/plugins/docs/MAIL.md) |
| 把一组启动、停机、配置逻辑做成插件 | `App::plugin` | [插件开发](../../crates/core/docs/PLUGIN.md) |

全部官方插件见[插件目录](../../crates/plugins/docs/README.md)，可运行工程见[示例](../../examples/README.md)。
