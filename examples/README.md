# 示例

本目录收录的 24 个独立示例全部只调用 kxed 公开 API，单实例与多实例共用同一份源码与同一个 binary。首次运行请先克隆仓库并在根目录执行命令：`git clone https://github.com/StringKe/kxed.git && cd kxed`。

## 入门与 API 契约

| 示例 | 场景与演示能力 | 端口 | 一键运行 |
| --- | --- | --- | --- |
| [hello](hello/README.md) | 最小 HTTP 服务与健康探针；零配置启动业务路由并自带 `/healthz` 与 `/readyz` | 8080 | `cargo run --locked -p kxed-example-hello` |
| [http-features](http-features/README.md) | 常用 Web 服务端能力合集；覆盖 SSE 订阅广播、流式上传校验、静态资源、TLS、HTTP/2、多语言与服务端模板 | 8080 | `cargo run --locked -p kxed-example-http-features` |
| [rpc-clients](rpc-clients/README.md) | 统一契约导出 REST、RPC 与多语言 SDK；同一组 procedure 同时生成 OpenAPI 文档及 TypeScript、Java、PHP 客户端 | 8080 | `cargo run --locked -p kxed-example-rpc-clients` |
| [web-spa](web-spa/README.md) | kxed + Vite 前后端分离与同源 SPA 托管；不放宽安全配置演示同源代理、Cookie 会话、WS 实时订阅、契约同步与 `static_files.spa` | 5173（dev）、8080（生产） | `cd examples/web-spa/web && npm install && npm run dev` |
| [mcp](mcp/README.md) | 业务查询直接导出为 AI 工具服务；挂载 `McpPlugin` 让同一个 `#[query]` 共用 JWT 鉴权暴露 REST、`/_rpc` 与 `/mcp` | 8080 | `KXED__AUTH__JWT__SECRET="$(openssl rand -base64 32)" cargo run --locked -p kxed-example-mcp` |

## 后台任务与跨进程状态

| 示例 | 场景与演示能力 | 端口 | 一键运行 |
| --- | --- | --- | --- |
| [task-queues](task-queues/README.md) | 电商扣款与报表队列隔离；演示 Task 优先级、具名队列并发限额、命名 Cron、同事务投递、积压巡检与死信运维命令 | 8080 | `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2 cargo run --locked -p kxed-example-task-queues` |
| [result-dispatch](result-dispatch/README.md) | 网关向计算节点同步派发实时报价；通过 `#[dispatch]` 与 `CallFailure` 跨进程取回强类型结果并按错误分类退避重发 | 8080、8081 | `cargo run --locked -p kxed-example-result-dispatch` |
| [procedure-cluster](procedure-cluster/README.md) | 跨进程任务接管与有状态房间计数；将 procedure 声明到 `task` 与 `resident` 位置，演示崩溃接管与 quorum 保护 | 8080、8081 | `cargo test --locked -p kxed-example-procedure-cluster`（双节点手工命令见详情页） |
| [resident-sql](resident-sql/README.md) | 有状态计数器落盘 SQL 防脑裂；用单调递增 `fence` 条件写拦截前任实例迟到写入，数据库中断时有界返回 | 8080 | `cargo run --locked -p kxed-example-resident-sql` |
| [consensus-ledger](consensus-ledger/README.md) | 分布式复式账本服务；基于 `ConsensusPlugin` 与 `FileWalLogStore` 实现批量原子转账、线性一致读、切主容错与快照恢复 | 8080 | `cargo run --locked -p kxed-example-consensus-ledger` |
| [search](search/README.md) | 文章库经事务 outbox 同步全文检索；权威数据留在 SQL 表，按引擎主键顺序回表，零代码改动切换内存、数据库或外部引擎 | 8080 | `cargo run --locked -p kxed-example-search` |

## 插件集成与外部协议

| 示例 | 场景与演示能力 | 端口 | 一键运行 |
| --- | --- | --- | --- |
| [plugin-lifecycle](plugin-lifecycle/README.md) | 自定义插件依赖图与优雅停机；演示拓扑启动顺序、共享状态、有界后台工作池及反向 drain 与 shutdown | 8080 | `cargo run --locked -p kxed-example-plugin-lifecycle` |
| [plugin-stack](plugin-stack/README.md) | 七个官方插件组合与审计乐观锁笔记服务；覆盖多环境配置叠加、RBAC 授权、按账户限流导出与自定义运维命令 | 18080 | `cargo run --locked -p kxed-example-plugin-stack` |
| [webhook](webhook/README.md) | 订单发货事件可靠投递外部回调；持久 Task 携带时间戳 HMAC 签名出站发送，按响应状态码退避重试或转入死信 | 8080、订阅方 9000 | `KXED__WEBHOOKS__SUBSCRIBER__SECRET=local-test-secret cargo run --locked -p kxed-example-webhook` |
| [mailer](mailer/README.md) | 订单事务邮件的三种投递模式；对照展示持久事件订阅、带死信 Task 与自定义 `NotifyChannel` 站内信加邮件双写 | 8080、Mailpit 2525 与 8025 | `KXED__AUTH__JWT__SECRET="$(openssl rand -base64 32)" cargo run --locked -p kxed-example-mailer` |
| [grpc](grpc/README.md) | gRPC 服务与 HTTP 路由同端口共驻；编译期纯 Rust 解析 `.proto`，在 tonic 方法内提取 `AppCtx` 并映射结构化状态码 | 8080 | `cargo run --locked -p kxed-example-grpc` |
| [custom-tcp-framer](custom-tcp-framer/README.md) | 自定义按行分帧的业务 TCP 服务；挂载 `Decoder` / `Encoder` 限制单帧内存，与 HTTP 共用 Presence 连接表和停机流程 | 8080、TCP 9443 | `cargo run --locked -p kxed-example-custom-tcp-framer` |

