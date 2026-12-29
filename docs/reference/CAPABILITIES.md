# 能力与 Cargo 特性

[参考手册](README.md)

已经选定功能后，用这张表找到 `kxed` 的编译开关。还没选定时先看[文档首页的任务表](../README.md#从业务问题开始)。特性列对应[主包的 Cargo.toml](../../crates/kxed/Cargo.toml)，同一行的后端按需选择。名称相似的插件内部开关未必能写在主包依赖里。

1. 确认依赖来源。仓库文档跟随主分支源码，依赖用[git 写法](../guide/01-start.md#依赖怎么写)。旧特性如何迁移见[升级指南](../how-to/UPGRADING.md)。
2. 在应用的 `Cargo.toml` 启用所需特性。依赖会一并启用，例如 `vite` 会启用 `rpc-ts`。组合特性不替你创建连接、选择存储或注册插件。
3. 按对应手册注册插件，准备配置和迁移。用 `./app config check` 检查实际二进制，再用业务请求确认权限、后端和错误处理。`./app` 代表构建出的应用。

## 基础能力

以下入口随主包提供，具体协议、持久化后端和集成可以单独开启。

| 要解决的问题 | 入口与限制 |
| --- | --- |
| 定义一个读、写或订阅接口 | [Procedure](PROCEDURE.md) 统一输入、访问条件和结果。可挂 REST 路径，也可走 `/_rpc` |
| 读取原始请求、返回文件或持续推送 | [HTTP](HTTP.md)、[WebSocket](WEBSOCKET.md)、[TCP 与 UDP](TCP-UDP.md)。独立 HTTP 监听单独注册路由 |
| 让任务稍后执行或按日历触发 | [Task 与 Cron](../../crates/runtime/docs/TASK.md)。要跨重启恢复，先选[持久存储](../../crates/runtime/docs/TASK-STORAGE.md) |
| 分发计算或通知多个处理器 | [dispatch](../guide/15-dispatch.md) 等待结果，[Event](../../crates/runtime/docs/EVENT.md) 按订阅投递。需要保证重试时检查持久订阅条件 |
| 让同一业务键串行执行，向在线对象发消息 | [Resident](../../crates/runtime/docs/RESIDENT.md) 管理对象，[Presence](../../crates/runtime/docs/PRESENCE.md) 管理连接位置。重连恢复由应用决定 |
| 识别操作者、租户与请求 | [审计](AUDIT.md)、[租户](SPEC.md)、[追踪](../../crates/kxed/README.md)。身份来源和跨租户授权由应用配置 |
| 异步写入单个本地文件 | [原子替换单个文件](../../crates/utils/README.md#原子替换单个文件)。分块写完后显式提交，放弃写入时中止 |
| 生成业务 ID、计算金额、解析时间与 URL | [通用工具](../../crates/utils/README.md)、[时长](../../crates/duration/README.md)。涉及金额时保留精度和币种 |
| 加载配置、扩展命令与进程生命周期 | [配置](CONFIGURATION.md)、[命令](../guide/04-commands.md)、[自定义插件](../../crates/core/docs/PLUGIN.md)、[停机](SPEC.md#13-生命周期) |

## 接口和传输

| 任务 | 主包特性 | 使用条件和参考 |
| --- | --- | --- |
| 只提供基本 HTTP、WebSocket 或过程入口 | `default` | 默认特性集合为空。[最小应用](../guide/01-start.md)无需额外开关 |
| 在进程内终止 TLS、支持 HTTP/2 | `tls`、`tls-ring`、`http2` | [选择加密实现和监听](../guide/25-tls-grpc.md)。HTTP/2 与 TLS 分别配置 |
| 自动申请和续期证书 | `tls-acme`、`tls-acme-route53` | [证书配置](CONFIGURATION.md#tls-加密监听)。按域名和 DNS 权限选验证方式 |
| 压缩响应、提供静态目录、接收表单文件 | `compression`、`static-files`、`multipart` | [HTTP](HTTP.md) 与[文件教程](../guide/20-files-storage.md)。文件规则和请求大小都要满足 |
| 挂载已有 gRPC 服务或导出 Procedure | `grpc`、`rpc-grpc` | 前者挂载 tonic 服务并编入 HTTP/2。后者把 Procedure 映射为 [gRPC](../../crates/plugins/docs/RPC-GRPC.md)，需同时编入 `http2`。两者都要在[运行配置](../guide/25-tls-grpc.md)中开启 HTTP/2 |
| 把 Procedure 调用转到远端 | `procedure-client` | [本机和远程放置](SPEC.md#43-放置本机执行与转发远程)。远端地址和凭据由应用提供 |
| 发布接口描述，生成调用代码 | `openapi`、`rpc-ts`、`rpc-java`、`rpc-php` | [OpenAPI](../../crates/plugins/docs/OPENAPI.md) 与 [TypeScript](../../crates/plugins/docs/RPC-TS.md)、[Java](../../crates/plugins/docs/RPC-JAVA.md)、[PHP](../../crates/plugins/docs/RPC-PHP.md) 生成入口 |
| 为工具调用开放方法 | `rpc-jsonrpc`、`rpc-mcp` | [JSON-RPC](../../crates/plugins/docs/RPC-JSONRPC.md) 可用独立端口，出站客户端加 `http-client`。[MCP](../../crates/plugins/docs/RPC-MCP.md#快速接入) 单独配置允许访问的操作 |
| 主动请求外部服务 | `http-client` | [HTTP 客户端](../../crates/plugins/docs/HTTP-CLIENT.md) 可分别限制重定向、重试、请求速率和目标并发 |
| 让不同应用彼此调用 | `mesh` | [Mesh](../../crates/plugins/docs/MESH.md) 配置独立私网监听、对端发现、方法权限、多副本扇出与双向流。单应用副本间调度由[框架内部](../../crates/runtime/docs/FABRIC.md)处理 |

## 账户与权限

| 任务 | 主包特性 | 使用条件和参考 |
| --- | --- | --- |
| 统一主体、多因子登录、会话、多 Realm 与删除再注册策略 | `identity`、`identity-sql`、`identity-sqlite`、`identity-postgres`、`identity-mysql` | [统一身份](../../crates/plugins/docs/IDENTITY.md)用四张表存主体、标识、凭据和会话，提供标准路由、多因子登录和旧表无损升级。SQL 抽象与具体驱动分开 |
| 验证主体、按资源授权 | `auth`、`auth-session` | [认证](../../crates/plugins/docs/AUTH.md) 和 [Cedar 策略](../../crates/plugins/docs/AUTHZ.md)。浏览器会话接入选 `auth-session` |
| 持久化登录记录 | `auth-sql`、`auth-sqlite`、`auth-postgres`、`auth-mysql`、`auth-redis` | 按[认证存储](../../crates/plugins/docs/AUTH.md#身份方式)选择数据库或 Redis。SQL 抽象与具体驱动分开 |
| 验证一次性口令或通行密钥 | `auth-otp`、`auth-passkey` | [验证码](../../crates/plugins/docs/OTP.md) 需要缓存，[通行密钥](../../crates/plugins/docs/AUTH.md) 需要配置站点身份 |
| 使用外部账号登录，或为其他应用签发令牌 | `auth-oauth`、`auth-oauth-provider` | 分别看[登录客户端](../../crates/plugins/docs/OAUTH.md)和[授权服务器](../../crates/plugins/docs/OAUTH-PROVIDER.md)。先确定谁持有签名密钥 |
| 总台分发权限、子站校验访问 | `auth-sync` | [跨站授权同步](../../crates/plugins/docs/AUTH-SYNC.md) 通过 Mesh 注册清单、拉取快照并核对版本 |
| 管理 Cookie、会话存储和设备租约 | `session`、`session-sql`、`session-redis`、`session-lease` | [Session](../../crates/plugins/docs/SESSION.md) 存放会话数据，[设备租约](../../crates/plugins/docs/DEVICE-LEASE.md) 依赖缓存 |
| 检查来源、限流或在副本间共享计数 | `security`、`security-redis` | [安全插件](../../crates/plugins/docs/HTTP-SECURITY.md) 与[代理边界](../../SECURITY.md) |
| 判断设备、地址归属和流量类型 | `client-meta`、`client-meta-device`、`client-meta-ip`、`client-meta-update` | `client-meta` 同时开启[设备](../../crates/plugins/docs/DEVICE.md)和 [IP](../../crates/plugins/docs/IP.md) 识别。也可只选其中一项。自动更新需保留识别开关，另加 `client-meta-update` 并注册 `HttpClientPlugin`。见[旧配置迁移](../how-to/UPGRADING.md#旧特性如何迁移) |

## 存储和计算

| 任务 | 主包特性 | 使用条件和参考 |
| --- | --- | --- |
| 连接关系库、执行事务 | `seaorm-sqlite`、`seaorm-postgres`、`seaorm-mysql` | [SeaORM](../../crates/plugins/docs/SEAORM.md) 选数据库驱动。TiDB 走 MySQL 驱动，取消在途语句后的确认语义不同 |
| 迁移表、关联附件或映射字段 | `seaorm-migration`、`seaorm-object-store`、`seaorm-decimal`、`seaorm-time` | 搭配具体数据库驱动。选扩展后仍要[注册迁移](../guide/06-migrations.md)或定义字段 |
| 为任务队列选择存储 | `task-sql`、`task-sqlite`、`task-postgres`、`task-mysql`、`task-redis`、`task-redis-tls` | [存储选择](../../crates/runtime/docs/TASK-STORAGE.md)。任务驱动和业务数据库驱动独立，SQL 选具体方言 |
| 使用 Redis 或 Valkey | `redis`、`redis-tls`、`redis-tls-ring`、`redis-sentinel`、`redis-replicas`、`redis-unix-sockets` | 按[拓扑、加密和连接方式](../../crates/plugins/docs/REDIS.md)组合。任务队列另有[连接设置](../../crates/runtime/docs/TASK-REDIS.md) |
| 同时编译多种共享后端 | `cluster-backends` | 集合包括 Redis、队列、认证、会话、缓存、限流、状态机、可靠推送和批量写入的 Redis 支持。[逐项检查实际存储](../how-to/SCALING.md) |
| 缓存数据、复用响应或按键互斥 | `cache`、`cache-http`、`cache-redis`、`cache-sql` | [缓存](../../crates/plugins/docs/CACHE.md) 区分进程内和共享状态。响应缓存键要覆盖租户和身份差异 |
| 检索并同步索引 | `search`、`search-elasticsearch`、`search-opensearch`、`search-meilisearch`、`search-typesense` | [查询](../../crates/plugins/docs/SEARCH.md) 与[索引同步](../../crates/plugins/docs/SEARCH-SYNC.md) 分开配置 |
| 查聚合结果或持续预计算 | `analytics`、`analytics-clickhouse`、`analytics-lake`、`rollups` | [分析查询](../../crates/plugins/docs/ANALYTICS.md) 按需执行，[预聚合](../../crates/plugins/docs/ROLLUPS.md) 按时间窗口更新 |
| 分批写入和补历史数据 | `batch-ingest`、`batch-ingest-redis` | [批量写入](../../crates/plugins/docs/BATCH-INGEST.md)区分排队与落库回执。用本地 JSONL 恢复积压时，单独启用 `batch-ingest` 即可 |
| 写文件、断点续传或导出表格 | `object-store`、`object-store-tus`、`spreadsheet`、`spreadsheet-xlsx` | [对象存储](../../crates/plugins/docs/OBJECT-STORE.md) 可接本地或 S3。[电子表格](../../crates/plugins/docs/SPREADSHEET.md) 按格式启用 XLSX |

## 业务状态和消息投递

| 任务 | 主包特性 | 使用条件和参考 |
| --- | --- | --- |
| 限制状态流转、保存当前状态，逐步执行多步流程 | `state-machine`、`state-machine-sql`、`state-machine-redis` | [状态机](../../crates/plugins/docs/STATE-MACHINE.md) 用事件驱动转移，重复提交先核对业务幂等键；多步骤流程用 `Flow` 逐步骤落库、外部写失败停住并人工续跑 |
| 记账或复制状态 | `ledger`、`ledger-sql`、`consensus` | [账本](../../crates/plugins/docs/LEDGER.md) 记录借贷，[共识](../../crates/plugins/docs/CONSENSUS.md) 复制业务状态。两者可分别使用 |
| 把待发消息和业务变更一同保存 | `outbox`、`outbox-sql` | [Outbox](../../crates/plugins/docs/OUTBOX.md) 负责投递和重试。用同一个数据库事务写入才有原子性 |
| 订阅可追溯的业务变化 | `domain-events`、`domain-events-sql`、`domain-events-mesh` | [领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md) 支持历史查询和跨应用传递。按业务需要选择存储及接收端 |
| 接收或发送第三方回调 | `webhook`、`webhook-http`、`webhook-sql` | [Webhook](../../crates/plugins/docs/WEBHOOK.md) 分开处理入站验签去重、出站 HTTP 和持久投递 |
| 让离线用户补收消息 | `reliable-push`、`reliable-push-redis`、`reliable-push-sql` | [可靠推送](../../crates/plugins/docs/RELIABLE-PUSH.md) 需要保存确认位置，检查保留窗口 |
| 发送站内信、短信或设备通知 | `notify`、`notify-fcm`、`notify-webpush` | [通知](../../crates/plugins/docs/NOTIFY.md) 按通道准备凭据和目标。提交成功后仍要核对投递结果 |
| 发信和收信 | `mail`、`mail-imap`、`mail-pop3` | [邮件](../../crates/plugins/docs/MAIL.md) 按协议配置账号和传输加密 |

## 页面、后台和客户端

| 任务 | 主包特性 | 使用条件和参考 |
| --- | --- | --- |
| 渲染 HTML、加载翻译或模板 | `view`、`i18n`、`i18n-db`、`i18n-delivery`、`templates`、`templates-autoreload` | [编译期视图](../../crates/view/README.md)、[翻译资源](../../crates/plugins/docs/I18N.md)、[运行时模板](../../crates/plugins/docs/TEMPLATES.md) |
| 保持交互页面状态并上传文件 | `livecell`、`livecell-sdui`、`livecell-object-store` | [Livecell](../../crates/livecell/docs/LIVECELL.md) 管理会话，[SDUI](../../crates/livecell/docs/SDUI.md) 提供组件，[上传](../../crates/plugins/docs/LIVECELL-HOST.md) 关联对象存储 |
| 建管理后台和调整运行期设置 | `livecell-fly`、`livecell-fly-seaorm`、`settings`、`settings-fly` | [Fly](../../crates/livecell/docs/FLY.md) 选存储并授权，跟着[表单教程](../guide/34-fly-records.md)限定允许提交的字段。[设置](../../crates/plugins/docs/SETTINGS.md)和[功能开关](../../crates/plugins/docs/FEATURES.md)可接入后台 |
| 构建前端和首屏直出 | `vite`、`web-ssr` | [Vite](../../crates/plugins/docs/VITE.md) 生成构建资源，[服务端渲染](../../crates/plugins/docs/WEB-SSR.md) 需要服务端入口。前端依赖见 [npm 包](../how-to/NPM-PACKAGES.md) |
| 按主机名提供多站点静态产物 | `site-mount` | [站点挂载](../../crates/plugins/docs/SITE-MOUNT.md) 从对象存储按需拉取，支持版本切换、校验、缓存、Range 与 HTML 占位钩子 |
| 管理 CloudFront 多租户分配的租户 | `cloudfront` | [CloudFront 多租户](../../crates/plugins/docs/CLOUDFRONT.md) 建租户、切换租户参数、停用删除、查托管证书与连接组、清缓存，基于 AWS SigV4 签名器 |
| 向 DNS 服务商写记录并核验生效 | `dns`、`dns-verify`、`aws-sigv4`、`aws-sigv4a` | [DNS 记录](../../crates/plugins/docs/DNS.md) 写 Cloudflare、Route53、阿里云记录，只改带本应用 owner 标记的记录，并按 CNAME 链逐跳核验。通用 AWS SigV4 签名器可调 CloudFront 等接口，多区域签名用 SigV4A |
| 向多端应用分发版本和撤销清单 | `delivery`、`delivery-sql` | [交付服务](../../crates/plugins/docs/DELIVERY.md) 生成版本信息。[各宿主](../../clients/README.md)分别实现校验、切换与启动确认 |
| 提供 Native Shell 应用 | `nsh`、`nsh-sql`、`nsh-ssr` | [Native Shell](../../crates/plugins/docs/NSH.md) 管理分发资源和渲染选项。启动[直出示例](../../crates/kxed/examples/nsh-ssr/README.md)检查初始 HTML |

## 排查与开发

| 任务 | 主包特性 | 使用条件和参考 |
| --- | --- | --- |
| 接出遥测、查看慢请求和单页调试信息 | `otel`、`inspect`、`debug-bar` | [指标与追踪](SPEC.md#14-可观测性)、[请求记录](../../crates/plugins/docs/INSPECT.md)、[页面调试条](../../crates/plugins/docs/DEBUG-BAR.md)。限制调试数据的读取权限 |
| 使用扩展密码工具或抽取算法 | `utils-crypto`、`utils-draw` | [通用工具](../../crates/utils/README.md)和[抽取规则](DRAW.md) |
| 启动测试应用或构建模糊测试入口 | `testing`、`fuzz` | [TestApp](TESTING.md) 启动测试应用。`TestConfigExt` 可按插件登记关闭事件后台投递。`fuzz` 供[仓库测试](../../fuzz/README.md)使用 |

## 开启后仍找不到接口

- `cargo` 提示未知特性时，先在 `Cargo.lock` 看实际解析的包版本和来源。工作区中运行 `cargo tree --locked -e features -i kxed` 检查依赖方启用了什么。
- 编译器找不到类型时，核对[导出路径](SPEC.md#公开名字与-prelude)和组合开关。例如 `JsonRpcClient` 要求同时开启 `rpc-jsonrpc` 与 `http-client`。
- 编译通过但运行时取不到服务时，查[插件注册与启动顺序](../../crates/core/docs/PLUGIN.md)以及[配置归属](CONFIGURATION.md#section-的归属)。配置文件不会替应用调用 `App::plugin`。
