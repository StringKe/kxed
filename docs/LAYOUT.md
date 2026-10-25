# 仓库布局

`kxed` workspace 交付 Rust backend framework、可独立组合的能力 crate、官方 integration plugin、可运行应用、benchmark 和部署示例。根 `Cargo.lock` 是 framework、example 和 benchmark 的唯一依赖锁；nightly 独立 workspace `fuzz/` 的 `fuzz/Cargo.lock` 由 `cargo xtask fuzz lock` 从根锁派生，共有包的版本与来源必须与根锁一致，由 gate 的 `fuzz-check` 校验。

facade crate `kxed` 提供完整默认 assembly，但不是强制依赖边界。应用和第三方可以直接依赖 `kxed-core`、`kxed-task`、其他能力 crate、官方 `kxed-plugin-*` package 或第三方 plugin。facade feature 与 `kxed::plugins` 只缩短导入路径，不改变类型、生命周期或组合权。facade feature 只选择依赖，不绕过 lifecycle，不隐式创建外部连接；官方 plugin 反向依赖 facade 或 `kxed-fabric` 会形成 Cargo cycle。

## 1. 分层和依赖方向

```text
application
  |-- kxed facade
  |     |-- App and protocol surface
  |     `-- complete framework assembly
  |
  `-- direct assembly
        |-- kxed-core lifecycle/config/testing contracts
        |-- kxed-task and selected capability crates
        `-- official or third-party plugin crates

framework capability and plugin layer
  -> narrow Fabric services
  -> kxed-fabric substrate
```

Fabric 位于 Plugin 之下。它不注册 Plugin identity，不参加 Plugin dependency graph，也不作为应用可替换的业务模块。assembly 在 Plugin `build/start/ready` 前启动 `FabricKernel`，把窄能力接口注入 lifecycle host；Plugin graph 完成 begin_drain、drain 与 shutdown 后才停止 Fabric。

合法 Cargo 依赖方向为：

```text
kxed-macros <- kxed-core
kxed-core <- kxed-fabric
kxed-core <- kxed-task
kxed-core + kxed-fabric <- kxed-event
kxed-core + kxed-fabric <- kxed-presence
kxed-core + kxed-fabric <- kxed-resident
kxed-macros <- kxed-task / kxed-event / kxed-resident
capability crates + kxed-core <- kxed
kxed-core <- official and third-party plugins
kxed-plugin-seaorm-macros <- kxed-plugin-seaorm
kxed-core + kxed-plugin-seaorm <- kxed-plugin-search
kxed-core + kxed-plugin-seaorm + kxed-plugin-http-client <- kxed-plugin-notify
kxed-core + kxed-plugin-seaorm <- kxed-plugin-features
kxed-plugin-settings-macros <- kxed-plugin-settings
kxed-core + kxed-plugin-seaorm + optional kxed-livecell-fly <- kxed-plugin-settings
kxed-core + kxed-i18n <- kxed-plugin-i18n
kxed-i18n <- kxed-livecell
kxed-livecell <- kxed-livecell-sdui
kxed-livecell-sdui <- kxed-livecell-fly
kxed-core + kxed-livecell + kxed-plugin-i18n <- kxed-plugin-livecell
official plugins <- optional kxed facade features
```

这张表由 `cargo xtask manifest-check` 按 normal 与 build 依赖机检，违反时逐条打印 `crate -> dep`。

约束如下：

- `kxed-core` 拥有 handler context `AppCtx` 与全部上下文共用的 `AppCtxAccess`、HTTP 错误域 `AppErr` 与 `Ws` / `WsFrame` / `WsRoutes` / `ConnectionSink` 组成的 WebSocket 合同；facade、Fabric、integration plugin 与任何 transport 实现都不是它的依赖，它依赖的 workspace 成员只有 `kxed-macros`，用来再导出 `#[derive(ConfigSection)]`，只依赖 `kxed-core` 的第三方 plugin 因此与应用用同一种 section 写法；可选 feature `sea-orm` 引入 `From<sea_orm::DbErr> for AppErr` 与数据库错误分类；
- `kxed-fabric` 不依赖 `kxed-task`、Event、Presence、Resident 或 facade；
- `kxed-task` 是 Task 执行语义的唯一 owner，不依赖 facade，也不依赖 `kxed-fabric`：Task 的 Fabric 接线经 `kxed-core` SPI（`capabilities/task/src/host/routing.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入（`crates/kxed/src/assembly/task_adapter/`、`crates/kxed/src/assembly/cron_placement/`）；
- `kxed-resident` 是 Resident 放置、租约与接管门控的唯一 owner，只消费 Fabric 的 membership 投影、`resident_hosting` 与 `ask`/`tell_acked`，不依赖 facade；
- official plugin 依赖 `kxed-core` 和对应成熟生态库，不反向依赖 `kxed`；plugin 自带的 proc-macro crate（如 `kxed-plugin-seaorm-macros`、`kxed-plugin-settings-macros`）只被该 plugin 依赖，展开路径指向该 plugin 或 facade 的 re-export；
- `kxed-livecell` 是组件 runtime，`kxed-livecell-sdui` 在其上提供类似 Flux UI 的通用组件，`kxed-livecell-fly` 再组合成管理应用；runtime 不认识字段或布局类型，三者都不依赖 `kxed-core`、host adapter、facade 或 Fabric；`kxed-livecell` 的 Fluent 目录与语言协商来自同样不依赖 `kxed-core` 的 `kxed-i18n`，与普通 HTTP 的 `kxed-plugin-i18n` 共用；
- `kxed-plugin-livecell` 把这些独立层接进 kxed lifecycle，依赖 `kxed-core`、`kxed-livecell` 与 `kxed-plugin-i18n`（读唯一一份 `i18n.*` 语言清单，复用 handler 参数 `RequestLanguage`），可选依赖 SDUI、Fly、Auth、Session、SeaORM、Authz 与 Security；跨进程投递经它自己的 `mesh` SPI 由 host 反向注入，不依赖 facade 或 Fabric；
- `kxed` 负责默认 assembly 和便利 re-export，不复制能力 crate 的实现；
- 第三方 package 不需要把 `kxed` 加入依赖图，也不需要使用 facade feature；
- direct assembly 与 facade 使用同一 Plugin、Task、Config 和 request pipeline contract。

## 2. 顶层目录

```text layout
Cargo.toml                 workspace members、feature、[workspace.lints] 和共享依赖
Cargo.lock                 根 workspace 的 locked dependency graph，fuzz 锁从它派生
deny.toml                  release 的 license 步使用的 cargo-deny 许可证白名单
compose.yaml               ignored 真实库测试用的本地数据库、KV 与检索引擎
README.md                  用户入口、Quickstart 和文档索引
CHANGELOG.md               按版本记录用户可见的行为变化
CONTRIBUTING.md            贡献、代码规则和验证入口
SECURITY.md                安全边界和漏洞报告

crates/                    契约内核与 facade，均不实现 Plugin
  core/                    config、Plugin SPI、lifecycle、state、request pipeline、wire 形状登记、testing
  fabric/                  membership、session、mailbox、credit、ack、cancel、transport
  macros/                  task、event、on、dispatch、resident 等 proc macro
  kxed/                    App、默认 assembly、HTTP/WS/TCP/UDP API、日志入口、prelude
  smoke/                   facade 真实进程 smoke binary 与进程测试

capabilities/              默认 assembly 无条件注册的 capability Plugin
  task/                    统一 Task registry、trigger、queue、executor、graph、result、metrics
  event/                   typed Event registry、bounded fan-out 和 Event lifecycle
  presence/                uid route、connection binding、push/broadcast sink 与收敛
  resident/                有状态实体 registry、actor、HRW 放置、租约、接管门控、wire

plugins/                   optional facade feature 选入的官方 integration plugin
  auth/                    可撤销 token、session 身份、JWT、Argon2 与认证存储
  authz/                   domain RBAC authorization
  cache/                   Moka 与 Redis 两种后端的 cache
  features/                功能开关：代码里声明的放量、按 scope 的覆盖表、路由 layer 与运维命令
  http-client/             出站 HTTP 客户端、失败分类、幂等重试与测试 fake
  i18n/                    普通 HTTP handler 的多语言文案（kxed-plugin-i18n）
    catalog/               不依赖 kxed-core 的 Fluent 目录、语言协商与按目录加载（kxed-i18n）
    locales/               内置的 en 与 zh-CN 校验文案，应用目录同名 key 覆盖
    src/                   I18nPlugin、i18n 配置段与 handler 参数 RequestLanguage
    tests/                 配置、HTTP 协商与 lifecycle 的集成测试
  inspect/                 进程内请求调试记录：tracing Layer、有界环形缓冲与运维端口的 `/inspect/requests`
  notify/                  站内信、在线推送与应用通道的 outbox relay、死信与运维命令
  object-store/            S3 兼容对象存储连接、typed config 与 lifecycle
  openapi/                 utoipa OpenAPI 文档生成、`routes!` 登记、文档 JSON 与 API 参考页
  redis/                   Fred Redis/Valkey client
  seaorm/                  SeaORM PostgreSQL、MySQL、TiDB、SQLite 连接池、具名连接、冲突重放事务、乐观锁与业务实体审计列，以及迁移命令、JSON 列表分页、Seeder 与测试数据工具；macros/ 是 `#[audit]`、`#[tenant]` 与 `#[lock_version]` 实体属性宏
  search/                  SeaORM 业务数据的检索、分析与索引写入同步；数据库、内存、Elasticsearch、OpenSearch、ClickHouse、Meilisearch、Typesense 与只读 TiDB Cloud Lake 引擎
  security/                headers、CORS、CSRF、WebSocket Origin、body limit、全局与按路径分档的 rate limit
  session/                 Tower Sessions memory、Redis 或 SQL store
  settings/                运行期设置：带版本的设置组存储、定期重读与 Fly 设置页；macros/ 是 `#[derive(SettingsGroup)]`
  templates/               MiniJinja 服务端 HTML 模板渲染、模板目录配置与 autoreload
  livecell/                Server-Driven UI framework 与它的 kxed integration plugin
    engine/                组件 runtime、HTML 构建、wire protocol、morph、资产三层解析、browser runtime
    sdui/                  schema、字段、布局、动作、表格、详情、仪表盘、通知、面板与导航、表单状态、账户表单、主题
    fly/                   独立应用层 crate：Panel、Resource、CRUD、账户契约与后台主题
    plugin/                lifecycle、HTTP 与 WebSocket 挂载、typed config、资产路由、跨进程转发与重挂

examples/                  可运行普通 backend
  hello/                   最小 HTTP application
  full-backend/            全协议、Task 三种 mode、四种 trigger、Event、Presence、分页、Policy 与出站 HTTP
  http-features/           SSE、multipart、静态文件、TLS、HTTP/2、多语言、请求校验与服务端模板
  grpc/                    .proto 生成的 tonic service 与业务路由共用公网端口，service 方法从请求扩展取 AppCtx、提交 Task，错误经 kxed::grpc::status 转成 gRPC 状态
  custom-tcp-framer/       partial read、连续 frame 和自定义 framing
  plugin-lifecycle/        custom Plugin、typed state、managed task、shutdown
  plugin-stack/            Config、request hooks、官方 integration 组合与 handler 内按账户限流
  livecell-foundation/     官方 Livecell 底座单进程示例：字段、校验、提交面、morph、navigate、notify、upload、realtime、表格、只读详情、仪表盘、交互组件
  livecell-custom-field/   SDUI 扩展点示例：example crate 自定义字段类型与主题槽位
  livecell-cluster/        Livecell N>1 示例：Pinned 归址、跨节点代理、共享存储上传、store 快照重挂
  fly-tenant/              Fly 多租户后台：SeaOrmAccountService 接 SQLite、TOTP 与恢复码、租户与行级授权的订单 Resource
  mailer/                  事务邮件：lettre 把回执发到 JWT 里的用户邮箱，带死信的 Task 按 SMTP 结果分类重试，durable 订阅发付款回执，notify 应用通道发发货通知，mail 与 access 两段 typed 配置
  mcp/                     rmcp Streamable HTTP 的 MCP server 经 App::axum_router 挂在业务端口，受 Auth 层保护，tool 从请求扩展取 AppCtx 调业务 service
  resident-sql/            Resident 状态存在 SQL，激活 fence 条件写
  result-dispatch/         #[dispatch] 跨进程调用、错误 code 与重发判断
  search/                  Search 建索引、outbox 同步、查询回表与引擎切换
  task-queues/             Task 优先级、队列隔离、死信运维路由与 .within 下单事务，Task 存储沿用文件 SQLite 业务库，每分钟按积压阈值发布业务事件的命名 Cron

