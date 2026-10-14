# 示例

这些应用使用框架公开 API，演示 facade 与直接 package 组合。单进程和多进程使用相同源码与 binary，具体配置和验证方法见各示例 README。

启动命令统一在仓库根目录执行，写法是 `cargo run --locked -p <package>`，需要的环境变量写在命令前面。例外有两类：http-features 按工作目录读取 `config/`、`public/` 与 `locales/`，要先进入示例目录；livecell-cluster 与 fly-tenant 的手动运行要给每个进程配 Fabric 地址或密钥，步骤见各自 README，这两个示例的自动验证分别是 `cargo xtask livecell-cluster-smoke` 与 `cargo xtask fly-cluster`。

| 示例 | 用途 | 启动命令 |
| --- | --- | --- |
| [hello](hello/README.md) | 最小 HTTP 应用 | `cargo run --locked -p kxed-example-hello` |
| [full-backend](full-backend/README.md) | 全部网络协议、持久 Task/Cron/MapReduce、Event、Presence 与 Resident，分页列表、对象级授权与出站 HTTP | `cargo run --locked -p kxed-example-full-backend` |
| [custom-tcp-framer](custom-tcp-framer/README.md) | 自定义有界 TCP framing | `cargo run --locked -p kxed-example-custom-tcp-framer` |
| [plugin-lifecycle](plugin-lifecycle/README.md) | Plugin 依赖、资源、managed task 与退出 | `cargo run --locked -p kxed-example-plugin-lifecycle` |
| [plugin-stack](plugin-stack/README.md) | 配置与官方 Plugin 组合，`#[derive(Command)]` 声明的 `notes touch <id>` 命令提交 Task 后退出；notes 演示乐观锁、重放事务与具名连接 | `cargo run --locked -p kxed-example-plugin-stack` |
| [livecell-foundation](livecell-foundation/README.md) | 字段事件、分页、Fly CRUD 与动作、编辑器、详情和面板组件 | `cargo run --locked -p kxed-example-livecell-foundation` |
| [livecell-custom-field](livecell-custom-field/README.md) | 使用公开扩展点定义字段与主题槽位 | `cargo run --locked -p kxed-example-livecell-custom-field` |
| [livecell-cluster](livecell-cluster/README.md) | Pinned 转发、跨进程推送、共享上传与重挂 | 见 README「手动运行两个进程」 |
| [fly-tenant](fly-tenant/README.md) | Fly 多租户后台：密码加 TOTP 登录、租户与行级授权的订单 CRUD、跨节点重挂 | 见 README「手动运行」 |
| [mailer](mailer/README.md) | 付款后发布 durable Event，`#[on(OrderPaid, durable)]` 订阅经 lettre 把回执发到 JWT 里的用户邮箱（首选写法）；另有带死信的 Task 按 SMTP 结果分类重试的对照写法 | `KXED__AUTH__JWT__SECRET=$(openssl rand -base64 32) cargo run --locked -p kxed-example-mailer` |
| [resident-sql](resident-sql/README.md) | Resident 状态存在 SQL 里，用激活 fence 做条件写 | `cargo run --locked -p kxed-example-resident-sql` |
| [result-dispatch](result-dispatch/README.md) | `#[dispatch]` 跨进程调用、错误 code 与重发判断 | `cargo run --locked -p kxed-example-result-dispatch` |
| [search](search/README.md) | 检索引擎建索引、outbox 同步、查询回表与切换引擎 | `cargo run --locked -p kxed-example-search` |
| [http-features](http-features/README.md) | SSE 推送、multipart 上传、静态文件、进程内 TLS 与 HTTP/2，MiniJinja 模板（`GET /welcome`），Fluent 多语言文案与语言切换（`GET /greeting`、`POST /locale`） | `cd examples/http-features && cargo run --locked` |
| [grpc](grpc/README.md) | 从 `.proto` 生成 tonic service，与业务路由共用端口，service 方法取 `AppCtx` | `cargo run --locked -p kxed-example-grpc` |
| [task-queues](task-queues/README.md) | Task 优先级、队列隔离、命名 Cron，内建命令 `task dead list/retry/purge` 处理死信 | `cargo run --locked -p kxed-example-task-queues` |

## 数据与资源

`full-backend` 的 Task 使用配置的数据源。多进程任务和计划恢复使用共享数据库与 namespace，详见 [Task 存储协议](../capabilities/task/STORAGE.md)。

`livecell-foundation` 的便签使用进程内集合，适合演示自定义 service，重启后不保留修改。真实 SQL CRUD、关联和租户条件由 [Fly SeaORM consumer](../tests/repo/fixtures/fly-seaorm-consumer) 验证。

`livecell-cluster` 手动运行时必须提供每个进程的 Fabric 配置，并设置 `livecell_cluster.shared_dir`（环境变量 `KXED__LIVECELL_CLUSTER__SHARED_DIR`）为全部实例可读的上传目录，并为全部进程设置同一个至少 32 字节的 `livecell_cluster.upload_token_secret`（`KXED__LIVECELL_CLUSTER__UPLOAD_TOKEN_SECRET`）；用 `object-store` feature 构建时改写 S3 兼容存储，桶与凭据取自 `object_store.s3.*`。自动 smoke 负责创建和清理自己的 fixture。

`fly-tenant` 的账户、cookie session、认证记录与订单都在 `database.url`（`KXED__DATABASE__URL`）指向的同一个 SQLite 文件里，种子账户由示例登记的 `DemoSeeder` 经 `db seed` 写入，密码只从 `fly_tenant.seed_password`（`KXED__FLY_TENANT__SEED_PASSWORD`）读取；服务进程启动时只迁移，不写账户。

`resident-sql` 与 `search` 默认把数据写进当前目录的 SQLite 文件（`resident-sql.sqlite`、`search.sqlite`，仓库的 `.gitignore` 已忽略它们），多进程时把 `KXED__DATABASE__URL` 指向共享的 PostgreSQL。`search` 默认的内存引擎只用于单进程。

## 学习入口

初次使用框架见 [上手教程](../docs/guide/README.md)，CRUD 应用见 [Fly 教程](../docs/FLY-GUIDE.md)，基础组件见 [SDUI 合同](../docs/SDUI.md)。测试分工见 [测试目录](../tests/README.md)，全仓门禁见 [贡献指南](../CONTRIBUTING.md)。
