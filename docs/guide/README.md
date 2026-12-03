# kxed 上手教程

每篇教程都是一个从空目录起步、能独立编译运行的完整小项目，先给工程代码再给验证命令。第一次接触请从「1. 快速上手」按顺序往下做；已有明确业务目标的开发者可以直接看 [四条学习路线](#四条学习路线) 按需挑选。

```mermaid
flowchart LR
    s1["1. 快速上手<br/>最小服务 · Procedure · 配置 · 命令"] --> s2["2. 数据与认证<br/>数据库 · 迁移 · 认证 · 账户 · 检索"]
    s2 --> s3["3. 异步任务与消息<br/>后台任务 · 定时 · 事件 · 通知"]
    s3 --> s4["4. 有状态实体与多实例集群<br/>房间 · 结果分发 · 多实例组网"]
    s2 --> s5["5. 实时流与原生协议<br/>流式 · HTTP · 文件 · 模板 · OpenAPI · WS · gRPC"]
    s4 --> s6["6. 领域引擎与强一致共识<br/>状态机 · 复式账本 · 共识 · 增量预聚合"]
    s2 --> s7["7. 管理后台与测试<br/>Fly 后台 · 快照测试"]
```

## 1. 快速上手

- [第一个应用](01-start.md)：新建 `Cargo.toml` 与 `src/main.rs`，启动监听 `8080` 端口并自带健康检查的最小服务
- [Procedure](02-procedures.md)：用 `#[query]` 和 `#[mutation]` 编写业务函数，一份代码同时提供标准 REST 路由与 `/_rpc` 接口
- [配置](03-config.md)：定义带校验规则的配置结构体，用 TOML 文件与环境变量按优先级覆盖默认值
- [运维命令](04-commands.md)：使用 `routes`、`task dead list` 等自带命令，并用 `#[derive(Command)]` 编写自定义运维命令

## 2. 数据与认证

- [关系数据库](05-database.md)：连接 SQLite 实现笔记分页查询与增删改查，了解多租户隔离、审计字段与乐观锁
- [迁移](06-migrations.md)：编写可回滚的建表迁移与初始化数据脚本，掌握 `migrate` 与 `db seed` 命令
- [认证](07-auth.md)：实现账号密码登录、登出失效、接口限流、角色检查、二次密码确认与单条记录授权
- [账户注册与登录接口](08-accounts.md)：基于内建 SeaORM 账户表定制 JSON 注册、登录、两步验证与二次密码确认销户接口
- [全文检索](09-search.md)：在数据库表上开启自动索引同步，实现按关键词与房间筛选的全文搜索接口

## 3. 异步任务与消息

- [后台任务](10-tasks.md)：用 `#[task]` 声明异步队列任务，支持失败重试、任务串联、死信重放与并发限速
- [定时任务](11-cron.md)：按 Cron 计划定期执行任务，处理停机补跑、防重叠运行与自定义监控指标
- [事件](12-events.md)：用 `ctx.emit` 发布业务事件，按本机内存、每实例广播或持久化任务三种方式订阅
- [通知](13-notifications.md)：随业务事务保存站内信并向在线用户实时推送，支持标记已读与失败重投

## 4. 有状态实体与多实例集群

- [有状态房间](14-residents.md)：按房间或账号 ID 在集群中保活唯一实例，无需外部锁即可串行读写内存状态
- [等待函数结果](15-dispatch.md)：把计算函数分发到工作实例执行并等待返回值，自动区分网络故障与业务报错
- [多实例集群](16-cluster.md)：先选定组网方式（`multicast` / `storage` / `seeds`），不改业务代码把同一个二进制扩成多实例集群

## 5. 实时流与原生协议

- [流式 Procedure](17-procedure-streams.md)：用 `Streamed<T>` 做流式导入导出，用 `#[subscription]` 推送带初始快照的实时看板
- [HTTP 路由](18-http.md)：使用 `App::routes` 直接控制 HTTP 请求头、状态码与错误返回，并用 `TestApp` 编写测试
- [路由与响应进阶](19-http-advanced.md)：命名路由反向生成 URL、资源路由、弃用响应头、自动 ETag `304` 与响应后异步收尾
- [文件上传、静态资源与对象存储](20-files-storage.md)：流式 Multipart 文件上传、静态目录挂载与 `ObjectStorePlugin` 读写和安全下载
- [多语言、模板与缓存](21-i18n-templates.md)：Fluent 多语言协商、MiniJinja HTML 模板渲染、`CachePlugin` 读穿缓存与原生 SSE
- [分页、OpenAPI 与外部 HTTP](22-openapi-http-client.md)：页码与游标分页、生成 `/openapi.json` 文档、调用第三方 HTTP API 与 `HttpFake` 单测
- [签名 URL 与 webhook](23-signing-webhooks.md)：配置 `app.key` 加解密数据、签发限时下载链接、加密 Cookie 并验签第三方 Webhook
- [WebSocket](24-websocket.md)：使用 `Ws` 编写多人聊天室，收发消息帧、按房间广播并用 `TestWs` 测试
- [TLS、HTTP/2 与 gRPC](25-tls-grpc.md)：开启 HTTP/2、热加载 TLS 证书、还原反向代理真实客户端 IP 并挂载 gRPC 服务

## 6. 领域引擎与强一致共识

- [持久化状态机](26-state-machine.md)：用 `StateMachinePlugin` 实现声明式状态转移、幂等重放与内存/SQL/Redis 持久化
- [复式账本](27-ledger.md)：用 `LedgerPlugin` 创建双边账户、执行零浮点复式转账并实时核验试算平衡
- [共识与复制状态机](28-consensus.md)：用 `ConsensusPlugin` 挂载确定性状态机，零代码改动从单机直通切到 3 节点 Raft 共识集群
- [增量预聚合（Rollups）](30-rollups.md)：用 `RollupsPlugin` 与 SeaORM 强类型派生宏实现 5 分钟刻度增量预聚合、水位线缓存与按天回填

## 7. 管理后台与测试

- [后台教程](../../crates/livecell/docs/FLY-GUIDE.md)：不写前端构建工程，纯服务端 Rust 搭出带列表、表单、登录与多租户的管理后台
- [快照测试](29-snapshot-tests.md)：用 `json_redacted` 屏蔽动态时间与随机 ID，配合 `insta` 校验接口 JSON 快照
- [前后端分离与 Vite 集成](31-frontend-vite.md)：用 `./app vite plugin` 导出单文件 Vite 插件、同源代理 `/_rpc`、自动同步 TypeScript 类型并用 `static_files.spa` 生产托管

遇到端口占用、编译报错或返回结果与预期不一致时，请直接查阅 [常见问题](troubleshooting.md)。

## 四条学习路线

| 你的目标 | 推荐阅读顺序 | 完成后的效果 |
| --- | --- | --- |
| 5 分钟快速上手 | [第一个应用](01-start.md) -> [Procedure](02-procedures.md) -> [配置](03-config.md) -> [运维命令](04-commands.md) | 跑通最小服务，掌握 REST + RPC 业务接口写法、环境配置与命令行工具 |
| 搭建完整业务后端 | [第一个应用](01-start.md) -> [Procedure](02-procedures.md) -> [关系数据库](05-database.md) -> [迁移](06-migrations.md) -> [认证](07-auth.md) | 交付带表结构迁移、分页查询、参数校验、登录认证与数据权限的后端 API |
| 搭建管理后台 | [第一个应用](01-start.md) -> [关系数据库](05-database.md) -> [认证](07-auth.md) -> [后台教程](../../crates/livecell/docs/FLY-GUIDE.md) | 零前端打包步骤，直接用 Rust 交付多租户增删改查管理后台 |
| 从单实例扩到多实例集群 | [第一个应用](01-start.md) -> [后台任务](10-tasks.md) -> [有状态房间](14-residents.md) -> [多实例集群](16-cluster.md) | 用同一个可执行文件同时承载接口、异步队列与有状态房间，并按环境组网扩容 |

## 怎么读

每篇教程都按「新建文件 -> 启动服务 -> 运行验证命令」三步操作：

1. 新建一个空目录，按文中代码块上方的文件名提示依次创建 `Cargo.toml` 和 `src/main.rs` 等文件。
2. 打开终端 1 在工程目录运行 `cargo run` 并保持前台常驻，服务默认监听 `127.0.0.1:8080`（每次改完代码后按 `Ctrl-C` 重启 `cargo run`）。
3. 打开终端 2 执行 `## 验证` 小节里的 `curl` 或子命令，核对终端输出是否与预期一致（预期输出里的 `<n>` 表示随运行变化的计数或进程号）。

> [!TIP]
> 所有教程默认使用内存或本地 SQLite 文件，不需要安装外部数据库服务，在 `Cargo.toml` 直接引入 crates.io 上的 `kxed = "0.0.8-alpha"` 即可独立编译运行。

如果你想直接运行组装好的完整项目，克隆仓库（`git clone https://github.com/StringKe/kxed.git`）后可以查看 [`examples/full-backend`](../../examples/full-backend/README.md) 或浏览 [示例目录](../../examples/README.md)。想先了解整体设计可看 [运行模型](../MODEL.md)，查精确状态码看 [产品规格](../SPEC.md)，查概念定义看 [术语表](../GLOSSARY.md)。

## 按业务需求速查

平时开发遇到具体功能需求时，可以按下表直接跳转到对应章节。

### 接口、协议与外部集成

| 要实现的功能 | 查阅文档 |
| --- | --- |
| 写业务读写接口，同时暴露 REST 路由、`POST /_rpc` 并生成前端客户端 | [Procedure](02-procedures.md)、[Procedure 参考](../PROCEDURE.md) |
| 生成 `/openapi.json` 与在线接口调试页面 | [OpenAPI 文档](22-openapi-http-client.md#openapi-文档) |
| 接收 Stripe、GitHub 等第三方 Webhook 并完成签名校验与防重复处理 | [签名 URL 与 webhook 的接收 webhook](23-signing-webhooks.md#接收-webhook) |
| 调用外部第三方 HTTP 接口、配置自动重试并在测试中模拟响应 | [调用第三方 HTTP API](22-openapi-http-client.md#调用第三方-http-api) |
| 流式上传附件、挂载静态资源与接入对象存储 | [文件上传、静态资源与对象存储](20-files-storage.md) |
| 浏览器实时收发房间消息，或给指定在线用户推送站内通知 | [WebSocket](24-websocket.md)、[通知](13-notifications.md) |

### 数据库、认证与安全

| 要实现的功能 | 查阅文档 |
| --- | --- |
| 配置数据库连接池、启动自动建表与连接多个数据库 | [关系数据库](05-database.md)、[迁移](06-migrations.md)、[SeaORM 插件](../../crates/plugins/docs/SEAORM.md#state-与-lifecycle) |
| 多租户同表隔离、乐观锁防并发覆盖与自动记录操作人 | [按租户隔离数据](05-database.md#按租户隔离数据)、[事务与乐观锁](05-database.md#事务第二个数据库与乐观锁)、[审计字段](../AUDIT.md) |
| 账号密码与两步验证登录、Cookie 会话、JWT 与多实例共享登录态 | [认证](07-auth.md)、[账户注册与登录接口](08-accounts.md)、[`AUTH.md`](../../crates/plugins/docs/AUTH.md) |
| 判断当前登录用户能不能修改某一条具体记录 | [认证的对象级授权](07-auth.md#对象级授权)、[Procedure 参考](../PROCEDURE.md#4-固定-8-步流水线与宏属性速查) |
| 公网部署检查项、反向代理真实客户端 IP 与集群安全配置 | [`SECURITY.md`](../../SECURITY.md)、[客户端 IP](25-tls-grpc.md#客户端-ip) |

### 插件扩展、测试与上线运维

| 要实现的功能 | 查阅文档 |
| --- | --- |
| 注册全局共享客户端（如发信服务）或编写自定义插件 | [HTTP 参考的上下文方法](../HTTP.md#上下文的方法)、[`PLUGIN.md` 第 1 节](../../crates/core/docs/PLUGIN.md#1-五分钟跑通一个-plugin) |
| 让 AI 编码工具读取项目实时路由、Schema 与裁剪后的 `AGENTS.md` 规则 | [AI 辅助开发](04-commands.md#ai-辅助开发ai-describe-与-ai-create)、[Inspect 插件](../../crates/plugins/docs/INSPECT.md) |
| 用纯服务端 Rust 编写交互式 SDUI 实时组件或自定义后台字段 | [SDUI 扩展指南](../../crates/livecell/docs/LIVECELL-COMPONENT.md)、[SDUI 组件参考](../../crates/livecell/docs/SDUI.md) |
| 查看全部官方插件的 feature 名称与配置项 | [官方插件总表](../../crates/plugins/docs/README.md)、[配置参考](../CONFIGURATION.md) |
| 不开真实端口测试 HTTP、Procedure、WebSocket、异步任务与 JSON 快照 | [HTTP 路由的自动化测试](18-http.md#自动化测试)、[快照测试](29-snapshot-tests.md)、[testing README](../../crates/kxed/src/testing/README.md) |
| 为服务端后台页面编写组件测试与真实 Chrome 浏览器测试 | [组件测试驱动](../../crates/livecell/docs/LIVECELL.md#组件测试驱动)、[浏览器测试驱动](../../crates/livecell/docs/LIVECELL.md#浏览器测试驱动) |
| 打包 Docker 镜像、上线 Compose / EC2 / K8s、切换维护模式或扩多实例 | [部署指南](../../deploy/README.md)、[内建命令 `down`/`up`](04-commands.md#内建命令)、[多实例集群](16-cluster.md)、[扩容指南](../SCALING.md) |
| 将未捕获的 5xx 错误、panic 与失败任务上报到告警平台 | [常见问题的日志与错误上报](troubleshooting.md#日志与错误上报) |