benchmark/                 唯一性能、容量和多进程行为资产
  README.md                release gate、环境和复现命令
  aws/                     AWS 参考环境的多机驱动脚本：分发 binary、按门禁运行与采集
  src/                     共享 harness：进程与资源采样、HTTP 驱动、直方图
    baseline/              基线记录与比较：KXED_BENCH_RECORD、KXED_BENCH_BASELINE
    launch/                本机与 ssh 放置的进程启动、硬件画像与 SHA-256 预检
    bin/                   每个 binary 一个目录，入口是 main.rs
      bench_compare/       两份基线记录的离线比较（cargo xtask bench-compare）
      dispatch_orchestrator/ 原生 Tokio、dispatch、本机与指定 peer Ask 的计算与线程利用对照（诊断入口）
      event_orchestrator/  本机与跨进程的 Event 监听回调、过载、崩溃重入和排空门禁
      fabric_node/         Fabric 多进程被测 backend
      fabric_orchestrator/ Fabric 的 N=1 与 N>1 编排
      gates/               单进程功能与性能 gate（host、capacity、framework 子模块）
      livecell_browser/    Livecell 真实浏览器负载
      resident_node/       Resident 接管被测 backend：存储重建与计数延续
      resident_orchestrator/ Resident 稳态、owner 冻结、crash 接管与网络分区门禁（R0-R11）
      saturate/            各能力面的饱和压测 driver
      surfaces/            各公开协议面与同类框架的吞吐对比
      task_orchestrator/   持久 Task 与 MapReduce 的 N=1/2/4/8/10 性能门禁与分区场景

deploy/                    同一 example image 的配置示例
  compose/                 N=1、NGINX、Caddy、split、依赖栈
  ec2/                     systemd、environment、NGINX、Caddy
  k8s/                     app、split、Gateway API、Ingress、rollback
  observability/           Prometheus scrape、三份 alert rules 与 Grafana dashboard
  template/                打包自有应用的 Dockerfile 模板

tests/                     workspace 级公开行为与 example QA
  runtime/                 真实进程、协议、Task 和退出行为
  deploy/                  image、proxy、Kustomize、manifest 与 observability 静态检查
  repo/                    package consumer fixture

tools/xtask/               全 Rust 自动化：gate、release、reliability、docs-check、code-shape、package、smoke 驱动与部署契约校验
fuzz/                      cargo-fuzz 的 nightly 独立 workspace，不是根 workspace 成员；fuzz/Cargo.lock 由 cargo xtask fuzz lock 从根锁派生
  src/                     target 表 TARGETS 与各 crate 的种子汇总 seeds()
  fuzz_targets/            每个 target 一个 libFuzzer 入口，与 TARGETS 一一对应
  tests/                   校验每个 target 至少有一个被接受的种子，并为 fuzz run 写出种子
  dict/                    按 target 名存放的 libFuzzer 字典
  regressions/             按 target 存放的崩溃样本，cargo xtask fuzz replay 逐个回放
third_party/               打补丁的上游 crate 副本，不是 workspace 成员：sqlx-core 经根 `[patch.crates-io]` 替换，chitchat、fred 改名为 kxed-chitchat、kxed-fred 作 path 依赖
docs/                      产品规格、设计、模型、benchmark 和布局合同
```

`experiments/` 不属于仓库。性能原型、可复现 workload、baseline 和 release threshold 全部归 `benchmark/`；证明完成后仍保留的实现进入语义 crate，不能以实验副本形成第二套 runtime。

`target/`、临时日志、profile 输出和本机集群状态是生成资产，不属于源码或交付物。

## 3. `kxed-core`

`kxed-core` 是 framework contract kernel，不是只存放 Config 的杂项目录。它按职责包含：

```text layout
crates/core/src/
  access/                  按 guard 的角色与权限：Grants、GuardAccess 与注册表；对象级授权 Policy、Decision 与 PolicyRegistry
  audit/                   审计 Actor、actor id 类型配置、操作者作用域与审计列 DDL
  command/                 运维命令合同：Command trait、CommandRegistration 登记、ArgSpec 与 ParsedArgs、Output 表格与记录、CommandProcess 标记、RouteInfo 与 /stat 的 StatSections
  config/                  ConfigSection schema、source precedence、repository、secret 与 validation；credentials.rs 读写加密配置文件，其 fuzz_entry 只在 `fuzz` feature 下编译，供 target `config_credentials` 使用
  crypto/                  app.key 应用密钥、Crypto 加解密、Signer 签名 URL 与 token、require_signature layer、Cookies 与 CookieLayer、webhook/ 的 VerifiedWebhook 入站验签、四种签名格式与 webhooks 配置；fuzz_entry.rs 只在 `fuzz` feature 下编译，供 target `app_signed_token` 与 `webhook_signature` 使用
  handler/                 AppCtx、Authenticated<G> guard extractor、AppErr HTTP 错误域、CallFailure 失败分类、PageQuery/CursorQuery 分页 extractor 与 Collection 响应、`multipart` feature 下的 Multipart 与 FileRule，以及 `sea-orm` feature 下的数据库错误分类与库身份查询（`database_identity`、比对连接池的 `server_identity`，以及按表比对调用方事务的 `table_identity` 与 `same_table`）
  plugin/                  Plugin SPI、dependency/capability graph、manager、lifecycle、health、rollback、state 与 managed task group
  report/                  ErrorReporter 与 ErrorEvent 错误上报合同、ctx.report 业务上报入口、有界队列与上报线程
  request/                 sealed pipeline、RequestContext、GuardName、Identity、IdentitySet、hooks、转发头解析与 ClientIp extractor、navigation.rs 的页面导航 HTML 判定 accepts_html 与站内回跳校验 local_return_path，以及 tenant/ 的 TenantId、CurrentTenant 与 tenant_route layer
  testing/                 feature-gated Plugin、request 与 WebSocket 路由 harness，共享测试期限常量（limits.rs）、TestClock（clock.rs）与恶意回跳样本 HOSTILE_RETURN_PATHS（return_paths.rs）
  transport/               ConnectionSink 写入面 SPI、Ws/WsFrame handler 句柄、WsRoutes 路由表与运维端口的 ManagementRoutes
  capability.rs            ProcessCapabilities 进程 capability 开关
  cbor.rs                  Task、Event、Resident 的 CBOR 业务载荷共用的解码前拒绝规则（内容不定长的 bignum）
  clock.rs                 应用读到的当前时间 now() 与 instant()，测试的 TestClock 在进程内前移或冻结它
  ctx.rs                   kernel 的扩展 trait：全部上下文共用的 AppCtxAccess 与取 Crypto、Signer、Webhook 的 AppCtxCrypto
  ctx_tests.rs             AppCtxAccess 对任意 AsRef<AppCtx> 上下文的行为测试
  execution.rs             ExecutionOrigin 执行来源标记
  http_limit.rs            HttpBodyLimit：facade 注入的核心 HTTP 请求体上限，供 plugin 做启动期校验
  kind.rs                  跨 crate kind 识别 helper
  push_error.rs            PushError：AppCtxPush::push 的失败分类
  push_spi/                按 uid 在线推送的 SPI：UserPush、UserNotice 与注入位 InstalledUserPush，host 实现在 facade 的 assembly/notify_push/
  topology.rs              ProcessTopology：本进程是否处于集群，只升不降，供进程内状态做 N>1 自诊断
  trace.rs                 TraceContext 跨进程 trace 上下文与 facade 注入的 current/instrument hook
  wire.rs                  Uid 与 Reject 投递基元
  wire_shape.rs            WireShape 登记表：宏为 Task、dispatch、Event、Resident 登记的名字与形状指纹，只做诊断
  lib.rs                   curated public exports
```

职责边界：

- Config 复用 `config`、`dotenvy`、`serde` 和 `secrecy`，core 只提供统一 merge、namespace ownership 和 typed validation；
- Plugin manager 解析稳定依赖图，执行 build、start、ready、rollback、begin_drain、drain 和 reverse shutdown；
- typed state 由 lifecycle owner 发布和释放，handler 只取得 `Arc<T>`；
- request pipeline 在启动时组装并 seal，运行热路径不扫描 Plugin registry；
- testing harness 运行真实 lifecycle clock、health、state 和 task ownership，不模拟另一套 manager；
- handler 用 `AppCtx` 取 typed state、config 与 identity，用 `AppErr` 返回 HTTP 状态，两者都不需要 facade；`Ws` 等其他上下文经 `AppCtxAccess` 用同一组方法；
- `#[derive(ConfigSection)]` 由 core 从 `kxed-macros` 再导出，展开到 core 根路径的 `ConfigSection`、`ConfigError` 与登记宏；
- WebSocket 路由从 framework state 里的 `WsRoutes` 注册，handler 签名是 `Fn(Ws) -> Future<Output = Result<(), AppErr>>`，路由表在全部 `start` 之后、第一个 `ready` 之前 seal 一次，`/healthz`、`/readyz`、`/metrics` 与重复路径被拒；
- 运维端口的 plugin 端点从 framework state 里的 `ManagementRoutes`（`crates/core/src/transport/management.rs`）登记，facade 在 transport 的 `ready` 里 seal 一次并只合进分离的运维端口，`/healthz`、`/readyz`、`/metrics`、`/stat` 与重复路径被拒；
- `Ws` 的写入面是 object-safe 的 `ConnectionSink`，实现由 host runtime 提供，core 因此不认识任何具体连接类型；
- core 不拥有 listener、连接实现、成员身份、Task queue、Event fan-out 或 Presence route。

## 4. `kxed-fabric`

`kxed-fabric` 是有界执行 substrate，按协议和所有权组织：

```text layout
crates/fabric/src/
  ask_table/               ask/ack slot、reply channel 与 deadline 跟踪
  codec/                   envelope frame encode/decode 与 validation
  config/                  FabricConfig section、FabricSettings、gossip seed 与 validation
  fuzz_entry/              `fuzz` feature 下给 fuzz/ 的帧、握手、record、Hello 与 gossip 解码入口
  handle/                  FabricHandle owner 与共享状态
    delivery/              tell、ask 与 node/user/topic 投递
    lifecycle/             bootstrap、后台 task 归属与 shutdown
    mesh/                  accept、seed 解析、session 安装与 membership 投影刷新
    placement/             owner 候选视图、quorum 状态与探测
    tests/                 handle 行为测试与共享连接夹具
  membership/              chitchat gossip live view、capability snapshot、gossip AEAD 封装与重放窗口
  placement/               HRW 与 Pinned 候选集、placement 视图摘要、quorum 判定
  session/                 peer session：hello、credit、read、ask、route、presence、remote cancel、shutdown
    hello/                 Hello 编解码、接纳确认与 wire 形状表交换
    presence/              跨节点 Presence 路由与清扫
    secure/                明文 preamble、Noise NNpsk0 握手与 AES-256-GCM record 层
    write/                 帧批次与优先级
    tests/                 握手、读写、record 篡改、取消、信用、Presence 与退出测试
  tests/                   真实 gossip、session 与 quorum 行为集成测试
  auth.rs                  由 PSK 或回环默认 key 派生 Noise PSK、gossip 组密钥与密钥标识
  budget.rs                进程级 wire byte budget
  executor.rs              入站 Tell 与 Ask handler 的执行与 panic 隔离
  inbound.rs               inbound lease 与 idle 收敛
  metrics/                 low-cardinality substrate metrics
  parts.rs                 Envelope 与 reply 的零拷贝 Bytes 分段
  task_gate.rs             TaskAdmissionGates 外部 root 与内部 work 门控
  task_load.rs             Task 执行节点负载 snapshot
  types/                   NodeId、Dest、Envelope、KIND_* 与 payload 容量常量
  wire_shape.rs            Hello 形状表：两端都声明且形状不同的 id 只进诊断，不参与选路与拒收
  lib.rs                   curated public exports
```

