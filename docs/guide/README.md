# kxed 教程

先跑起一个服务，再用 REST 和 RPC 调用同一个业务函数。已有项目时，可直接选任务。各篇给出所需依赖、工程代码和验证命令。

## 快速上手

1. [第一个应用](01-start.md)。启动最小服务，访问 `/healthz` 和 `/readyz`。
2. [Procedure](02-procedures.md)。编写第一组业务接口，对照 REST 和 RPC 返回的结果。

## 按任务找教程

专项教程各自提供独立的工程，可以按当前任务选读。

### 接口与外部集成

- [HTTP 路由](18-http.md)。定义 HTTP 路由、响应与错误，再用 TestApp 验证。
- [路由与响应进阶](19-http-advanced.md)。为路由命名、反向生成 URL，并处理缓存协商与响应后动作。
- [分页、OpenAPI 与外部 HTTP](22-openapi-http-client.md)。添加分页和 OpenAPI 调试页，调用并测试第三方 HTTP API。
- [签名 URL 与 webhook](23-signing-webhooks.md)。签发限时下载链接，接收并验证第三方 Webhook。
- [TLS、HTTP/2 与 gRPC](25-tls-grpc.md)。配置 TLS、HTTP/2、反向代理和 gRPC 服务。

### 数据与文件

- [关系数据库](05-database.md)。用 SQLite 跑通笔记的增删改查与分页。
- [迁移](06-migrations.md)。执行可回滚的表结构迁移，并插入开发或测试数据。
- [全文检索](09-search.md)。给业务数据建立索引并提供全文检索。
- [文件上传、静态资源与对象存储](20-files-storage.md)。流式上传文件，托管静态目录，并读写对象存储。

### 登录与权限

- [认证](07-auth.md)。实现登录、登出、两步验证以及角色和记录级权限。
- [账户注册与登录接口](08-accounts.md)。为注册、登录、密码修改与两步验证提供标准 JSON 接口。

### 后台任务与通知

- [后台任务](10-tasks.md)。把工作放进后台队列，验证失败重试、任务链和死信重放。
- [定时任务](11-cron.md)。为任务设定执行周期，处理停机补跑和重叠执行。
- [事件](12-events.md)。发布业务事件，按需要选择进程内、全实例或持久订阅。
- [通知](13-notifications.md)。随业务事务保存站内信，并推送给在线用户。

### 实时与多实例

- [流式 Procedure](17-procedure-streams.md)。流式导入导出，或推送带首帧快照的实时看板。
- [WebSocket](24-websocket.md)。编写可按房间广播的聊天室，用 TestWs 验证消息。
- [有状态房间](14-residents.md)。按房间或账号 ID 获取唯一运行实例，串行修改状态。
- [等待函数结果](15-dispatch.md)。把计算分发给工作实例，并等待类型化结果。
- [多实例集群](16-cluster.md)。选择组网方式，让同一个可执行文件运行在多个实例上。

### Web 与界面

- [多语言、模板与缓存](21-i18n-templates.md)。为服务端模板接入多语言、缓存与流式推送。
- [前后端分离与 Vite 集成](31-frontend-vite.md)。通过 Vite 开发前后端分离应用，部署时由后端同源托管 SPA。
- [后台教程](../../crates/livecell/docs/FLY-GUIDE.md)。用 Rust 搭建带列表、表单和多租户登录的后台。

### 开发与测试

- [配置](03-config.md)。用 TOML 与环境变量配置应用，并执行启动前检查。
- [运维命令](04-commands.md)。查看路由、运维任务队列，并编写应用子命令。
- [快照测试](29-snapshot-tests.md)。对接口 JSON 做快照测试，屏蔽动态时间戳和随机 ID。

### 领域数据

- [持久化状态机](26-state-machine.md)。定义状态转移规则，验证幂等重放与持久化。
- [复式账本](27-ledger.md)。记复式分录，执行转账并核对试算平衡。
- [共识与复制状态机](28-consensus.md)。运行由 Raft 节点组成的复制状态机。
- [增量预聚合（Rollups）](30-rollups.md)。按时间窗口预聚合业务数据，并回填或重算历史区间。

## 怎么读

按正文的文件名在项目目录创建 `Cargo.toml` 与源文件。启动服务时保留第一个终端，再用另一个终端执行「验证」中的请求并对照预期输出。

遇到启动、编译或请求错误，查阅[常见问题](troubleshooting.md)。想直接运行完整工程，可浏览[案例与示例](../../examples/README.md)。

## 继续查阅

- [运行模型](../MODEL.md)说明什么时候用业务接口、后台任务和有状态实体。
- [配置参考](../CONFIGURATION.md)给出配置键和默认值。
- [官方插件接入指南](../../crates/plugins/docs/README.md)列出按需启用的扩展及其 feature。
- [部署指南](../../deploy/README.md)说明如何打包、配置探针和上线。
