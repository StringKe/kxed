# kxed 上手教程

教程按主题分篇，每篇是一个独立工程，先给能运行的完整代码，再给验证命令和常见写法。

## 分篇

1. [起点](01-start.md)：一个 binary，一条 HTTP 路由
2. [HTTP 路由](02-http.md)：handler、`#[derive(ConfigSection)]`、路由分组中间件、上下文的方法、`AppErr`、幂等键请求头、关系数据库的最短写法与自动化测试
3. [WebSocket](03-websocket.md)：连接、topic 广播、推送、浏览器频道订阅、presence channel 成员表、断开用户与连接存活
4. [后台任务](04-tasks.md)：`#[task]`、提交 builder 与 `output()`、重试、失败钩子、任务链 `.then` 与 `.catch`、唯一任务、批次进度、死信、优先级、队列与暂停、互斥键、限速与全局并发
5. [Cron](05-cron.md)：周期计划、自定义指标、补跑与重叠、更换与取消
6. [Resident](06-residents.md)：有状态房间、重建与调用错误
7. [Event 订阅](07-events.md)：`emit`、三种 `#[on]` 订阅与 durable 去重
8. [配置](08-config.md)：typed section、来源优先级与预检
9. [运维命令](09-commands.md)：binary 自带的内建命令、`#[derive(Command)]` 与命令进程
10. [跑多进程](10-cluster.md)：两个进程组成集群，放置与 quorum
11. [Result dispatch](11-dispatch.md)：等一次函数结果，错误分类与重发
12. [Search](12-search.md)：用 `SeaOrmPlugin` 连库、`SeaOrmPlugin::migrate` 建业务表，再做归档与全文检索
13. [认证](13-auth.md)：登录、受保护路由、撤销、确认密码后才能改密与 TOTP 管理的入口、角色与权限、按 URL 授权、对象级授权与代发起人授权的 `TaskIdentity`
14. [HTTP 扩展](14-http-extras.md)：SSE、上传、静态文件、多语言文案、模板、按账户限流、缓存与对象存储
15. [TLS、HTTP/2 与 gRPC](15-tls-grpc.md)：HTTP/2、进程内 TLS、反向代理之后的客户端 IP 与 gRPC
16. [关系数据库](16-database.md)：分页列表、增删改查、路由模型绑定、请求体校验、按角色保护写操作、按租户隔离、冲突重放事务、第二个数据库与乐观锁
17. [通知](17-notifications.md)：站内信随业务事务落库、在线推送、已读与死信重放
18. [签名 URL、加密与 webhook](18-signing-webhooks.md)：`app.key`、签名链接、加密 cookie、入站 webhook 验签与重放去重
19. [JSON API](19-api.md)：分页列表、`router.api` 生成 OpenAPI 文档、调用第三方 HTTP API 与用户注册登录
20. [迁移与演示数据](20-migrations.md)：写迁移、`migrate` 命令回滚与重做、Seeder、Factory 与测试库

按现象查原因见 [排查](troubleshooting.md)，它不是独立工程，不编号。

## 怎么读

每篇从空目录开始，按「写代码」一节建出 `Cargo.toml` 与 `src/main.rs` 等文件即可运行，可以从任意一篇读起。把多数后端能力组合进一个 binary 的参考实现是 [`examples/full-backend`](../../examples/full-backend/README.md)，它的 README 列出覆盖了哪些能力，没覆盖的指向各自可运行的出处。

各篇的验证命令假设进程在另一个终端里用 `cargo run` 运行，`127.0.0.1:8080/tcp` 没有被别的程序占用。改完代码要重启进程再验证。预期输出里的 `<n>` 代表一个正整数，例如随运行时长增长的计数或进程 pid。验证结果与预期不一致时看[排查](troubleshooting.md)。

教程回答「怎么做」。能力边界、状态机与容量合同在 [`MODEL.md`](../MODEL.md)、[`SPEC.md`](../SPEC.md) 与 [`RESIDENT.md`](../RESIDENT.md)，教程只引用，不重复。遇到不认识的术语查 [术语表](../GLOSSARY.md)，开始前先读它开头列出的 9 条必读术语。直接依赖 `kxed-core` 与 capability crate 的写法属于 plugin 作者，见 [`PLUGIN.md`](../PLUGIN.md)。

## 下一步读哪一份