Fabric public package 服务 custom assembly 和 framework capability crate，但低层 `NodeId`、session、ask/tell 和 work-selection 类型不由 `kxed::prelude` re-export。应用不通过 Fabric 选择 Task executor、Presence owner 或 Cron occurrence owner。

Fabric 的 queue 同时限制 items 与 wire bytes；payload 使用 `Bytes` 分段持有，header、destination 和 body 不拼成重复大 buffer。membership 发布有界 immutable snapshot，Task、Event 和 Presence 只读 snapshot，不持有可变成员容器。

## 5. `kxed-task`

`kxed-task` 是一个完整能力 crate，不按 trigger 或 mode 拆分 package。它发布同一个 Task contract 和唯一 `TaskPlugin`：

```text layout
capabilities/task/src/
  commands/                `task list/show/cancel`、`task dead list/retry/purge`、`task queue pause/resume/update/list` 与 `cron list/run` 运维命令
  context/                 TaskCtx、MapCtx、ReduceCtx、投递键与 CancellationToken
  cron/                    Cron schedule/occurrence 身份派生、control 与 error
  durable/                 持久执行领取、租约保护、重试检查点、存储时钟、Cron 补跑与结果确认
  entry/                   task entry lifecycle、outcome 与 result 记账
  error/                   公开错误、`CallFailure::class()` 分类与到 AppErr 的 HTTP 映射
  fuzz_entry/              `fuzz` feature 下给 fuzz/ 的远端请求、控制面 wire、存储记录、Cron 表达式与 id 文本解码入口
  graph/                   child graph admission、types 与 result
  host/                    宿主注入的执行路由、跨进程控制与 Cron 放置 SPI
  idempotency/             idempotency fingerprint 与 reservation
  metrics/                 kxed_task_* families、按标签分组的直方图（耗时与队列等待）、label 与渲染
  middleware/              TaskMiddleware、TaskNext 与包住每次 Normal Task attempt 的中间件链
  options/                 crate 内的提交选项、RetryPolicy 两档、IdempotencyKey 与 Cron 计划身份
  registration/            Tasks、TaskRegistration、registry 收集与校验
  registry/                TaskRegisterError 与 child graph registry
  runtime/                 engine、queues、deadline、cron owner 与 graph 记账
    cron/                  显式内存模式的 Cron owner、交接、fence 与 tombstone
    engine/                执行启动与 linked cancellation
    execution/             Normal 与 MapReduce worker、远端 dispatch、执行额度与在途任务
  service/                 TaskService 生命周期、持久化入口、事务内提交（outbox）与 remote execute
    admission/             一次性任务接纳与时间校验
    control/               本机、远端、持久任务的状态、结果与取消，队列暂停与并发、维护状态的共享控制行
    cron/                  Cron 模板接纳、交接、取消与持久存储入口
    dead/                  死信分页与最后一次失败的 code 与文本
  settings/                TaskSettings、队列并发与配置错误
  storage/                 Task 租约与 Cron 原子触发协议、共享控制行与互斥键、存储作用域判定与存储错误
    redis/                 Redis 与 Valkey adapter：Lua 脚本、领取、Cron 与维护
    sql/                   SeaORM SQL adapter：PostgreSQL、MySQL、TiDB、SQLite、outbox 与维护
  submit/                  `ctx.submit(task)` 返回的 Submit builder：时间、键、重试、期限与事务内提交
  task_id/                 TaskId、ChildKey、TaskAffinity 与 kind 派生
  task_plugin/             TaskPlugin lifecycle adapter 与停机预算
  trigger/                 InstanceTrigger、CronSchedule 与 5 field crontab 换算
  capacity.rs              admission 容量上限
  codec.rs                 业务载荷的 CBOR encode/decode，拒绝剩余字节
  contract.rs              NormalTask、MapTask、MapReduceTask 与 TaskSpec
  ctx.rs                   AppCtxTasks：从任何上下文提交 Task、回查 handle 与 Cron
  handle.rs                TaskHandle（`output`、`outcome`）与 TaskResult
  mode.rs                  TaskMode
  outcome.rs               TaskOutcome、CancelOutcome 与 MapReport
  output_error.rs          TaskOutputError 与它到 AppErr 的映射
  result_store.rs          terminal result 存取
  sealed.rs                `#[task(encrypted)]` 输入落库前加密、执行前解开
  status.rs                TaskStatus
  testing.rs               `testing` feature 下 TestApp 的提交记录钩子
  lib.rs                   curated direct-package API
```

mode 恰好是 `Normal`、`Map`、`MapReduce`，trigger family 恰好是 `Now`、`At`、`After`、`Cron`。一次性 public 类型是 `InstanceTrigger::{Now, At, After}`，Cron 使用独立 `CronSchedule` 和 `CronHandle`。这些入口由同一 TaskService、registry、metrics 和 TaskPlugin lifecycle 管理。持久模式通过存储接纳和恢复，显式内存模式使用有界队列、timer 和 result ledger。payload 在 admission 编码一次为 `Bytes`，进程内 queue、timer、retry、child graph 和 handoff 只移动或 O(1) clone 同一 allocation。持久记录与执行信封保留相同业务编码，N=1 仍按同一声明解码执行。

Map 只能产生 Normal child，等待全部 child terminal 后结束，不执行 reduce。MapReduce 复用相同 child flow，再按 ordinal 通过有界流执行 reduce。graph child 使用稳定 key 去重，payload、result、child count、graph bytes 和 reorder window 都有独立上限。

`TaskId` 对应用不透明。direct consumer 与 facade consumer 获得相同 validation、capacity、cancel、retry、deadline 和错误语义。facade 只负责自动把 `TaskPlugin` 接入 assembly，不另写 Task runtime。

## 6. Event、Presence 与 Resident 能力 crate

`kxed-event` 拥有 typed registry、codec identity、subscriber queue、process fan-out、decode/panic isolation 和 metrics。Event 是 server-side best-effort notification，不与客户端 topic、Task 或 Fabric dynamic route 混为一套实现。facade 自动接入该能力，direct assembly 可独立组合。

`kxed-presence` 拥有 uid route、connection binding、`FrameSink` 抽象、snapshot convergence、capacity 和 metrics。它依赖 Fabric 的窄 route service，不向业务公开 owner identity。HTTP/WebSocket/TCP/UDP connection lifecycle 通过公开 capability contract 调用 Presence，不复制 route table。`capabilities/presence/src/fuzz_entry.rs` 只在 `fuzz` feature 下编译，把对端发来的 put、evict 与 sync 帧的解码转给 target `presence_peer_frame`。

topic membership、`push` 与 `broadcast` 的实现属于 facade：topic 表与 fanout 在 `crates/kxed/src/topic/`，push/broadcast 的 Event 编码与跨节点扇出在 `crates/kxed/src/events.rs`。`kxed-presence` 只提供它们需要的 uid route 与 sink，本身没有 topic 模块。

`kxed-resident` 拥有 `#[resident]` 声明 registry、每实体 actor 与 inbox、HRW 放置视图、进程租约、接管门控、`KIND_RESIDENT_CALL`/`KIND_RESIDENT_NOTIFY`/`KIND_RESIDENT_RELEASE` wire 与 `kxed_resident_*`/`kxed_placement_*` metrics。放置正确性依赖 Fabric 的视图一致性 quorum（`fabric.placement.quorum`）：候选集与 quorum 判定由 `kxed-fabric` 从 membership 投影计算，`kxed-resident` 只消费结果。行为合同见 [`RESIDENT.md`](RESIDENT.md)。

Event、Presence 和 Resident 都有独立 package API 与 lifecycle owner。它们不是 facade 私有类型，也不要求 consumer 依赖 `kxed`。

## 7. `kxed` facade 与默认 assembly

`kxed` 拥有普通 backend 的最短入口：

- `#[kxed::main]` 入口、`App` builder、`Running` 和 signal/shutdown ownership；
- axum HTTP Router、WebSocket、业务 TCP、业务 UDP 公开 API；
- Task、Event、Presence convenience surface，按主题收在 `kxed::task`、`kxed::event`、`kxed::resident` 等模块；
- `App::config(ConfigLoader)` 与 `App::provide_with` 的配置组合，`RuntimeConfig` 是 crate 内部类型；
- official plugin feature 与 `kxed::plugins` re-export；
- 精简 `kxed::prelude`。

默认 assembly 是 `kxed` 内部 composition，不是需要应用构造、安装或命名的 plugin collection。`App::new()` 始终建立 Fabric、Task、Event、Presence、运维端点和 framework transport lifecycle；typed capability config 只决定对应 subservice 是否打开 admission。

facade 无条件开启 `kxed-task` 的 `storage-sqlite`，不提供关闭它的 feature。没有 SQL 业务库可沿用时，Task 存储落到 `sqlite://kxed-tasks.sqlite?mode=rwc`（规则见 [配置参考](CONFIGURATION.md) 的 `tasks.storage.url` 行），N=1 零配置的持久 Task 依赖它；做成可选 feature 后，不开这个 feature 又声明了 Task 的应用会在启动时得到 `TaskStoreError::FeatureDisabled`，零配置不再成立。依赖代价按 `cargo tree --locked -p kxed-task --no-default-features -e normal,build` 测得：只开 `storage-sql` 时 180 个 package，开 `storage-sqlite` 时 214 个，多出的 34 个里 sqlx、sqlx-core、rustls 等是任何 SQL 后端都要的公共部分，SQLite 独有的是 `sqlx-sqlite`、`libsqlite3-sys`（`bundled`，构建时用 cc 编译 SQLite C 源码）、`flume`、`atoi`、`pkg-config` 与 `vcpkg`。应用没有任何 Task 声明时默认 assembly 不打开 Task 存储，这些依赖只增加编译时间和 binary 体积，不产生运行期连接或文件。因此保留为默认依赖。

`crates/kxed/src/` 按产品职责组织：

```text layout
crates/kxed/src/
  app/                     App builder、配置与 provide_with、Policy 登记、`App::health_check` 就绪检查、Running、startup、shutdown、Cron 登记与 `#[kxed::main]` 的 run_main；`cli/` 是运维命令的 argv 分发、clap 命令树、渲染、退出码与内建命令（`builtin/`、`stat/`）
  assembly/                默认 assembly：config -> Fabric -> lifecycle graph -> transport，并把 Fabric 实现反向注入 Task 与 Livecell 的 SPI
  connection/              connection 创建、wire 校验、内部 ConnCtx 与 ConnectionSink 实现；`filter.rs` 是 `Ws::filter_outbound` 的回调槽
  context/                 HTTP request guard 与 kxed-core AppCtx re-export（mod.rs），Broadcast 与命令进程里的投递拒绝（delivery.rs）
  grpc/                    `grpc` feature 下把 AppErr 与能力错误转成保留重发语义的 tonic::Status
  logging/                 kxed::logging：RUST_LOG 与 KXED_LOG_FORMAT 驱动的非阻塞 stdout subscriber、Logging::layer 追加的 Layer；命令进程改写 stderr
  mailbox/                 业务 dispatch registry、handler slot 与 local/remote dispatch
  outbound/                connection frame、UDP datagram 队列、sink 与 byte permits
  plugin/                  kxed-core Plugin SPI re-export
  plugins/                 official plugin package 的 feature-gated re-export，`mod.rs` 按 feature 声明，每个 plugin 一个文件
  protocol/                HTTP、WebSocket、TCP、UDP codec 与 connection runtime
  runtime/                 crate 内部的 RuntimeConfig、runtime kernel、连接配额、request id、HTTP 指标、admission 与 lifecycle owner
  telemetry/               `telemetry` 配置段与 `otel` feature 下的 OTLP traces、HTTP semconv 指标导出
  testing/                 PluginHarness 再导出与在临时端口启动整个应用的 TestApp：HTTP（http.rs 的匿名请求、client.rs 的 TestClient 与 TestRequest、response.rs 的 TestResponse 断言、auth.rs 的 acting_as）、WebSocket（ws.rs 的 JSON 收发与断言）、TCP 客户端，Task 提交、Event 发布与 broadcast、push 记录（record.rs），提交断言、tasks()、drain_tasks()、perform()（tasks.rs），Event、broadcast 与 push 断言（events.rs），clock()
  tests/                   facade 行为测试
  topic/                   connection topic membership 与 fanout snapshot；`channels.rs` 是 `App::channel` 的频道规则表，`subscription.rs` 是服务端订阅 `subscribe_topic` 的消息流，`filtered.rs` 在扇出时执行出站过滤
  __private.rs             `#[doc(hidden)]` 的 `kxed::__private`：宏展开引用的实现入口
  api.rs                   framework Result 与 kxed-core AppErr re-export
  ctx.rs                   facade 的扩展 trait：AppCtxPush（push、broadcast、subscribe_topic）、AppCtxPresence（在线查询与 disconnect_user）、AppCtxEvent（emit）
  events.rs                Event websocket frame、push 与 broadcast 适配
  fuzz_entry.rs            `fuzz` feature 下转调入站 request id、traceparent 与 channels 控制帧等解码
  jobs.rs                  Task、Dispatch 与 Resident kind 注册校验
  limits.rs                框架硬上限、下限与缺省值常量，经 `kxed::limits` 公开
  log_window.rs            过载类拒绝日志的按窗口限频
  maintenance.rs           `kxed::maintenance`：维护模式类型的再导出，状态在 Task 共享控制行，没有打开 Task 存储时在业务库的共享控制表，也没有业务库时在工作目录的 `kxed-maintenance` 文件
  prelude.rs               普通 backend 常用类型：TaskCtx、AppCtx 扩展 trait、CronSchedule、具名监听服务
  serialization.rs         框架信封的 postcard 与业务载荷的 CBOR 编码 helper
  tokio.rs                 `kxed::tokio`：整体再导出 tokio，`main` 与 `test` 换成自带 `crate = "kxed::tokio"` 的包装
  lib.rs                   facade public surface