## 服务端驱动界面（Livecell、SDUI 与 Fly）

| 示例 | 场景与演示能力 | 端口 | 一键运行 |
| --- | --- | --- | --- |
| [livecell-foundation](livecell-foundation/README.md) | 纯 Rust 服务端驱动界面组件全景；单实例覆盖表单即时校验、URL 同步表格、树形拖拽、SVG 图表、富编辑器与 Fly 四页 | 18082 | `cargo run --locked -p kxed-example-livecell-foundation` |
| [livecell-custom-field](livecell-custom-field/README.md) | 应用内扩展自定义星级评分表单控件；不改框架源码即可复用统一标签、必填提示、无障碍属性与链式方法 | 18081 | `cargo run --locked -p kxed-example-livecell-custom-field` |
| [livecell-cluster](livecell-cluster/README.md) | 多实例有状态页面的透明转发与崩溃恢复；演示 Pinned 归址代理、跨节点广播、共享上传锁以及 owner 节点断连重挂 | 18181、18182 | `cargo xtask livecell-cluster-smoke`（双节点手工命令见详情页） |
| [fly-tenant](fly-tenant/README.md) | 多租户订单履约与平台运维后台；支持密码加 TOTP 登录、租户及创建人行级隔离、实时发货看板与 `fly` 账户命令 | 8080 | `cargo test --locked -p kxed-example-fly-tenant`（初始化与运行步骤见详情页） |

## 完整应用与官方站点

| 示例 | 场景与演示能力 | 端口 | 一键运行 |
| --- | --- | --- | --- |
| [full-admin](full-admin/README.md) | 电商运营后台「星河数码旗舰店」；商品、库存、订单、优惠券与经营图表同一套代码在侧栏、顶栏、混合与紧凑四种布局切换 | 18083 | `cargo run --locked -p kxed-example-full-admin` |
| [full-backend](full-backend/README.md) | 全协议与全能力综合后端服务；集成 HTTP、WebSocket、TCP/UDP、Task/MapReduce、Resident 游戏房间及主要官方插件，也是 `deploy/` 标准镜像 | 8080、TCP 9443、UDP 9444 | `cargo run --locked -p kxed-example-full-backend` |
| [site](site/README.md) | kxed.dev 官方文档与在线交互站点；使用 Livecell 与 SDUI 渲染可缓存静态首屏、文档内嵌真实组件预览与后端能力沙盒 | 18084 | `cargo run --locked -p kxed-example-site` |

## 外部依赖与多实例运行

- **默认零外部依赖**：绝大多数示例默认使用进程内集合或本地 SQLite 文件启动，仓库内通过编译期 `CARGO_MANIFEST_DIR` 自动定位自带的 `config/` 与静态资源（自有业务工程直接按工作目录或 `KXED_CONFIG_DIR` 读取，见 [配置教程](../docs/guide/03-config.md)）。
- **本地邮件测试**：[mailer](mailer/README.md) 的自动化测试内置模拟 SMTP 服务；手工体验收信时用 Docker 启动 Mailpit（宿主机 SMTP `2525`、Web 收件箱 `8025`）。
- **外部数据库与缓存**：[full-backend](full-backend/README.md)、[plugin-stack](plugin-stack/README.md)、[resident-sql](resident-sql/README.md) 与 [search](search/README.md) 支持通过环境变量切到 PostgreSQL、MySQL、Redis 或外部检索引擎，本地容器准备方式见 [贡献指南的本地测试服务](../CONTRIBUTING.md#本地测试服务)。
- **多实例集群**：本机启动多个节点时，为各实例分配独立的 `server.http.bind` 并开启 `fabric.discovery.mode` 自动发现（或互指 `fabric.seeds`），完整命令见 [livecell-cluster](livecell-cluster/README.md) 与 [procedure-cluster](procedure-cluster/README.md)。
- **进阶阅读**：从零编写应用见 [上手教程](../docs/guide/README.md)，搭建管理后台见 [Fly 教程](../crates/livecell/docs/FLY-GUIDE.md)，门禁与性能判据见 [贡献指南](../CONTRIBUTING.md#本地门禁) 与 [`benchmark/docs/BENCH.md`](../benchmark/docs/BENCH.md)。