| 接下来要做的事 | 读这一份 |
|---|---|
| 给应用加现成或能从配置同步构造的业务 state（Mailer、HTTP client） | `App::provide` 或 `App::provide_with`，见 [HTTP 路由的上下文方法](02-http.md#上下文的方法) |
| 连关系数据库、建业务表与启动迁移 | 完整的增删改查工程见 [关系数据库](16-database.md)，feature、`database.url` 与 `ctx.db()?` 的接入步骤在它的第一节；迁移命令、Seeder 与测试数据见 [迁移与演示数据](20-migrations.md)；[SeaORM plugin](../../plugins/seaorm/README.md)：`SeaOrmPlugin` 提供连接池、健康探测与关闭，handler 取连接与查询见 [State 与 lifecycle](../../plugins/seaorm/README.md#state-与-lifecycle)，[业务表迁移](../../plugins/seaorm/README.md#业务表迁移) 写 `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(..))`，Fly 账户表的迁移并进同一个 `Migrator`，见 [Fly 教程的表与迁移](../FLY-GUIDE.md#表与迁移)；业务表上的全文检索见 [检索](12-search.md) |
| 给应用加后台常驻 service、健康检查、停机收尾或自己的 HTTP 中间件 | [`PLUGIN.md`](../PLUGIN.md)，第 1 节五分钟能跑通一个 Plugin |
| 选用 SeaORM、Security、Session、Cache、Redis、Object Store、Templates 等官方插件 | [官方插件总表](../../plugins/README.md)，列出每个插件的 facade feature 与配置入口 |
| 查任一配置键的默认值、环境变量写法与预检范围 | [配置参考](../CONFIGURATION.md) |
| 公网暴露、来源地址采信与集群信任边界 | [`SECURITY.md`](../../SECURITY.md) |
| 把房间、账号这类实体放到真实存储上，理解接管门控、fence 与容错边界 | [`RESIDENT.md`](../RESIDENT.md) |
| 浏览器 cookie 登录、JWT、可撤销 token 与 session 的边界，多进程共享认证存储 | [`AUTH.md`](../AUTH.md) |
| 按具体对象授权，例如只有作者能改文章 | [认证的对象级授权](13-auth.md#对象级授权)，结论与状态码见 [认证合同的对象级授权](../AUTH.md#对象级授权)；可运行的版本是 full-backend 的 `GET /reports/{id}` |
| 调用第三方 HTTP API，按上游结局重试，测试里替换上游 | [JSON API 的调用第三方 HTTP API](19-api.md#调用第三方-http-api)，失败分类与 `HttpFake` 见 [http-client README](../../plugins/http-client/README.md)；可运行的版本是 full-backend 的 `GET /rates/usd` |
| 给 JSON 接口生成 OpenAPI 文档与 API 参考页（Laravel 的 Scramble、L5-Swagger） | [JSON API 的 OpenAPI 文档](19-api.md#openapi-文档)：handler 上写 `#[utoipa::path]`，路由表写 `router.api(routes!(..))`；配置键与安全方案见 [openapi README](../../plugins/openapi/README.md)；可运行的版本是 full-backend 的 `/openapi.json` |
| 不用 Fly 的 JSON 后端要用户表、注册、登录与两步验证（Laravel Fortify、Loco 的 `/api/auth`） | [JSON API 的用户账户与登录](19-api.md#用户账户与登录)：`AuthPlugin::new().with_accounts()` 建表，handler 用 `ctx.accounts()?` 注册、登录与改密；停用、运维命令与 TOTP 管理的细节见 [auth README 的 SeaORM 账户表](../../plugins/auth/README.md#seaorm-账户表) |
| 接收 Stripe、GitHub、Standard Webhooks 等第三方的 webhook 回调并验签 | [签名与 webhook 的接收 webhook](18-signing-webhooks.md#接收-webhook)，签名格式与时间窗见 [SPEC 的加密与签名](../SPEC.md#加密与签名) |
| 多个租户共用一张表，按登录身份的租户隔离读写 | [关系数据库的按租户隔离数据](16-database.md#按租户隔离数据) 与 [SeaORM plugin 的多租户作用域](../../plugins/seaorm/README.md#多租户作用域) |
| 两个人同时编辑同一条记录时后提交的不覆盖先提交的，连第二个数据库，死锁与序列化冲突时自动重放整个事务 | [关系数据库的事务、第二个数据库与乐观锁](16-database.md#事务第二个数据库与乐观锁) |
| 浏览器按 topic 自己订阅，服务端按规则放行 | [WebSocket 的频道与浏览器客户端](03-websocket.md#频道与浏览器客户端) |
| 显示房间里有谁在线，进出时通知其他成员 | [WebSocket 的 presence channel](03-websocket.md#presence-channel) |
| 不开端口写接口、WebSocket 与 Task 的测试，冻结或拨动时钟 | [HTTP 路由的自动化测试](02-http.md#自动化测试)（`TestApp`、`TestClock`）与 [testing README](../../crates/kxed/src/testing/README.md)；Livecell 与 Fly 页面的测试见 [Livecell 的组件测试驱动](../LIVECELL.md#组件测试驱动)（`LiveTest`） |
| 给用户发站内信与在线通知，分清 push、broadcast 与 notify | [通知](17-notifications.md)，三者的区别见 [术语表的 push、broadcast 与 notify](../GLOSSARY.md#pushbroadcast-与-notify) |
| 发布或迁移时让业务路由回 503，自己的浏览器照常访问 | [内建命令](09-commands.md#内建命令) 的 `down` 与 `up`，范围与多进程行为见 [维护模式](../../crates/kxed/src/protocol/http/maintenance/README.md) |
| 把 5xx、panic、最终失败的 Task 送到告警或 Sentry | [排查](troubleshooting.md) 开头的错误上报一段，事件来源与投递见 [错误上报合同](../../crates/core/src/report/README.md) |
| 网关与 worker 分开部署，按错误 code 重发 dispatch 调用 | [result-dispatch 示例](../../examples/result-dispatch/README.md) |
| SSE、上传、静态文件、进程内 TLS 与 HTTP/2 的独立应用与测试 | [http-features 示例](../../examples/http-features/README.md) |
| 发事务邮件，按 SMTP 结果重试或进死信 | [mailer 示例](../../examples/mailer/README.md) |
| 用 `.proto` 生成的 gRPC 服务与 HTTP 共用端口 | [grpc 示例](../../examples/grpc/README.md) |
| 换外部检索引擎、删除后同步索引、全量导入 | [search 示例](../../examples/search/README.md)，引擎与配置见 [Search](../../plugins/search/README.md) |
| 搞清楚框架给了什么、边界在哪、Task 与 Event 的生命周期差别 | [`MODEL.md`](../MODEL.md) 是心智模型，[`SPEC.md`](../SPEC.md) 是逐条产品行为 |
| 编写 CRUD 与关联页面 | [Fly 教程](../FLY-GUIDE.md) 与 [Fly 合同](../FLY.md) |
| 只用 Livecell 写自有组件，理解 mount、event、render 与重挂 | [Livecell 运行时合同](../LIVECELL.md) 与 [livecell-foundation 示例](../../examples/livecell-foundation/README.md) |
| 使用表格、字段、动作与面板组件 | [SDUI 合同](../SDUI.md)，自定义字段与主题见 [扩展指南](../LIVECELL-COMPONENT.md) |
| 给业务表加创建、修改与软删除的审计列，操作者取自 `current_actor()` | [审计字段](../AUDIT.md) |
| 把 Resident 状态放进 SQL，用 fence 挡住前任的迟到写入 | [`examples/resident-sql`](../../examples/resident-sql/README.md) |
| 密码加 TOTP 登录、租户与行级授权、跨节点重挂的完整多租户后台 | [fly-tenant 示例](../../examples/fly-tenant/README.md) |
| Livecell 在多进程下的页面转发、跨进程推送、共享上传与重挂 | [livecell-cluster 示例](../../examples/livecell-cluster/README.md) |
| 给业务 TCP 换成自己的分帧协议 | [custom-tcp-framer 示例](../../examples/custom-tcp-framer/README.md) |
| 自定义 Plugin 的依赖、资源、托管任务与退出 | [plugin-lifecycle 示例](../../examples/plugin-lifecycle/README.md) |
| Task 的优先级、队列隔离与死信运维 | [task-queues 示例](../../examples/task-queues/README.md) |
| 在一个 binary 里组合 Security、Session 等官方 plugin | [plugin-stack 示例](../../examples/plugin-stack/README.md) |
| 在应用自己的 crate 里定义 SDUI 字段 | [livecell-custom-field 示例](../../examples/livecell-custom-field/README.md) |
| 部署到容器、EC2 或 Kubernetes | [`deploy/`](../../deploy/README.md)，自有应用的镜像见 [打包自有应用](../../deploy/README.md#打包自有应用)，以及 [`README.md`](../../README.md#多进程与数据) 的「多进程与数据」 |
| 定容量、看性能门槛和当前证据 | [`BENCH.md`](../BENCH.md) |
| 从一个进程扩到多个进程，换掉进程内的数据并核对配置 | [扩容指南](../SCALING.md) |
| 跨机组网、PSK 轮换与跨版本 wire 兼容 | [Fabric 传输](../FABRIC-TRANSPORT.md) |
| 升级 kxed 后按破坏性变化逐项迁移 | [升级指南](../UPGRADING.md) |
| 查会影响应用的未修复缺陷与缺少验证证据的行为 | [已知问题](../KNOWN-ISSUES.md) 的「影响应用的已知问题」 |

[`examples/full-backend`](../../examples/full-backend/README.md) 在一个 binary 里组合第 2 到 10 篇的能力（自定义命令除外）、分页列表、对象级授权与出站 HTTP，另加业务 TCP、业务 UDP、Map 与 MapReduce、放置亲和的结算 Task，以及 Security、Session、Cache、SeaORM、Auth、HTTP client 官方插件。自定义命令、Result dispatch、检索、第 14 篇的 HTTP 扩展、通知、第 16 篇的租户与第 20 篇的 Seeder、Factory 不在其中，各篇本身是可运行的工程，对应示例见上表与 full-backend README。