```

HTTP、WebSocket、TCP 和 UDP 不各自成为独立 package。`protocol/http/`、`protocol/ws/`、`protocol/tcp/` 和 `protocol/udp/` 分别拥有协议入口与运行循环，`crates/kxed/src/protocol/connection.rs` 提供 TCP 与 WebSocket 共用的连接接纳和 drain 处理。

`protocol/ws/channels/` 拥有 channels 订阅协议：`App::channel` 与 `App::allow_whisper` 登记（`app.rs`）、`kxed::net::channels()` handler 与 `channels_script`（`mod.rs`）、控制帧编解码（`frames.rs`）、whisper 转发（`whisper.rs`）与浏览器客户端 `client.js`。规则表在 `crates/kxed/src/topic/channels.rs`，判定 SPI `ChannelAuthorizer`、`SharedChannelAuthorizer` 与连接控制 SPI `ConnectionControl` 在 `crates/core/src/transport/ws/`，按 uid 断开的跨进程实现在 `capabilities/presence/src/runtime/disconnect.rs`，撤销后断开的钩子在 `plugins/auth/src/stateful/revoke_hook.rs`。

`protocol/tls/` 负责进程内 TLS：`mod.rs` 是 listener 级握手入口与指标，`reload.rs` 是证书加载与按内容热加载，`tcp_io.rs` 是业务 TCP 的明文与 TLS 读写半边。`protocol/http/` 下 `drive.rs` 驱动 HTTP/1 与 HTTP/2 连接，`negotiate.rs` 做 h2c 前言探测与 h2 builder，`executor.rs` 是 h2 stream 的 tracker executor 与空闲判定，`compression.rs` 与 `static_files.rs` 是响应压缩与静态挂载的接入点，`etag.rs` 是 `Etagged` 与准入层上 GET、HEAD 的 304 判定，`after_response.rs` 在响应 body 析构后执行 `ctx.after_response` 登记的任务，`maintenance/` 是维护模式的 HTTP stage 与放行 cookie。

`assembly/transport/` 负责启动与监督，其中 `bind.rs` 负责监听绑定与 TLS 加载，`exposure/` 负责公网暴露检查与启动期暴露日志，`conflicts.rs` 是预检与 start 共用的监听地址去重，`registrations.rs` 是两者共用的路由与监听登记检查；`runtime/config/server/` 按 `mod`、`http`、`tls`、`h2`、`compression` 拆分 server 配置段；`runtime/lifecycle/` 负责停机，`runtime/udp/` 负责 UDP binding 生命周期。`telemetry/` 是 `otel` feature 的 OTLP 导出与 `telemetry` 配置段，`testing/` 是 `TestApp`、它的 HTTP 请求与响应断言、身份客户端、WebSocket 客户端与提交、发布记录、应用时钟与 Task 执行等待。

根路径只有 `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure` 与宏，其余名字按主题收在 `kxed::app`、`kxed::config`、`kxed::http`、`kxed::net`、`kxed::error`、`kxed::task`、`kxed::event`、`kxed::resident` 等模块，每个名字只有一条路径；完整模块表见 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口)。`kxed::prelude` 导出日常写法用到的 `App`、`AppCtx`、`AppErr`、`ConfigLoader`、`ConfigSection`（trait 与 derive）、`DispatchError`、`TaskCtx`、`NormalTask`、`CronSchedule`、`CronMisfire`、`CronOverlap`、`Resident`、`Handles`、`ResidentCtx`、`Ws`、`WsFrame`，并匿名引入上下文与错误的扩展 trait，清单只在 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) 维护；不暴露 Fabric identity、membership、session、route、steal、tell 或 ask。需要 low-level substrate 的 direct assembly 显式依赖 `kxed-fabric`，避免把内部控制面混入普通应用 API。

## 8. 官方 integration plugin

官方 package 与 facade 便利入口指向同一类型：

| 目录 | facade feature | facade module | 主要实现 |
|---|---|---|---|
| `plugins/security` | `security`、`security-redis` | `kxed::plugins::security` | tower-http、tower-governor；Redis 共享限流 |
| `plugins/session` | `session`、`session-redis`；`seaorm-*` 打开 SQL 存储 | `kxed::plugins::session` | Tower Sessions；`SqlSessionStore` |
| `plugins/auth` | `auth`、`auth-session`、`auth-sqlite`、`auth-postgres`、`auth-mysql` | `kxed::plugins::auth` | jsonwebtoken、Argon2 |
| `plugins/authz` | `authz` | `kxed::plugins::authz` | 自带按 guard 的 principal 与 object 索引 |
| `plugins/cache` | `cache`、`cache-redis` | `kxed::plugins::cache` | Moka；可选 `kxed-plugin-redis` |
| `plugins/features` | `features`，驱动由 `seaorm-*` 选择 | `kxed::plugins::features` | `kxed-plugin-features`：`FeaturesPlugin`、`FeatureRollout` 的 blake3 稳定分桶、覆盖表 `kxed_features` 与受管重读任务、`AppCtxFeatures`、`require_feature` layer、`feature enable`、`feature disable` 与 `feature reset` 命令 |
| `plugins/http-client` | `http-client` | `kxed::plugins::http_client` | `kxed-plugin-http-client`：`HttpClientPlugin` 共享连接池、`AppCtxHttp`、`HttpClientError` 失败分类与幂等重试；`testing` feature 提供 `HttpFake` |
| `plugins/i18n` | `i18n` | `kxed::plugins::i18n` | `kxed-plugin-i18n`：`I18nPlugin`、应用唯一一份语言清单的 `i18n` typed config、handler 参数 `RequestLanguage` 与它读的 `LanguageSetup`；依赖 `kxed-i18n`（`plugins/i18n/catalog`，Fluent 目录与语言协商，不依赖 `kxed-core`） |
| `plugins/inspect` | `inspect` | `kxed::plugins::inspect` | `kxed-plugin-inspect`：`InspectPlugin`、`InspectConfig`、进程内环形缓冲 `InspectedRequests` 与带自己过滤器的 tracing Layer `layer()`；`src/layer/` 从 facade 的 `http.request` span、业务响应事件与 `kxed-plugin-seaorm` 的语句事件累积每个请求的摘要，`src/shape/` 按事件带的方言把 SQL 规整成语句形状，`src/http.rs` 是经 `kxed-core` 的 `ManagementRoutes` 挂在运维端口的 `GET /inspect/requests`；facade 的 `inspect` feature 让 `Logging::init` 装上 Layer |
| `plugins/notify` | `notify`，驱动由 `seaorm-*` 选择 | `kxed::plugins::notify` | `kxed-plugin-notify`：`Notification`、`Channels`、`Recipient`，站内信表、outbox relay 与死信，`AppCtxNotify`，应用通道 `NotifyChannel`；在线推送经 kxed-core `push_spi`，由 facade `assembly/notify_push/` 注入；`http` feature 的 `HttpChannel` 经 `kxed-plugin-http-client` 发出，facade 同时开 `notify` 与 `http-client` 时打开 |
| `plugins/object-store` | `object-store` | `kxed::plugins::object_store` | `kxed-plugin-object-store`：S3 兼容对象存储连接与本机目录后端、`AppCtxObjectStore`、签名 URL、分段读写与句柄的读写缓冲额度（`object_store.read_buffer_bytes`、`object_store.write_buffer_bytes`）、分页列举、带单段 `Range` 的附件下载与内联显示、上传文件写入（`FilePartStore`，feature `multipart`）、图片变体（`src/store/variant/`，`VariantSpec`）；`src/store/range.rs` 与 `src/store/variant/decode.rs` 的 `fuzz_entry` 只在 `fuzz` feature 下编译，供 target `object_range_header` 与 `object_image_variant` 使用 |
| `plugins/openapi` | `openapi` | `kxed::plugins::openapi` | `kxed-plugin-openapi`：utoipa 6 与 utoipa-axum，`OpenApiPlugin`、`routes!`，以及只在 crate 路径导出、facade 不再导出的 `RouteDocs`；facade `Router::api` 用它把登记的路由文档交给 plugin，`kxed-core` 的 `openapi` feature 给分页类型与 `AppErr` 提供 schema |
| `plugins/redis` | `redis` 及 transport feature | `kxed::plugins::redis` | Fred；`AppCtxRedis` |
| `plugins/seaorm` | `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite`，类型 feature `seaorm-decimal`、`seaorm-time`、`seaorm-migration`、`seaorm-object-store`，`testing`（随 facade 的 `testing`） | `kxed::plugins::seaorm`、`kxed::audit`、`kxed::tenant`、`kxed::lock_version` | SeaORM，可选 sea-orm-migration；`kxed-plugin-seaorm-macros` 提供 `#[audit]`、`#[tenant]` 与 `#[lock_version]`；路由模型绑定 `Found<E>` 实现 axum 的 `FromRequestParts` |
| `plugins/search` | `search`，驱动由 `seaorm-*` 选择；外部引擎 `search-elasticsearch`、`search-opensearch`、`search-clickhouse`、`search-meilisearch`、`search-typesense`、`search-lake` | `kxed::plugins::search` | `kxed-plugin-search`：`SearchEngine`、`AnalyticsEngine`、`IndexWriter` 能力 trait，各引擎实现与 outbox 同步 |
| `plugins/settings` | `settings`，驱动由 `seaorm-*` 选择；再开 `livecell-fly` 时选入设置页 | `kxed::plugins::settings` | `kxed-plugin-settings`：`SettingsPlugin`、`SettingsGroup`、设置表 `kxed_settings` 的带版本保存与受管重读任务、`AppCtxSettings`；`fly` feature 的 `src/fly/` 是 Fly 设置页 `SettingsPage`，依赖方向是 settings 指向 `kxed-livecell-fly`；子 crate `kxed-plugin-settings-macros`（`plugins/settings/macros`）提供 `#[derive(SettingsGroup)]` |
| `plugins/templates` | `templates`、`templates-autoreload` | `kxed::plugins::templates` | MiniJinja 服务端模板 |
| `plugins/livecell/plugin` | `livecell`、`livecell-sdui`、`livecell-fly`、`livecell-object-store` | `kxed::plugins::livecell` | `kxed-plugin-livecell`：`LivecellPlugin` lifecycle、`/_livecell` HTTP 与 WebSocket 挂载、`LivecellConfig` typed config、资产路由、语言协商、`mesh` 跨进程 SPI 与重挂；`fly` feature 提供 `FlyAccountPlugin` 账户路由，`fly-seaorm` feature（facade `livecell-fly-seaorm` 选入）提供 `FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database`（都返回组合 plugin `FlyDatabaseAccountPlugin`）；可选 `ObjectStoreUploads` |
| `plugins/livecell/engine` | `livecell` | `kxed::plugins::livecell` | SDUI 组件 runtime（`kxed-livecell`）：component lifecycle、HTML 构建、wire protocol、字段值存储、资产三层解析与编译期资产表（`src/asset/compiled.rs`）、browser runtime |
| `plugins/livecell/sdui` | `livecell-sdui` | `kxed::plugins::livecell::sdui` | 基础组件：字段、编辑器、校验与提交面、布局、动作、表格、详情、仪表盘、通知、面板、导航、账户表单与主题 |
| `plugins/livecell/fly` | `livecell-fly`、`livecell-fly-seaorm` | `kxed::plugins::livecell::fly` | 独立应用层 `kxed-livecell-fly`：Panel、Resource、CRUD、账户契约、后台主题与可选 SeaORM 数据服务 |

