# 示例

示例都是普通 consumer，只用框架公开 API；单进程与多进程用同一份源码和 binary，差别只在配置。

在仓库根目录执行 `cargo run --locked -p kxed-example-<目录>`，需要的环境变量写在命令前面。http-features 例外：它按工作目录读取 `config/`、`public/` 与 `locales/`，要先进入 `examples/http-features`。多进程运行要给每个进程配 Fabric 地址与 seed，写法见 livecell-cluster 的 README。

示例用编译期的 crate 目录（`CARGO_MANIFEST_DIR`）作配置根，从仓库任何目录启动都读到自己的 `config/`。这是仓库内示例专用的写法：自己的应用不调用 `App::config`，框架按工作目录读取，部署时用 `KXED_CONFIG_DIR` 指定配置目录，见 [配置教程](../docs/guide/08-config.md)。多数示例只依赖 facade crate `kxed`，应用同样可以直接依赖 capability 与 plugin crate，plugin-stack 就是这种写法。

## 入门

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [hello](hello/README.md) | 最小 HTTP 应用，零配置启动 | 8080 | `curl` 三条路由 |

## HTTP 与协议

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [http-features](http-features/README.md) | SSE、multipart 上传、静态文件、进程内 TLS 与 HTTP/2、MiniJinja 模板、Fluent 多语言与请求体校验；要先进入示例目录再运行 | 8080 | `cargo test --locked -p kxed-example-http-features` |
| [grpc](grpc/README.md) | 从 `.proto` 生成的 tonic service 与业务路由共用端口，service 方法取 `AppCtx` | 8080 | `grpcurl`；`cargo test --locked -p kxed-example-grpc` |
| [mcp](mcp/README.md) | rmcp Streamable HTTP 的 MCP server 挂在业务端口的 `/mcp`，受 Auth 层保护，tool 取 `AppCtx` 调业务 service | 8080 | `curl` 发 `tools/call`；`cargo test --locked -p kxed-example-mcp` |
| [custom-tcp-framer](custom-tcp-framer/README.md) | 业务 TCP 换成自己的 newline 分帧 | 8080、TCP 9443 | `nc` 回显；`cargo test --locked -p kxed-example-custom-tcp-framer` |

## 后台工作

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [task-queues](task-queues/README.md) | Task 优先级、队列隔离、命名 Cron、事务内提交、积压告警与 `task dead` 死信命令 | 8080 | `cargo test --locked -p kxed-example-task-queues` |
| [mailer](mailer/README.md) | 付款后发布 durable Event，订阅经 lettre 发回执邮件；另有带死信的 Task 对照写法，以及经 notify 应用通道发信的发货通知 | 8080、Mailpit 1025 与 8025 | `cargo test --locked -p kxed-example-mailer` |
| [result-dispatch](result-dispatch/README.md) | `#[dispatch]` 跨进程等一次函数结果，按错误分类重发；含网关加 worker 的双进程运行 | 8080、8081 | `cargo test --locked -p kxed-example-result-dispatch` |

## 数据与状态

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [search](search/README.md) | 检索引擎建索引、outbox 同步、查询回表与切换引擎 | 8080 | `cargo test --locked -p kxed-example-search` |
| [resident-sql](resident-sql/README.md) | Resident 状态放进 SQL，用激活 fence 挡住前任的迟到写入，存储中断下的有界结局 | 8080 | `cargo test`；`cargo xtask services rounds --sql pg --only resident-sql` |

## 写 Plugin 与组合官方 plugin

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [plugin-lifecycle](plugin-lifecycle/README.md) | 自定义 Plugin 的依赖、typed state、managed task 与 drain、shutdown 顺序 | 8080 | SIGTERM 后的 stdout；`cargo test --locked -p kxed-example-plugin-lifecycle` |
| [plugin-stack](plugin-stack/README.md) | Security、Session、Auth、Authz、Cache、Redis 与 SeaORM 组合，审计表、乐观锁、事务重放，`#[derive(Command)]` 自定义命令 | 18080 | `cargo test`；`cargo xtask services rounds --sql pg --only plugin-stack` |

## 界面（Livecell、SDUI 与 Fly）

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [livecell-foundation](livecell-foundation/README.md) | 单进程下的字段、校验、表格、详情、仪表盘、编辑器、交互组件、面板骨架与 Fly Resource 四页 | 18082 | `cargo test`；`cargo xtask gate --only browser-regression` |
| [livecell-custom-field](livecell-custom-field/README.md) | 在应用自己的 crate 里用公开扩展点定义 SDUI 字段与主题槽位 | 18081 | `cargo test --locked -p kxed-example-livecell-custom-field` |
| [fly-tenant](fly-tenant/README.md) | Fly 多租户后台：密码加 TOTP 登录、租户与行级授权的订单 CRUD、只给运维的订单设置页、`fly` 账户运维命令 | 8080 | `cargo test`；`cargo xtask fly-cluster`；`cargo xtask gate --only browser-regression` |

## 多进程

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [livecell-cluster](livecell-cluster/README.md) | 两个进程下的 Pinned 页面转发、跨进程推送、共享目录或对象存储上传与重挂 | 18181、18182 | `cargo xtask livecell-cluster-smoke` |

fly-tenant 的「配置」一节与 result-dispatch 的「运行」一节各有自己的多进程写法。

## 参考实现

| 示例 | 演示什么 | 端口 | 怎么验证 |
| --- | --- | --- | --- |
| [full-backend](full-backend/README.md) | 一个 binary 组合 HTTP、WebSocket、业务 TCP 与 UDP、持久 Task 与 Cron、Event、Resident 房间和主要官方 plugin；也是 `deploy/` 全部拓扑运行的 image | 8080、TCP 9443、UDP 9444 | `cargo test`；README「验证」一节的多进程门禁 |

表里的 `cargo test` 是 `cargo test --locked -p kxed-example-<目录>` 的简写。

从零开始写应用见 [上手教程](../docs/guide/README.md)，CRUD 后台见 [Fly 教程](../docs/FLY-GUIDE.md)。仓库门禁与判据见 [贡献指南](../CONTRIBUTING.md#本地门禁) 与 [`docs/BENCH.md`](../docs/BENCH.md)。
