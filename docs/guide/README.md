# kxed 上手教程

每篇教程都是一个从空目录起步、能独立编译运行的完整小项目，先给工程代码再给验证命令。第一次接触请从「1. 快速上手」按顺序往下做；已有明确业务目标的开发者可以直接看 [四条学习路线](#四条学习路线) 按需挑选。

```mermaid
flowchart LR
    s1["1. 快速上手<br/>最小服务 · 业务接口 · 配置 · 命令"] --> s2["2. 数据与认证<br/>数据库 · 表迁移 · 登录权限 · 搜索"]
    s2 --> s3["3. 实时流与原生协议<br/>流式推送 · HTTP · Webhook · WS · gRPC"]
    s2 --> s4["4. 后台任务与多进程<br/>异步队列 · 定时 · 事件 · 房间 · 集群"]
    s2 --> s5["5. 管理后台与测试<br/>Fly 后台 · 快照测试"]
```

## 1. 快速上手

- [第一个应用](01-start.md)：新建 `Cargo.toml` 与 `src/main.rs`，启动监听 `8080` 端口并自带健康检查的最小服务
- [Procedure](23-procedures.md)：用 `#[query]` 和 `#[mutation]` 编写业务函数，一份代码同时提供标准 REST 路由与 `/_rpc` 接口
- [配置](08-config.md)：定义带校验规则的配置结构体，用 TOML 文件与环境变量按优先级覆盖默认值
- [运维命令](09-commands.md)：使用 `routes`、`task dead list` 等自带命令，并用 `#[derive(Command)]` 编写自定义运维命令

## 2. 数据与认证

- [关系数据库](16-database.md)：连接 SQLite 实现笔记分页查询与增删改查，了解多租户隔离、审计字段与乐观锁
- [迁移](20-migrations.md)：编写可回滚的建表迁移与初始化数据脚本，掌握 `migrate` 与 `db seed` 命令
- [认证](13-auth.md)：实现账号密码登录、登出失效、接口限流、角色检查、二次密码确认与单条记录授权
- [全文检索](12-search.md)：在数据库表上开启自动索引同步，实现按关键词与房间筛选的全文搜索接口

## 3. 实时流与原生协议

- [流式 Procedure](24-procedure-streams.md)：用 `Streamed<T>` 做流式导入导出，用 `#[subscription]` 推送带初始快照的实时看板
- [HTTP 路由](02-http.md)：使用 `App::routes` 直接控制 HTTP 请求头、状态码与错误返回，并用 `TestApp` 编写测试
- [路由进阶](21-routing.md)：按名称反向生成 URL、组织资源路由并添加接口弃用响应头
- [响应进阶](22-responses.md)：为 JSON 响应自动计算 ETag 返回 `304`，并在响应发出后执行异步收尾操作
- [HTTP 扩展](14-http-extras.md)：接入原生 SSE、文件上传、静态资源、多语言文案、HTML 模板、缓存与对象存储
- [JSON API](19-api.md)：实现游标与页码分页、生成 `/openapi.json` 在线文档、调用外部 HTTP 接口与用户注册
- [签名 URL 与 webhook](18-signing-webhooks.md)：配置 `app.key` 加解密数据、签发限时下载链接、加密 Cookie 并验签第三方 Webhook
- [WebSocket](03-websocket.md)：使用 `Ws` 编写多人聊天室，收发消息帧、按房间广播并用 `TestWs` 测试
- [TLS、HTTP/2 与 gRPC](15-tls-grpc.md)：开启 HTTP/2、热加载 TLS 证书、还原反向代理真实客户端 IP 并挂载 gRPC 服务

## 4. 后台任务与多进程

- [后台任务](04-tasks.md)：用 `#[task]` 声明异步队列任务，支持失败重试、任务串联、死信重放与并发限速
- [定时任务](05-cron.md)：按 Cron 计划定期执行任务，处理停机补跑、防重叠运行与自定义监控指标
- [事件](07-events.md)：用 `ctx.emit` 发布业务事件，按本机内存、全节点广播或持久化任务三种方式订阅
- [通知](17-notifications.md)：随业务事务保存站内信并向在线用户实时推送，支持标记已读与失败重投
- [有状态房间](06-residents.md)：按房间或账号 ID 在集群中保活唯一实例，无需外部锁即可串行读写内存状态
- [等待函数结果](11-dispatch.md)：把计算函数分发到工作节点执行并等待返回值，自动区分网络故障与业务报错
- [跑多进程](10-cluster.md)：不改一行代码启动第二个节点组成无主集群，观察房间与后台任务自动分担负载
- [持久化状态机](26-state-machine.md)：用 `StateMachinePlugin` 实现声明式状态转移、幂等重放与内存/SQL/Redis 持久化
- [复式账本](27-ledger.md)：用 `LedgerPlugin` 创建双边账户、执行零浮点复式转账并实时核验试算平衡
- [共识与复制状态机](28-consensus.md)：用 `ConsensusPlugin` 挂载确定性状态机，零代码改动从单机直通切到多节点 Raft 共识集群

## 5. 管理后台与测试

- [后台教程](../../plugins/livecell/fly/docs/FLY-GUIDE.md)：不写前端构建工程，纯服务端 Rust 搭出带列表、表单、登录与多租户的管理后台
- [快照测试](25-snapshot-tests.md)：用 `json_redacted` 屏蔽动态时间与随机 ID，配合 `insta` 校验接口 JSON 快照

遇到端口占用、编译报错或返回结果与预期不一致时，请直接查阅 [常见问题](troubleshooting.md)。

## 四条学习路线

| 你的目标 | 推荐阅读顺序 | 完成后的效果 |
| --- | --- | --- |
| 5 分钟快速上手 | [第一个应用](01-start.md) -> [Procedure](23-procedures.md) -> [配置](08-config.md) -> [运维命令](09-commands.md) | 跑通最小服务，掌握 REST + RPC 业务接口写法、环境配置与命令行工具 |
| 搭建完整业务后端 | [第一个应用](01-start.md) -> [Procedure](23-procedures.md) -> [关系数据库](16-database.md) -> [迁移](20-migrations.md) -> [认证](13-auth.md) | 交付带表结构迁移、分页查询、参数校验、登录认证与数据权限的后端 API |
| 搭建管理后台 | [第一个应用](01-start.md) -> [关系数据库](16-database.md) -> [认证](13-auth.md) -> [后台教程](../../plugins/livecell/fly/docs/FLY-GUIDE.md) | 零前端打包步骤，直接用 Rust 交付多租户增删改查管理后台 |
| 从单机扩到多节点集群 | [第一个应用](01-start.md) -> [后台任务](04-tasks.md) -> [有状态房间](06-residents.md) -> [跑多进程](10-cluster.md) | 用同一个可执行文件同时承载接口、异步队列与有状态房间，并横向扩容 |

## 怎么读

每篇教程都按「新建文件 -> 启动服务 -> 运行验证命令」三步操作：

1. 新建一个空目录，按文中代码块上方的文件名提示依次创建 `Cargo.toml` 和 `src/main.rs` 等文件。
2. 打开终端 1 在工程目录运行 `cargo run` 并保持前台常驻，服务默认监听 `127.0.0.1:8080`（每次改完代码后按 `Ctrl-C` 重启 `cargo run`）。
3. 打开终端 2 执行 `## 验证` 小节里的 `curl` 或子命令，核对终端输出是否与预期一致（预期输出里的 `<n>` 表示随运行变化的计数或进程号）。

> [!TIP]
> 所有教程默认使用内存或本地 SQLite 文件，不需要安装外部数据库服务，在 `Cargo.toml` 直接引入 crates.io 上的 `kxed = "0.0.1-alpha"` 即可独立编译运行。

如果你想直接运行组装好的完整项目，克隆仓库（`git clone https://github.com/StringKe/kxed.git`）后可以查看 [`examples/full-backend`](../../examples/full-backend/README.md) 或浏览 [示例目录](../../examples/README.md)。想先了解整体设计可看 [运行模型](../MODEL.md)，查精确状态码看 [产品规格](../SPEC.md)，查概念定义看 [术语表](../GLOSSARY.md)。

## 按业务需求速查

平时开发遇到具体功能需求时，可以按下表直接跳转到对应章节。

### 接口、协议与外部集成

| 要实现的功能 | 查阅文档 |
| --- | --- |
| 写业务读写接口，同时暴露 REST 路由、`POST /_rpc` 并生成前端客户端 | [Procedure](23-procedures.md)、[Procedure 参考](../PROCEDURE.md) |
| 生成 `/openapi.json` 与在线接口调试页面 | [JSON API 的 OpenAPI 文档](19-api.md#openapi-文档) |
| 接收 Stripe、GitHub 等第三方 Webhook 并完成签名校验与防重复处理 | [签名与 webhook 的接收 webhook](18-signing-webhooks.md#接收-webhook) |
| 调用外部第三方 HTTP 接口、配置自动重试并在测试中模拟响应 | [JSON API 的调用第三方 HTTP API](19-api.md#调用第三方-http-api) |
| 浏览器实时收发房间消息，或给指定在线用户推送站内通知 | [WebSocket](03-websocket.md)、[通知](17-notifications.md) |

### 数据库、认证与安全

| 要实现的功能 | 查阅文档 |
| --- | --- |
| 配置数据库连接池、启动自动建表与连接多个数据库 | [关系数据库](16-database.md)、[迁移](20-migrations.md)、[SeaORM 插件](../../plugins/seaorm/README.md#state-与-lifecycle) |
| 多租户同表隔离、乐观锁防并发覆盖与自动记录操作人 | [按租户隔离数据](16-database.md#按租户隔离数据)、[事务与乐观锁](16-database.md#事务第二个数据库与乐观锁)、[审计字段](../AUDIT.md) |
| 账号密码与两步验证登录、Cookie 会话、JWT 与多进程共享登录态 | [认证](13-auth.md)、[JSON 用户账户与登录](19-api.md#用户账户与登录)、[`AUTH.md`](../../plugins/auth/docs/AUTH.md) |
| 判断当前登录用户能不能修改某一条具体记录 | [认证的对象级授权](13-auth.md#对象级授权)、[Procedure 参考](../PROCEDURE.md#4-固定-8-步流水线与宏属性速查) |
| 公网部署检查项、反向代理真实客户端 IP 与集群安全配置 | [`SECURITY.md`](../../SECURITY.md)、[客户端 IP](15-tls-grpc.md#客户端-ip) |

### 插件扩展、测试与上线运维

| 要实现的功能 | 查阅文档 |
| --- | --- |
| 注册全局共享客户端（如发信服务）或编写自定义插件 | [HTTP 参考的上下文方法](../HTTP.md#上下文的方法)、[`PLUGIN.md` 第 1 节](../../crates/core/docs/PLUGIN.md#1-五分钟跑通一个-plugin) |
| 让 AI 编码工具读取项目实时路由、Schema 与裁剪后的 `AGENTS.md` 规则 | [AI 辅助开发](09-commands.md#ai-辅助开发ai-describe-与-ai-create)、[Inspect 插件](../../plugins/inspect/README.md) |
| 用纯服务端 Rust 编写交互式 SDUI 实时组件或自定义后台字段 | [SDUI 扩展指南](../../plugins/livecell/sdui/docs/LIVECELL-COMPONENT.md)、[SDUI 组件参考](../../plugins/livecell/sdui/docs/SDUI.md) |
| 查看全部官方插件的 feature 名称与配置项 | [官方插件总表](../../plugins/README.md)、[配置参考](../CONFIGURATION.md) |
| 不开真实端口测试 HTTP、Procedure、WebSocket、异步任务与 JSON 快照 | [HTTP 路由的自动化测试](02-http.md#自动化测试)、[快照测试](25-snapshot-tests.md)、[testing README](../../crates/kxed/src/testing/README.md) |
| 为服务端后台页面编写组件测试与真实 Chrome 浏览器测试 | [组件测试驱动](../../plugins/livecell/engine/docs/LIVECELL.md#组件测试驱动)、[浏览器测试驱动](../../plugins/livecell/engine/docs/LIVECELL.md#浏览器测试驱动) |
| 打包 Docker 镜像、上线 Compose / EC2 / K8s、切换维护模式或扩多节点 | [部署指南](../../deploy/README.md)、[内建命令 `down`/`up`](09-commands.md#内建命令)、[扩容指南](../SCALING.md) |
| 将未捕获的 5xx 错误、panic 与失败任务上报到告警平台 | [常见问题的日志与错误上报](troubleshooting.md#日志与错误上报) |