`plugins/livecell` 下有四个可独立依赖的 package。`kxed-livecell`、`kxed-livecell-sdui`、`kxed-livecell-fly` 分别拥有组件 runtime、基础组件和应用逻辑，这三层都不依赖 `kxed-core`，runtime 只依赖 `kxed-i18n`；`kxed-plugin-livecell` 是 host adapter，依赖 `kxed-core`、runtime 与 `kxed-plugin-i18n`，`sdui` 与 `fly` feature 分别可选依赖 SDUI 与 Fly，`fly` 提供 `FlyAccountPlugin`，`fly-seaorm` 再打开 Auth 与 Session 的 SQL 存储、依赖 `kxed-plugin-seaorm` 以在预检中认出 `SeaOrmPlugin`，同时打开 `kxed-livecell-fly` 的 `seaorm`，并提供 `FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database`（都返回组合 plugin `FlyDatabaseAccountPlugin`）；一站式入口在 `plugins/livecell/plugin/src/fly/seaorm.rs`，成员角色到 `GuardAccess` 的桥在 `plugins/livecell/plugin/src/fly/grants.rs`。

页面与 Fly 复用 kxed Policy 的桥在 `plugins/livecell/plugin/src/policy.rs` 与 `plugins/livecell/plugin/src/fly/record_access.rs`。四者都不依赖 facade 或 Fabric。SDUI 不依赖 Fly，Fly 不依赖 host adapter。

facade feature `livecell` 选择 host adapter 与 runtime，并隐含 `i18n`（host adapter 读 `kxed-plugin-i18n` 的 `i18n.*` 语言清单并复用它的 `RequestLanguage`），`livecell-sdui` 隐含 `livecell` 并追加基础组件，`livecell-fly` 隐含 `livecell-sdui` 并选入应用层。`livecell-fly-seaorm` 增加数据服务，驱动由已有 `seaorm-*` feature 选择，连接由调用方提供。`kxed::plugins::livecell` re-export adapter，`kxed::plugins::livecell::fly` re-export Fly；跨进程投递由 facade 私有 assembly 在 `crates/kxed/src/assembly/livecell_mesh/mod.rs` 实现 plugin 的 `mesh` SPI 后注入。设计合同见 [`LIVECELL.md`](LIVECELL.md)。

`engine/src/runtime/` 按 mount、dispatch、session 和输出渲染组织组件生命周期，`publish/` 拥有服务端消息到订阅页 `info` 的排队与渲染，`plugins/livecell/engine/src/testing/` 的 `LiveTest` 不经浏览器按 wire 路径驱动页面并断言 HTML、Effect 与派发，`testing/browser/` 是 `testing` feature 下用 headless Chrome 经 CDP 驱动已运行应用的 `LiveBrowser`。`plugin/src/forward/` 中 `wire/` 拥有转发编码，`stream/` 拥有流式响应，`socket/` 拥有 WebSocket 转发与消息序列；`plugin/src/fly/` 拥有账户 HTTP、session 与身份接线。SDUI 的 `schema/theme/fields/` 和 `schema/theme/table/` 分别归集字段与表格主题，`account/` 只包含呈现组件。Fly 的 `panel/` 负责应用注册与入口权限，`dashboard/` 拥有仪表盘页的契约与按卡片取数，`account/` 定义 service 契约，`assets/` 拥有后台主题；`resource/pages/` 拥有 CRUD 页面，`plugins/livecell/fly/src/resource/contract.rs` 拥有 Resource 与 service 合同，`seaorm/` 提供可选数据服务适配，`seaorm/account/` 是 `AccountService` 的参考实现。

运维命令放在各 owner crate 里，用 `#[derive(Command)]` 加 `#[command(owners = [P])]` 登记：`plugins/seaorm/src/commands.rs`（`migrate status/up/down/reset/refresh/fresh`，迁移锁、擦除层与 `fresh` 的删表在 `plugins/seaorm/src/migration/`）、`plugins/seaorm/src/seed/command.rs`（`db seed`）、`plugins/search/src/commands/`、`plugins/features/src/commands.rs`（`feature enable/disable/reset`）、`plugins/notify/src/commands/`（`mod.rs` 是 `notify status` 与 `notify dead list/retry/purge`，`recipient.rs` 是 `notify recipient update`）、`plugins/auth/src/commands/`（`mod.rs` 是 `auth session list/revoke/prune`，`accounts.rs` 是 `with_accounts()` 账户表的 `auth user`，`totp.rs` 是 `auth totp`）、`plugins/session/src/commands.rs`、`capabilities/resident/src/commands.rs` 与 `plugins/livecell/plugin/src/fly/commands/`。

derive 的展开在 `crates/macros/src/expand/command/`；命令读密码与密钥的提示在 `crates/core/src/command/secret_input.rs`（`prompt_password`、`prompt_secret`），auth 与 Fly 的账户命令共用。

Fly 账户命令在 `plugins/livecell/plugin/src/fly/commands/`（`mod.rs` 放公共判定，`AccountError` 到 `AppErr` 的映射在 `plugins/livecell/plugin/src/fly/account_error.rs`，对外经 `FlyAdmin`，它在 `plugins/livecell/plugin/src/fly/admin/`，`mod.rs` 是写入入口，`audit.rs` 核对登记的角色并写审计日志，`names.rs` 是命令用的名字检查；`tenant.rs`、`user.rs`、`member.rs`、`totp.rs` 各放一组命令）；Fly 账户管理合同在 `plugins/livecell/fly/src/account/admin.rs`，账户查询、停用与删除的 SeaORM 实现在 `plugins/livecell/fly/src/seaorm/account/roster.rs`，用户名规整在 `plugins/livecell/fly/src/seaorm/account/username.rs`，`migration.rs` 的第三条迁移把旧表转成 `utf8mb4_bin` 并改写旧用户名，第四条在 `indexes.rs`，建成员表的 `(tenant_id, user_id)` 索引与 PostgreSQL 的用户名前缀索引。

内置成员页与用户管理页在 `plugins/livecell/fly/src/account/resources/`：`mod.rs` 放两页共用的调用者判定、密码确认与列，`roles.rs` 放 `TenantRoles`、`TenantRole`、`Operators` 与核对 `OperatorsError`，`recent.rs` 放 mount 内复用读数的缓存，`admin_log.rs` 写两页授予或改变访问的写入日志，`members/` 与 `users/` 各有 `mod.rs`（合同与操作；`users/` 的 `ResourceContract` 实现在 `contract.rs`）与 `presentation.rs`（表格、表单、详情与动作声明），开通租户在 `plugins/livecell/fly/src/account/resources/users/provision.rs`；host 侧取得入口是 `plugins/livecell/plugin/src/fly/resources.rs` 的 `FlyAccounts::members_resource` 与 `users_resource`，`with_roles` 与 `with_operators` 的登记与预检在 `plugins/livecell/plugin/src/fly/session/roles.rs`。

内置队列页与死信页在 `plugins/livecell/fly/src/ops/`：`admin.rs` 是数据面 trait `QueueAdmin` 与它交出的 `QueueStatus`、`DeadLetter`、`DeadLetterPage`，`gate.rs` 是运维页面共用的开放判定（`Operators` 加应用给出的角色），`queues.rs` 与 `dead_letters.rs` 各是一页的合同、呈现与动作；`QueueAdmin` 的 `TaskService` 实现与发布它的私有 plugin 在 `crates/kxed/src/assembly/fly_queue_admin/mod.rs`，由默认 assembly 在 `livecell-fly` 下注册在 Task 之后、应用 plugin 之前。请求记录页 `requests.rs`（`RequestsResource`）读 `request_log.rs` 的数据面 trait `RequestLog` 与它交出的 `InspectedRequest`、`InspectedStatement`、`InspectedLog`；包装 `kxed-plugin-inspect` 缓冲的实现与发布它的私有 plugin 在 `crates/kxed/src/assembly/fly_inspect/mod.rs`，由默认 assembly 在 `livecell-fly` 与 `inspect` 下注册在应用 plugin 之前。

Panel 顶栏的两项在 `plugins/livecell/fly/src/panel/`：`search/` 是全局搜索（`mod.rs` 是数据源、各组列表地址的 Panel 准入与分组汇总，`group.rs` 是单个 Resource 的取数与逐条权限核对），`notifications/` 是通知中心（`mod.rs` 是数据面 trait `PanelNotificationSource` 与它交出的 `PanelNotification`、`PanelNotificationPage`，`inbox.rs` 是页面上的状态与事件，`render.rs` 是铃铛与 Drawer），`page/` 是包住内层页面的外壳，`render.rs` 组合侧栏、面包屑与顶栏。`PanelNotificationSource` 的站内信实现、发布它的私有 plugin 与在线推送时刷新页面的 `refresh` 在 `crates/kxed/src/assembly/fly_notifications/mod.rs`，由默认 assembly 在 `livecell-fly` 与 `notify` 下注册在应用 plugin 之前，`assembly/notify_push/` 在推送时调用 `refresh`。

`plugins/seaorm/src/audit/` 拥有业务实体审计：`stamp.rs` 盖章与删除拒绝，`batch.rs` 批量写入、软删除与可见性查询，`schema.rs` 建表列，`registry.rs` 启动时的 id 类型族检查；`plugins/seaorm/macros/` 只做字段注入与 trait 生成。开启任一 `seaorm-*` feature 时 facade 的 `kxed::audit` 指向该模块与宏，否则指向 `kxed_core::audit`。

`plugins/seaorm/src/tenant/` 拥有 `TenantScoped` 与按租户的读写：`mod.rs` 把可信租户转成租户列的值并给出查询条件，`write.rs` 是 `insert_in`、`update_in`、`save_in`、`delete_in`、`update_many_in`、`update_checked_in` 的盖章与回读校验，`builders.rs` 是 `#[tenant]` 生成的同名固有方法背后的带租户 builder，`insert.rs` 是 `TenantInsert` 与 `TenantInsertMany`，`conflict.rs` 是两者共用的带租户条件的冲突处理（PostgreSQL 与 SQLite 的 DO UPDATE WHERE、MySQL 与 TiDB 逐列按租户取值的 ON DUPLICATE KEY UPDATE）与冲突结局映射，`write.rs` 另有 `TenantUpdateMany`。`kxed::tenant` 在开启任一 `seaorm-*` feature 时指向该模块与宏，否则只再导出 `kxed_core` 的 `TenantId`、`CurrentTenant` 与 `tenant_route`。`query_metrics.rs` 拥有 `kxed_database_query_duration_seconds` 与每条语句在请求 span 内的 TRACE 事件（`kxed-plugin-inspect` 据此统计），池 gauge 在 `health.rs` 的健康探测里导出。

`plugins/seaorm/src/config/` 拥有 `DatabaseConfig` 与 `database.connections.<name>`，其中 `named.rs` 负责具名连接的配置继承与校验；`plugins/seaorm/src/named.rs` 拥有具名连接池的建池、ready 检查、周期探测与关池，以及 `NamedConnections` state；`transaction.rs` 拥有冲突重放事务；`lock_version.rs` 拥有 `LockVersion` 与 `update_checked`；`capability.rs` 拥有 `DatabaseCapability`。`plugins/seaorm/macros/src/column.rs` 是 `#[tenant]` 与 `#[lock_version]` 共用的字符串参数解析，`lock.rs` 是 `#[lock_version]` 的展开，含生成的 `update_checked` 固有方法，`binding.rs` 生成 `#[tenant]` 与 `#[audit]` 实体的 `RouteBinding`；`stack.rs` 让 `#[audit]`、`#[tenant]` 与 `#[lock_version]` 里先展开的一个取走另外两个一起展开，由它决定 `update_checked` 带不带租户参数、`RouteBinding` 是否带租户条件与排除软删除行。

`plugins/seaorm/src/paginate/` 拥有 `PaginateJson`：`keyset.rs` 把游标列值按字段类型转成 SQL 值，`fuzz_entry.rs` 只在 `fuzz` feature 下编译；`seed/` 拥有 `Seeder`、`Seeders` 与 `db seed`；`testing/` 只在 `testing` feature 下编译，拥有 `Factory` 与 `TestDatabase`。

`plugins/search/src/` 中 `engine.rs` 定义能力 trait 与 `EngineCapabilities`，`request.rs` 与 `analytics/` 拥有检索请求与分析查询 DSL，`plugins/search/src/analytics/guard.rs` 拥有原生 SQL 的只读语句检查；`hydrate.rs` 负责按引擎顺序回表与 stale 计数；`memory/` 与 `database/` 分别实现进程内引擎与业务库引擎，`database/` 按检索 SQL、分析 SQL、原生 SQL 与结果解码拆分；`elasticsearch/`（同时实现 OpenSearch）、`clickhouse/`、`meilisearch/`、`typesense/` 与只读的 `lake/` 各自拥有外部引擎的请求构造、配置段与写入，共用 `http/` 的 HTTP 接入；`fuzz_entry.rs` 只在 `fuzz` feature 下编译，供 target `search_filter_literal` 检查三种外部引擎的过滤值转义；`configured_search_engine.rs` 的 `ConfiguredSearchEngine` 按 `search.engine` 包装已编译的可写引擎；`handle.rs` 的 `Search` 按引擎实现的 trait 开放方法。`sync/` 拥有 outbox、relay、导入、重建与 dead letter，机制见 `plugins/search/SYNC.md`。

`plugins/auth/src/jwt/` 管理 JWT 配置与校验；`ctx.rs` 是 handler 取 `PasswordVerifier`、`AuthSessions`、`TwoFactorLogin`、`TotpSetup` 与 `RecentAuth` 的 `AppCtxAuth`；`password_upgrade.rs` 是登录时的密码校验与哈希升级，`recent_auth.rs` 是确认密码的 token、每账户失败计数与路由 layer，`login_page.rs` 是认证层把未登录的页面导航 302 到所属 guard 登录页的那一步、地址拼接 `login_url` 与回跳地址校验 `return_path`，`anonymous.rs` 是 plugin 登记匿名路径的 `AnonymousPaths`，`plugins/auth/src/plugin/login_pages.rs` 是 plugin 发布的 `LoginPageRegistration` 与预检和启动封存共用的登录页判定，`intended.rs`（`session` feature）是登录后回原页：认证层在登录页 GET 上按 guard 存下 `return_to`，`AuthSessions::take_intended` 取回，`totp_setup.rs` 是 JSON 应用的 TOTP 启用、停用与恢复码。

`stateful/` 管理 token、cookie 认证绑定、有效期与撤销，`stateful/store/` 管理有界内存和 SQL 存储，`totp.rs` 是给非 Fly 应用的 TOTP 与恢复码辅助，`two_factor.rs` 是 JSON 两步登录的 challenge、安全戳比对与两步验证校验，失败计数用 `kxed-plugin-security` 的 `RateLimiter`；`saturation.rs` 是账户维度与两步验证满额的计数和按 60 秒窗口限频的 warn，`metrics.rs` 从它读出 `kxed_auth_login_limit_saturation_total{limit}`；`topology.rs` 报出进程内认证存储与没注册 `SecurityPlugin` 时账户表登录、两步登录、TOTP 启用与确认密码的失败计数这两类进程内数据面，并在后者时把进程内计数发布到本 App。

`plugins/auth/src/accounts/` 只在 `storage-sql` 下编译，是给非 Fly 应用的 SeaORM 账户表 `SeaOrmAccounts`：`entity.rs` 是 `kxed_users` 与恢复码表的实体，`schema.rs` 建表并在 MySQL 与 TiDB 上核对用户名列的 `utf8mb4_bin`（同一会话设等锁上限并用 `GET_LOCK` 串行），并查出账户表所在库的身份，`login.rs` 是用户名的 NFKC 规整与字符规则、注册、登录、改密与确认密码，`limits.rs` 是登录查库前先占、成功后退回的来源额度 `SOURCE_QUOTA`、按（用户名, 来源）的 `LOGIN_QUOTA` 与按账户的 `ACCOUNT_LOGIN_QUOTA` 计数，`admin.rs` 是按用户名查找、分页列出、停用、删除账户（含外键冲突的 409，以及比对调用方事务所在库的 `delete_current_within` 与 `delete_user_within`）与运维清除 TOTP，`rekey.rs` 是轮换 `app.key` 后把 TOTP 密钥按当前 key 重新加密的 `rekey_totp` 与它的条件写回，`two_factor.rs` 实现 `TwoFactorAccounts` 与 `TotpAccounts`，两步验证通过时经同一个条件写回换成当前 key。

`AuthPlugin::with_accounts()` 经 `guards.rs` 的 `GuardStore::Accounts` 在 start 时建表、发布账户表并把它填进缺省 guard 的 validator，`ctx.rs` 的 `ctx.accounts()` 每次把它与 `PasswordVerifier`、限流器、缺省 guard 的 `AuthSessions` 和请求的 `ClientIp` 组成 `SeaOrmAccounts`。最短密码 `MIN_PASSWORD_CHARS` 与 Fly 的同名常量都是 12：Fly 不依赖 auth plugin，两处常量同值并存，改一边时同一提交改另一边。

RFC 6238 有两份实现：`plugins/auth/src/totp.rs`（ring）与 `plugins/livecell/fly/src/seaorm/account/codes.rs`（hmac 与 sha1）。Fly 不依赖 `kxed-core` 与 auth plugin，合并只能新建一个两边都依赖的 leaf crate（同 `kxed-i18n` 的做法）；两份实现各约 40 行，新增 crate 要动 workspace 与两份 lock，所以按下面的同步规则并存。同步规则：两边的步长 30 秒、6 位、前后各容忍一步、只接受晚于上次成功 step 的码与恢复码规整（去掉 `-` 与空白、转小写、20 个十六进制字符）保持一致，各自保留 RFC 6238 的 SHA1 测试向量，改一边时同一提交改另一边。恢复码摘要的存储格式不同（auth 是 `hex(salt):hex(mac)` 一列，Fly 的盐与摘要分两列），两边各自校验自己的格式；Fly 账户接 JSON 两步登录时由 `plugins/livecell/plugin/src/fly/two_factor.rs` 的 `FlyTwoFactor` 只借 auth 一侧签发与打开 challenge，TOTP、恢复码与失败计数都走网页挑战页同一个 `AccountService::challenge`。

Argon2id 密码哈希同样有两份：`plugins/auth/src/password.rs` 与 `password_upgrade.rs`，以及 `plugins/livecell/fly/src/seaorm/account/password.rs`，并存理由同上。auth 一侧的参数与并发名额来自 `auth.password.*`，Fly 一侧来自 `SeaOrmAccountService::with_password_params` 与 `with_password_concurrency`（缺省取可用核数，1 到 8）。同步规则：登录成功时存储哈希的 m、t、p 任一与当前参数不同（调低也算）就按当前参数重新生成，并以旧哈希为条件写回；改一边的判定时同一提交改另一边。

用户名规整也有两份：`plugins/auth/src/accounts/login.rs` 的 `normalized` 与 `plugins/livecell/fly/src/seaorm/account/username.rs`，并存理由同上。同步规则：两边都是 NFKC、转小写、去首尾空白，写入、查找与（用户名, 来源）限流键都只用规整后的值，MySQL 与 TiDB 上账户表都建成 `utf8mb4_bin`；改一边的规则时同一提交改另一边。

`plugins/session/src/cookie_keys/` 解析 cookie 保护 key（显式值或从 `app.key` 派生）并把旧 key 签的 cookie 重签，其中 `fuzz_entry.rs` 只在 `fuzz` feature 下编译，供 target `session_cookie_reissue` 使用。

其他小型 plugin 按已有的 config、plugin lifecycle 和业务服务职责保留单文件模块。`plugins/auth/src/fuzz_entry.rs`、`plugins/security/src/fuzz_entry.rs` 与 `plugins/livecell/plugin/src/fuzz_entry.rs` 只在 `fuzz` feature 下编译，分别把 bearer token 解析、同源与名单判断、Livecell 转发帧解码转给 `fuzz/` 的 target，签名都是 `fn(&[u8]) -> bool` 或对已有函数的直接转调。`plugins/livecell/fly/src/seaorm/fuzz_entry.rs` 同样只在 `fuzz` feature 下编译，按 SeaORM 数据源的组装解码表格 cursor 并生成 SQL；`plugins/seaorm/src/paginate/fuzz_entry.rs` 也只在 `fuzz` feature 下编译，按 `PaginateJson` 的 keyset 游标转换解码 `after`。`plugins/livecell/sdui/src/notification/fuzz.rs` 只在 `fuzz` feature 下编译，经 `kxed_livecell_sdui::fuzz_entry` 把富通知载荷的 decode 与 reseal 交给 `fuzz/`。

两种写法都从 git 仓库依赖，写法见 [README 快速开始](../README.md#快速开始)；启用 PostgreSQL 或 MySQL 的 feature 时，应用根 `Cargo.toml` 还要照抄[依赖补丁](../README.md#依赖补丁)的 `[patch.crates-io]` 片段。

facade convenience：

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["auth", "authz", "seaorm-postgres"] }
```

direct package composition：

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-task = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-auth = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-authz = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-seaorm = { git = "https://github.com/StringKe/kxed.git", features = ["postgres"] }
```

feature 只选择依赖和 re-export，不绕过 lifecycle，不隐式创建外部连接。每个 integration 拥有自己的 `ConfigSection`、typed state、health、request hook、drain 和 shutdown。应用可以使用 facade 类型，也可以 direct depend、替换或不组合某个 integration。

### 两套账户表对照

auth `with_accounts()` 的 `kxed_users`（`plugins/auth/src/accounts/`，命令在 `plugins/auth/src/commands/`）与 Fly `SeaOrmAccountService` 的 `fly_users`（`plugins/livecell/fly/src/seaorm/account/`，命令在 `plugins/livecell/plugin/src/fly/commands/`）面向同一类运维，合同按下表对照。改任一行涉及的一侧时，同一提交改另一侧，或者把差异与理由写进这一行。

| 合同 | auth `with_accounts()` | Fly `SeaOrmAccountService` | 差异理由 |
|---|---|---|---|
| 取句柄 | `ctx.accounts()?` 取 `SeaOrmAccounts` | `ctx.fly_accounts()?` 取 `FlyAccounts`，管理面再取 `FlyAdmin`：代登录者写入用 `.admin_of(&viewer).await?`，命令与 Seeder 用 `.admin()?`；JSON 两步登录的存取用 `ctx.fly_two_factor()?` | 无差异：两边都经 ctx 访问器取，handler 不写 `require_state` |
| 方法名 | 按 id：`find_by_id`、`find_by_username`、`list_users`、`set_disabled`、`set_password`、`reset_totp`、`delete_user`、`delete_user_within`、`rekey_totp`；当前登录者：`current`、`change_password`、`confirm_password`、`delete_current`、`delete_current_within` | 按 id：`find_by_id`、`find_by_username`、`find_user_id`、`require_user_id`、`list_users`、`list_users_by_prefix`、`set_disabled`、`set_password`、`reset_totp`、`delete_user`、`delete_user_within`、`rekey_totp`，另有租户与成员的方法 | 同一操作同一个名字：账户 id 是 `i64`，`set_password` 的新密码是 `SecretString`，`list_users(after, limit)` 两边同形；按用户名开头搜索的 `list_users_by_prefix` 与按租户列成员的 `list_members` 只有 Fly 有；返回类型不同，auth 返回 `Option` 或 `bool`，`FlyAdmin` 返回 `()`，原因见「账户不存在」一行。Fly 的管理面没有面向当前登录者的方法，那部分在 `AccountService` 上，其中 `confirm_password(viewer, password)` 对应 auth 的 `confirm_password` |
| 自助注册 | `register(username, password)` 只开户，返回可直接签发的 `AuthPrincipal`，限流与签发由应用的 handler 决定 | `FlyAccounts::register(&session, source, username, password)` 先占登录同一份来源额度再开户，在 `session` 上建立 cookie 登录并返回账户 id；`with_registration()` 的注册页走同一个入口；底层是 `AccountService::register(account, source)`，返回 `AccountPrincipal`，`SeaOrmAccountService` 实现它，应用自己的 service 覆写后同样可用 | Fly 有现成的注册页，入口要自带来源额度与登录；auth 的账户表没有页面，签发 token 还是 cookie 由应用选，所以只开户 |
| 登录结论与结果类型 | JSON 两步登录 `ctx.accounts()?.login(username, password)` 返回 `LoginStep::{Authenticated(AuthPrincipal), Challenge(String)}`，第二步 `verify(challenge, code)`，签发 `auth_sessions()`；`TotpRekey { rekeyed, unreadable }` | JSON 两步登录 `ctx.fly_two_factor()?.login(username, password, tenant)` 返回同一个 `LoginStep`，`verify` 与 `auth_sessions()` 相同；账户页用的 `AccountService::login` 返回 `AccountLogin::{Authenticated, Challenge}(AccountPrincipal)`；`TotpRekey` 字段相同 | 两边密码都收 `SecretString`；只有 Fly 账户有租户，所以 Fly 的 `login` 多一个 `tenant`。Fly 不依赖 auth，`TotpRekey` 各有一份同形类型，见 [GLOSSARY 的平行类型](GLOSSARY.md#平行类型) |
| 用户名规整 | NFKC、转小写、去首尾空白，写入、查找与限流键只用规整值 | 相同 | 无差异 |
| 拒绝字符 | 用户名拒绝控制字符、双向控制符与 `Default_Ignorable_Code_Point`（`plugins/auth/src/accounts/login.rs` 的 `invisible`） | 用户名、显示名、租户 id、租户名与角色同一条规则，字符集合与 auth 相同（`plugins/livecell/fly/src/account/admin.rs` 的 `invisible`） | auth 没有显示名、租户与角色；Fly 不能依赖 auth，auth 也没有到 `kxed-i18n` 的依赖边，两份 `invisible` 各自的用例逐码位核对同一份清单 `plugins/livecell/fly/src/account/invisible.txt`，改集合时先改它 |
| 登录计数 | 查库前按来源的 `SOURCE_QUOTA`、按（用户名, 来源）的 `LOGIN_QUOTA`、按账户的 `ACCOUNT_LOGIN_QUOTA`，计数在 Security 限流器里 | 按（用户名, 来源）、来源与账户三维，`MAX_PAIR_FAILURES`、`MAX_SOURCE_FAILURES`、`MAX_ACCOUNT_FAILURES`，窗口 300 秒，计数在 `fly_login_limits` 表里 | Fly 不依赖 `kxed-core` 与 Security，计数只能落在自己的表里；两边的次数与窗口没有统一，改任一边的额度时在这一行写明是否对齐 |
| 删除与外键 | `delete_current(&identity)`、`delete_user(id)` 与事务内的 `delete_current_within(&txn, &identity)`、`delete_user_within(&txn, id)`，外键引用时 409 `account_referenced`，账户不动；事务开在别的库上时 500 `account_transaction_database_mismatch` | `delete_user` 与 `delete_user_within(&txn, user)`，外键引用时 `AccountError::Referenced`（409 `account_referenced`），事务开在别的库上时 `AccountError::WrongDatabase`（500 `account_transaction_database_mismatch`），`FlyAdmin` 的 `delete_user` 与 `delete_user_within` 和命令同一映射；库的比法相同，SQL 是 core `table_identity` 的副本 | Fly 不依赖 `kxed-core`，身份 SQL 只能复制；两侧用例逐字核对同一份清单 `crates/core/src/handler/error/database/table_identity.txt`，改比法时先改它。账户不存在时结局不同，见下一行：auth 的事务内删除返回 `Ok(false)`，调用方按需分支、事务照常可提交，Fly 的 `FlyAdmin::delete_user_within` 返回 404，`?` 之后这个事务被放弃 |
| 账户不存在 | 按 `i64` 账户 id 操作的方法一律不报错：`find_by_id` 与 `set_password` 返回 `Ok(None)`，`set_disabled`、`reset_totp`、`delete_user` 与 `delete_user_within` 返回 `Ok(false)`；面向当前登录者的 `delete_current` 与 `delete_current_within` 返回 `Ok(false)`，`current`、`change_password` 与 `confirm_password` 401 | `FlyAdmin` 的 `set_disabled`、`set_password`、`delete_user`、`delete_user_within`、`import_totp` 与 `reset_totp` 收 `i64` 账户 id，`AccountAdmin` 返回 `NotFound`，`FlyAdmin` 报 404；`update_member` 与 `remove_member` 对不是成员的账户返回 `NotMember`，`FlyAdmin` 报带 code `fly_member_not_found` 的 404；登录者的账户被删除后账户页的下一次提交是 401 `SignedOut`，与 auth `current` 同为 401 | Fly 的管理面是 `AccountAdmin` trait，失败只能用 `AccountError` 表达，账户不存在因此是它的一个变体，不是 `Option`。两边的命令都在确认提示之前以 404 结束 |
| 删除时撤销认证记录 | `delete_current` 与 `delete_user` 方法内按 `RevokeScope::All` 撤销，事务内的两个入口不撤销 | `delete_user` 不撤销，`fly user delete` 提交后撤销 | Fly 不依赖 auth plugin，撤销只能在 host adapter 的命令里做 |
| 按 id 指定账户 | `auth user show/password/disable/enable/delete` 与 `auth totp reset` 带 `--id <ID>`，`find_by_id(id)` 按 id 读 | `fly user show/password/disable/enable/delete`、`fly member add/update/remove/show` 与 `fly totp import/reset` 带 `--id <ID>`，管理面同样有 `find_by_id` | 无差异：两边的参数组都由 `kxed_core::username_or_id_command!` 声明，各自的本地 `account_command!` 只代入 `--id` 的说明（id 取自 `auth user list` 或 `fly user list`） |
| 确认提示里的目标 | `auth user` 的破坏性命令与 `auth totp reset` 经 `Command::target` 写出 `user <id> "<库里存的用户名>"`，解析到的 id 写回 `--id`，命令体按它执行 | `fly user`、`fly member remove`、`fly totp` 的破坏性命令同一写法 | 无差异 |
| TOTP 迁入 | 没有命令，seeder 或迁移里对 `ctx.accounts()?` 调 `TotpAccounts::enable_totp` | `fly totp import` | auth 一侧的迁入经公开的 `TotpAccounts::enable_totp` 在应用的迁移或 seeder 里批量写，不另设逐个账户的命令 |
| 换 TOTP 加密密钥 | `rekey_totp` 与 `auth totp rekey`，旧 key 在 `app.previous_keys` | `rekey_totp` 与 `fly totp rekey`，旧 key 在 `app.previous_keys` 或 `fly.accounts.previous_totp_keys` | Fly 另可显式配置 `fly.accounts.totp_key` |
| 建表与等锁上限 | 启动时 `migrate`：PostgreSQL 在事务里设 5 秒 `lock_timeout` 并用 advisory lock 串行，MySQL 与 TiDB 设 5 秒 `lock_wait_timeout` 并用 `GET_LOCK` 串行 | 并进应用 `Migrator`，在 kxed 迁移锁下执行；MySQL 上规整迁移设 5 秒 `lock_wait_timeout` | auth 不要求应用写 `Migrator`，自带串行与等锁；Fly 的表随应用迁移，串行由迁移锁负责 |
| 错误码 | `username_taken`、`invalid_username`、`password_too_short`、`account_referenced`、`account_transaction_database_mismatch`；两步登录 `invalid_login_challenge`、`invalid_two_factor`，失败计数 `TWO_FACTOR_QUOTA` | `username_taken`、`fly_invalid_name`、`password_too_short`、`account_referenced`、`account_transaction_database_mismatch`、`fly_member_not_found`、`fly_tenant_not_found`，越权 403 `fly_account_denied`（表单令牌失效与 session 同码 `csrf_token_mismatch`），并发改动 409 `fly_account_conflict`，改动会让租户没有管理员的 409 `fly_last_manager_conflict`，命令 `fly_role_conflict` 与 `fly_tenant_name_conflict`，未登记的角色 422 `fly_invalid_role`，接线错误 500 `fly_admin_unsupported`、`fly_account_service_mismatch`（只有要 SeaORM 事务的 `delete_user_within`）与 `fly_roles_not_registered`，限流 429 `rate_limited`，不可用 503 `fly_account_unavailable`（auth 一侧是 `auth_unavailable`）；JSON 两步登录经 `FlyTwoFactor` 与 auth 同码同额度（每账户 300 秒 5 次），计数与网页挑战页同一份，网页挑战不再成立 `ChallengeInvalid` 转成 `AppErr` 也是 401 `invalid_login_challenge` | 同一种失败两边同码，脚本按一个 code 判断；只有 Fly 有的失败带 `fly_` 前缀：Fly 的名字规则还管显示名、租户 id、租户名与角色，不是 auth 的 `invalid_username`。auth 没装 `with_accounts()` 时 `ctx.accounts()` 是 500 `state_not_registered`，Fly 的账户 service 可以由应用替换，JSON 两步登录、自助注册与模拟登录都只经 `AccountService` 与 `AccountAdmin` 契约；没有管理面与事务内删除遇到别的 service 各有自己的 code |

## 9. Examples、benchmark 与部署示例

`examples/` 是普通 consumer，不使用 crate-private API：

- `hello` 证明最小 facade backend；
- `full-backend` 证明全部协议、Task mode/trigger、Event、Presence，以及分页列表、对象级授权与出站 HTTP；
- `http-features` 用真实进程证明静态文件经 h2c 以 HTTP/2 返回并带 ETag、公告经 `Sse::from_topic` 送达订阅端、multipart 超限字段返回 413、TLS 经 ALPN 协商出 HTTP/2；
- `custom-tcp-framer` 证明业务 codec 的 partial/multiple-frame 行为；
- `plugin-lifecycle` 证明第三方 Plugin、testing harness 和退出顺序；
- `plugin-stack` 同时证明 facade feature 与 direct official package composition；
- `livecell-foundation` 证明官方 Livecell SDUI 底座的字段、声明式校验与提交面、morph、navigate、notify、upload、realtime、表格（筛选面板、列显隐、分组、汇总行、树形与拖拽重排）、只读详情、仪表盘与交互组件页面；
- `livecell-custom-field` 证明第三方 crate 不改框架源码就能定义字段类型与主题槽位，并拿到框架 chrome、kxed-input 基类与全套 builder；
- `livecell-cluster` 证明 Livecell 在 N>1 集群下的 Pinned 归址、跨节点代理、三段式共享存储上传与 store 快照重挂；
- `fly-tenant` 证明 Fly 多租户后台的账户登录、TOTP、租户与行级授权；
- `mailer` 用最小 SMTP 服务端证明 SMTP 的接受、临时错误、DATA 后断开与永久拒收分别落到成功、退避重试与死信，收件人只取自 JWT 的 `email` claim，并用 `#[on(OrderPaid, durable)]`（`src/paid.rs`）证明 durable 订阅以投递键作 Message-ID，`mail` 与 `access` 两段走 typed 配置；
- `mcp` 经真实 TCP 连接发 `tools/call`，证明挂在 `/mcp` 的 rmcp 服务受 Auth 层保护，tool 拿到与 HTTP handler 相同的认证身份与业务 service，别人的订单作为 `isError` 的 tool 结果返回；
- `resident-sql` 证明 Resident 状态落在 SQL 时用激活 fence 拒绝前任 owner 的迟到写入；
- `result-dispatch` 用网关与 worker 两个真实进程证明 `#[dispatch]` 跨进程执行、业务错误原样返回与框架错误 code；
- `search` 证明 Search 内存引擎与数据库引擎的建索引、outbox 同步、过滤查询与重启后重新导入；
- `task-queues` 用文件 SQLite 业务库上的完整应用证明 `.within` 下单事务里的扣款 Task 与事件同成同败，死信经受保护的运维路由列出、重放与清理，以及 `reports` 队列与单次提交优先级、用 `backlog()` 按声明阈值发布 `ReportBacklogHigh` 的命名 Cron；Task 存储沿用业务库。

`livecell-foundation/src/pages/` 归集通用 SDUI 演示页面，`admin/` 组合 Fly Panel，`notes/` 拥有 Resource 与业务 service。benchmark 的每个 binary 使用 `src/bin/<target>/main.rs` 作为入口，相关实现与测试位于同一目录；Cargo target 名称与内部业务模块身份保持独立。

`benchmark/` 只测试当前 framework release binary。N=1 与 N>1 使用同一应用源码和 API，测量 throughput、latency、allocation、queue bytes、backpressure、Task graph、fan-out 和 graceful shutdown。benchmark 不保存替代 transport 或第二套执行 runtime。

`deploy/` 只提供同一 `full-backend` image 的可复制配置示例：

- Docker Compose N=1、NGINX、Caddy 和多进程组合；
- EC2 systemd、NGINX、Caddy 和私网 Fabric；
- Kubernetes ClusterIP、Gateway API、Ingress 和 rollback；
- Prometheus scrape 与 alert rules；
- 自有应用照抄的 Dockerfile 模板 `deploy/template/Dockerfile` 与配套的 `deploy/template/.dockerignore`。

部署目录不定义 framework role，也不验收实际云账号、控制器、证书、网络策略或生产容量。manifest 只通过 `server.public.enabled`、`tasks.execution.enabled`、`tasks.scheduling.enabled` 和 replica 数选择同一 binary 的 capability。Kubernetes runtime 或 server-side dry-run 只允许在本机现有 OrbStack 集群显式使用 `--context orbstack`。

## 10. 测试所有权

测试只验证行为和公开合同，性能数字不能替代下表的行为证明：

| 层级或范围 | 必须证明 | 命令入口 |
|---|---|---|
| crate unit/integration | registry、state machine、capacity、error、owned resource release | `cargo xtask gate --only test` |
| `kxed-core` harness | dependency graph、rollback、health、request hook、managed task、shutdown | `cargo xtask gate --only test` |
| Framework 与 plugin | dependency/capability graph、typed state、lifecycle rollback、async abort/join、blocking queued cancel 与有界返回、health 和 request pipeline | `cargo xtask gate --only test` |
| `kxed-task` harness | virtual time、四种 trigger、三种 mode、retry、cancel、ordered reduce | `cargo xtask gate --only test` |
| Task modes与trigger | Normal、Map、MapReduce恰好三种mode；Now、At、After、Cron恰好四种trigger；过去At立即、After(0)非法；Map只产生Normal child并以固定计数MapReport区分all-success与Children failure；MapReduce复用同一map流程后对mixed child outcomes只做一次ordered bounded streaming reduce | workspace tests、`cargo xtask default-process-smoke` |
| Task typed API与result | opaque TaskId的typed lookup与type mismatch；一次Task返回`TaskHandle<T>`，一次Cron schedule返回`CronHandle<T>`；handle result为共享`Arc<TaskOutcome<T>>`；公开status含Lost；ResultExpired是ResultReadError，另有TaskLookupError::Expired与TaskStatusError::Expired；持久结果、TTL、租约接管与声明版本隔离 | workspace Task contract tests、SQL storage tests |
| Task options与Cron | `Submit` builder 的 execution deadline、retry、idempotency和linked cancellation；UTC 5/6/7 Cron normalization、`CRON_TZ=` 命名时区与夏令时 gap/fold 语义、`TZ=` 与未知时区名拒绝；schedule/occurrence一对多cardinality、typed lookup、稳定occurrence id和schedule cancel边界 | workspace Task contract tests、controlled-clock tests |
| Task竞态与ownership | cancel/deadline/shutdown与最后result/reducer、stale/duplicate settlement、external/internal gate drain、admission预留result ownership、pending非TTL eviction、graph pin、所有terminal与rollback路径permit release、exact byte accounting、input一次encode为Bytes、N=1/N>1 O(1) clone | workspace deterministic race tests、N=2 behavior tests |
| Task capability | `tasks.execution.enabled`与`tasks.scheduling.enabled`独立；execution-only、scheduling-only、全开和全关保持同一TaskPlugin、typed client、lookup、health与metrics合同 | workspace config matrix tests、N=2 behavior tests |
| Task metrics family | 公开`/metrics`的Task指标只使用`kxed_task_*` family，至少覆盖ready/scheduled items和bytes、running、roots、children、result items/bytes/reserved bytes、Cron schedules/occurrences、mode/trigger start、terminal status、reject、attempt、ignored settlement、route、cancel、result read、Cron occurrence/migration与duration，不得用分散任务指标或应用counter代替 | workspace Task contract tests |
| `kxed-fabric` / `kxed-resident` tests | quorum 判定、接管门控边界、真实 gossip 上的 release 握手与 notify 转发、wire round-trip | `cargo xtask gate --only test` |
| facade process tests | HTTP、WS、TCP、UDP、Event、Presence、Task、signals、metrics | `cargo xtask gate --only test` |
| 真实进程产品表面 | 单个零环境 full-backend 进程的协议、Task、Event、Presence、Resident tick 与 `TaskAffinity` 结算回写、placement primed 和 SIGTERM 退出，完整判据见 [`tests/runtime/README.md`](../tests/runtime/README.md) | `cargo xtask default-process-smoke` |
| Livecell 集群表面 | Pinned 归址、跨节点消息代理、三段式上传落共享存储、owner SIGKILL 后 gone 信号携带 `event_id`、带 store 快照的真实重挂与同 `event_id` 重放幂等、48 hex token 换节点与转发指标 | `cargo xtask livecell-cluster-smoke` |
| Task 集群控制面 | 共享持久存储的跨进程 lookup/status/result/cancel、转发执行的检查点与推迟、实际执行进程 SIGKILL 后的租约接管与结果、存活进程继续运行及取消 Cron、同内容重建新代次 | `cargo xtask task-cluster-smoke` |
| Fabric task 终局失败的进程退出 | 正式 `kxed-smoke` binary 以 `fabric-failure` feature 构建，ready 后注入一次 Fabric 自有 task 失败：进程不等信号自行停机，以非零码退出，日志含 `plugin failed terminally` 与 `fabric: <原因>` | `cargo xtask fabric-failure-smoke`、`cargo xtask gate --only test` |
| Event 集群传播 | 独立监听者完整序号集合、单/多发布者、慢监听者隔离、队列拒绝计数、panic 后继续处理、SIGKILL 后无重放与重新加入、排空 | `kxed-event-orchestrator` |
| 资源与退出 | queue full、item/精确byte/TTL budget、panic、deadline、async abort/join、blocking 不可抢占边界、PluginManager 先于 Fabric cleanup | workspace behavior tests |
| direct consumer tests | 不依赖 `kxed` 的 capability/plugin package 编译和运行，含只依赖 `kxed-core` 的 plugin 注册 HTTP 路由与 WebSocket handler；facade 私有默认 assembly 与直接 `kxed-core`/`kxed-task`/官方 plugin 依赖都从真实 archive 编译运行，两条路径使用同一 `TaskPlugin` 合同 | `cargo xtask package` |
| Livecell browser runtime | `plugins/livecell/engine/browser/index.ts` 单入口产出的 `plugins/livecell/engine/assets/runtime.js` 与 source map 可复现且与仓库内产物逐字节一致 | `cd plugins/livecell/engine && vp check && vp test && vp run bundle && test -z "$(git status --porcelain --untracked-files=all -- assets/)"` |
| Livecell 真实浏览器回归 | foundation example 全部页面在亮色、暗色与 375px 移动视口下无脚本错误、失败请求、横向溢出和 axe-core WCAG 2.1 AA 违规；morph、导航、表格搜索、Resource 保存、主题切换、移动侧栏与匿名 403；SDUI 交互组件在 CSP 下的真实操作；runtime 体积与 morph p99 预算；写过种子的 fly-tenant 上成员页与用户管理页的角色下拉、密码确认与开通租户 | `cargo xtask gate --only browser-regression` |
| benchmark gates | release binary 的性能、内存、N=1/N>1 和退化阈值，判据见 [BENCH](BENCH.md)；驱动自身的 protocol round-trip、trailing field reject、percentile、容量判定和 bounded ask driver | `cargo test --locked -p kxed-bench`，release 门禁见 BENCH 第 5 节 |
| deployment QA | example 文件、image、proxy 和 manifest 静态自洽：Compose、EC2、Kustomize 契约，含运维端口隔离、PSK 只经引用注入、滚动策略与 quorum 的静态不变量 | `deploy/compose/validate.sh`、`tests/deploy/static.sh` |

真实应用进程上的故障注入、停机与滚动发布场景见 [故障与恢复场景](RELIABILITY.md)。`tests/deploy/static.sh` 是 deployment example QA，只检查 Compose、EC2、Kustomize、入口隔离和退出窗口示例是否自洽，其结果不进入 framework PASS，也不证明任意实际集群或生产环境可用。

测试不得读取 Rust 源代码内容、字符串或文件排版来推断 API 正确性。compile-fail test 验证真实 consumer 编译结果；runtime test 调用公开 API 并观察返回值、socket、metrics、health 和 shutdown。

crate 内测试使用正常 Rust module，共享 fixture 由父模块或 `support` 提供；多文件 integration test 使用 `tests/<target>/main.rs`，避免通过 `include!` 拼接源码。多个 integration target 共享 fixture 时可以显式引用同一 support 文件。

仓库自动化使用 Rust `xtask` 完成 code-shape、docs-check、package archive、consumer、smoke、可靠性聚合和 process orchestration，不用 Python 或 Ruby 复制 Cargo 已有的解析、构建和运行能力。xtask 不依赖 facade，否则每次 `cargo xtask` 都要先编译整个 facade；`TestCluster::stop` 与 xtask 多进程场景共用的冻结判定因此在 `crates/kxed/src/testing/freeze/stop.rs` 与 `tools/xtask/src/support/freeze/stop.rs` 各放一份，`cargo xtask code-shape` 要求两份逐字节相同。

## 11. 文件形状与发布门禁

crate 的 `lib.rs` 或 `main.rs` 负责公开导出或程序入口。具有子模块的职责使用 `<module>/mod.rs`，入口文件与实现、测试放在同一目录；单文件职责保留 `<module>.rs`，不创建只有一层转发的空目录。子模块按数据所有权和执行流程组织，不用 `#[path]` 维持与目录不符的内部模块名。`<module>.rs` 与同名目录并存和 `#[path]` 改名由 `cargo xtask code-shape` 核对；多个测试 binary 经 `#[path]` 共用同一文件、模块名与文件名一致时放行。

每个 Rust、JavaScript、TypeScript、Shell 和其他代码文件最多 350 个物理行。超限实现按 config、lifecycle、protocol、queue、graph、codec 等真实职责拆成语义 module，不能用编号文件分片规避门禁。

代码注释和 rustdoc 使用简体中文，只解释 WHY；每个连续注释块最多 3 行。长协议、状态机和容量说明进入相邻 Markdown 文档。测试 fixture 是真实 package、typed value、request 或 frame，不是被测源码文本。

本文 info string 为 `text layout` 的代码块是目录树合同，由 `cargo xtask docs-check` 与 git 跟踪的文件逐项比对；其他 `text` 代码块是示意图，不参与比对。目录树按下面的规则书写：

| 条件 | 要求 |
|---|---|
| 块的首行是不带说明、以 `/` 结尾的路径 | 这一行是块根，其余条目相对它解析；没有块根时相对仓库根 |
| 子项 | 每深一级缩进 2 个空格，可以写多段路径，例如 `src/bin/` |
| 任一条目 | 必须存在；以 `/` 结尾的必须是目录，其余必须是文件 |
| 某目录列出了任一子项 | 必须列全它的直接子目录，隐藏目录除外 |
| 某目录列出了任一 `.rs` 文件 | 必须列全它直接包含的 `.rs` 文件 |

代码、可执行配置及发布变更的验证顺序见 [贡献指南](../CONTRIBUTING.md#本地门禁)，性能与多进程验收见 [性能合同](BENCH.md)。无法执行的检查标记 `UNKNOWN`。

每个公开 crate 必须具有独立 package metadata（`documentation` 指向仓库的 `docs/README.md`）、README、在 `RUSTDOCFLAGS=-D warnings` 下通过的 rustdoc 和 archive consumer gate，不依赖 docs.rs。facade consumer 与 direct package consumer 都是发布门禁，确保完整默认 assembly 与自由组合同时成立。
