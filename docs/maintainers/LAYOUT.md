# 仓库布局

找包先查[各包职责](../../crates/README.md)。下方目录树由 `cargo xtask docs-check` 核对。新文档放在哪里，见[选择位置](WRITING.md#选择位置)。

## 1. 分层和依赖方向

应用通常只依赖 `kxed`。它负责默认装配和公开导出。插件与运行时通过 `kxed-core` 的接口协作，底层包不反向依赖应用主包。

| 修改内容 | 所属目录 |
| --- | --- |
| 应用入口、协议接入、命令分发 | `crates/kxed/` |
| 配置、上下文、错误和插件生命周期 | `crates/core/` |
| 任务、事件、房间、在线状态和集群 | `crates/runtime/` |
| 数据库、认证、搜索等可选插件 | `crates/plugins/` |
| 页面、组件与后台 | [Livecell](../../crates/livecell/README.md) |
| HTML 节点、模板宏与网站渲染 | [视图层](../../crates/view/README.md)、[网站](../../crates/web-site/README.md) |
| 派生宏与编译时诊断 | [宏](../../crates/macros/README.md) |
| 原生宿主、浏览器 SDK 与小游戏 | [客户端目录](../../clients/README.md)，其中三个 Rust 包属于独立工作区 |
| 可启动的应用、单项 API 演示 | [应用示例](../../examples/README.md)、[主包 SSR 示例](../../crates/kxed/examples/README.md) |
| 交互设计和界面图 | [设计资料](../design/README.md)，已实现的接口另见[能力索引](../reference/CAPABILITIES.md) |

依赖方向由 `cargo xtask manifest-check` 检查。打包时还要考虑构建和开发依赖，见[发布顺序](RELEASING.md#打包依赖顺序)。

## 2. 顶层目录

```text layout
Cargo.toml                 workspace 成员、共享依赖与 [workspace.lints]
Cargo.lock                 根工作区唯一依赖锁，fuzz 与 clients 锁从它派生
deny.toml                  release license 步使用的许可证白名单
compose.yaml               真实库测试轮次使用的本地数据库、KV 与检索引擎
README.md                  项目概览、快速开始与入口导航
CHANGELOG.md               用户可见的行为变更记录
CONTRIBUTING.md            代码规范、本地门禁与真实库验证指南
SECURITY.md                信任边界、默认防线与漏洞报告流程

crates/                    框架各包与冒烟测试
  cli-ops/                 独立运维服务后端（systemd、launchd 单元生成与管理）
  core/                    Config、Plugin SPI、生命周期、请求流水线、加密与测试工具
  duration/                时长文本与时间戳解析格式化叶子包
  i18n/                    独立于 kxed-core 的 Fluent 目录与回退引擎（kxed-i18n）
  utils/                   零运行时依赖的通用纯算法、编解码、密码学、时间分桶与脱敏叶子包
  view/                    统一编译期 HTML 视图引擎门面（聚合 `kxed-view-core` 与 `kxed-view-macros`）
  view-core/               HTML 缓冲、转义、渲染槽、响应式信号与块级差分核心库
  view-macros/             `view!` 与组件声明过程宏
  web-site/                独立站群与前端 Web 层（HTML Head/SEO/PWA/Sitemap/SitePolicy/AssetManifest/ETag）
  macros/                  query/mutation/subscription、task、event、resident、Validate 及 seaorm/settings 过程宏
  livecell/                服务端驱动 UI 引擎、SDUI 组件库、Fly 后台与应用前端构建资产
    assets/                前端构建产物与第三方文件，Rust 编译时读取，不手改
    docs/                  LIVECELL、SDUI、LIVECELL-COMPONENT、FLY、FLY-DESIGN 与 FLY-GUIDE 手册
    src/                   engine、sdui 与 fly 源码实现
    tests/                 Livecell 与 SDUI 集成测试
    web/                   前端工程
      build/               打包入口清单，复制手写文件与第三方文件的脚本
      lint/                自写的 Oxlint 规则
      src/                 TypeScript、样式、手写脚本与图标源码；TypeScript 按 runtime、components、patterns、shell、sdk、entries 分层，单元与组件测试在各目录的 `__tests__/`
      tests/integration/   跨组件测试
      tests/support/       测试公共代码
      tests/fixtures/      Rust 导出的页面样本
      tests/e2e/           启动真实服务的端到端回归测试
  runtime/                 运行时（fabric、procedure、task、event、presence、resident）
    assets/                Procedure 浏览器客户端脚本资产
    docs/                  任务（TASK、TASK-STORAGE、TASK-REDIS）、EVENT、PRESENCE、RESIDENT 与 FABRIC 手册
    src/                   运行时子模块源码
    tests/                 运行时集成测试与 trybuild 契约测试
  plugins/                 官方通用插件包（按 feature 启用）
    assets/                i18n 内置校验文案、OpenAPI Scalar 离线脚本、rpc-ts 浏览器客户端与 vite-plugin（`crates/plugins/assets/vite-plugin/`）
    docs/                  官方插件总表与各插件手册，含独立包提供的账本和电子表格
    src/                   官方通用插件子模块源码（含 delivery、web_ssr、nsh、rpc 等）
    tests/                 官方通用插件集成测试与契约测试
  ledger/                  独立垂直生态包（`kxed-ledger`）：Sans-I/O 复式记账引擎、分片运行时与 WAL/SQL 存储
    src/                   复式账本核心、运行时与存储实现
    tests/                 复式账本集成与回归测试
  spreadsheet/             独立垂直生态包（`kxed-spreadsheet`）：CSV/XLSX 导入导出、异步流式编排与 Fly 集成
    src/                   表格解析、导出、异步任务与 SeaORM/Fly 适配器
    tests/                 CSV、XLSX、SeaORM 异步流式与 Fly 集成测试
  kxed/                    App 宿主、默认装配、HTTP/WS/TCP/UDP 运行时、CLI 与 prelude
  smoke/                   真实进程协议与故障冒烟二进制及集成测试

examples/                  覆盖各能力组合的可运行后端应用示例
  hello/                   零配置最小 HTTP 应用
  full-backend/            全协议、Task 全模式、Event、Presence、分页、Policy 与出站 HTTP
  http-features/           SSE、multipart、静态文件、TLS、HTTP/2、多语言、校验与模板
  grpc/                    tonic gRPC 服务与 HTTP 路由共用公网端口及错误状态码映射
  custom-tcp-framer/       自定义换行定界 TCP 编解码器与半包粘包回归示例
  consensus-ledger/        基于 ConsensusPlugin 与 FileWalLogStore 的分布式账本、切主容错与快照恢复示例
  plugin-lifecycle/        自定义 Plugin 声明、状态注入、受管任务与逆序停机
  plugin-stack/            官方安全、会话、认证、授权、缓存与数据库插件完整组合
  livecell-foundation/     Livecell 与 SDUI 全组件、表格、仪表盘与交互演示
  livecell-custom-field/   不改框架源码扩展自定义 SDUI 字段与主题槽位
  livecell-cluster/        多实例 Livecell 归址转发、共享对象上传与快照重挂
  fly-tenant/              Fly 多租户后台：SeaORM 账户、两步验证与订单行级授权
  full-admin/              四种 Panel 布局共用同一套电商后台 Resource 与服务
  mailer/                  JWT 邮箱读取、SMTP 错误分类重试、durable 事件与通知通道
  webhook/                 事件驱动带死信的 HMAC 签名出站 webhook 投递
  mcp/                     挂载在业务端口并受 Auth 保护的手写 MCP 服务示例
  oauth-provider/          OAuth 2.1、OIDC 1.0、Device Code 服务端与受保护资源端示例
  identity-staff-oidc/     员工统一身份、Fly 后台、Passkey、OIDC 与受限 MCP 集成示例
  identity-c-multi-region/ 多市场 C 端双 Realm 独立 Cookie、OTP、OAuth、游客转正与注销恢复示例
  procedure-cluster/       多实例 task 与 resident 位置 Procedure 的崩溃接管与 quorum 验证
  resident-sql/            基于 SQL 条件写 fence 的有状态 Resident 示例
  result-dispatch/         #[dispatch] 跨进程调用、失败分类与重试边界
  rpc-clients/             /_rpc 值调用与流订阅示例，clients/ 含 Java 与 PHP 客户端验收样例
  web-spa/                 kxed + Vite 前后端分离、Cookie 会话、WS 订阅与 static_files.spa 同源托管示例
  minigame-sandbox/        PixiJS 8 小游戏与跨源宿主 iframe MessageChannel 联调示例
  search/                  Search 索引构建、outbox 同步、回表水合与引擎切换
  task-queues/             队列隔离、优先级、.within 事务下单、死信运维与积压告警 Cron

benchmark/                 唯一的性能、容量饱和与多进程门禁套件
  README.md                本机冒烟、参考环境配置与运行指南
  docs/                    性能与容量验收阈值及方法合同
  aws/                     AWS 多机集群分发、编排与指标采集脚本
  perf-image/              1 vCPU 容器冒烟与 cachegrind 指令计数镜像及静音补丁
  src/                     共享压测驱动、资源采样与延迟直方图
    baseline/              基线 JSON 记录写出与容差对比实现
    launch/                本机、Docker 与 SSH 实例放置启动器及硬件画像核验
    bin/                   各独立压测与编排二进制目录
      bench_compare/       离线对比两份基线 JSON 记录
      dispatch_orchestrator/ #[dispatch]、原生 Tokio 与 Fabric Ask 开销拆解及故障注入
      event_orchestrator/  单进程与跨进程 Event 吞吐、背压隔离、崩溃重入与排空门禁
      fabric_node/         Fabric 多进程被测工作节点
      fabric_orchestrator/ Fabric 汇合、流控、死节点摘除与 33 节点超限门禁
      gates/               单进程微基准、框架持久 Task 与多进程容量门禁
      livecell_browser/    真实无头 Chrome 下的 Livecell 首连、morph 延迟与表单脚本体积测量
      micro_hotpaths/      内存检索、本地有序集合、Duration 与 HTML 转义热路径微基准
      resident_node/       带持久计数与 fence 存储的 Resident 被测节点
      resident_orchestrator/ Resident 稳态、冻结、崩溃接管、网络分区与虚拟机暂停门禁
      saturate/            各容量上限持续 60s 超限施压的内存与句柄稳定性驱动
      surfaces/            全协议与官方插件性能面、2 倍过载恢复及 2 小时 soak 驱动
      task_orchestrator/   共享数据源下的持久 Task、MapReduce 扩容与分区门禁

deploy/                    基于同一镜像的多环境部署模板
  compose/                 N=1、NGINX、Caddy、split 与 full-stack 五种 Compose 拓扑
  ec2/                     systemd 单元、环境预设及 NGINX/Caddy 配置
  k8s/                     Kustomize 基础层、app/split、Gateway API、Ingress 与回滚清单
  observability/           Prometheus 抓取配置、四组告警规则与 Grafana 看板
  template/                业务应用直接复用的多阶段 Dockerfile 模板

tests/                     工作区级黑盒进程测试、部署静态审计与打包消费者夹具
  runtime/                 真实进程协议往返、Task 恢复与优雅退出黑盒测试
  deploy/                  镜像、代理、Kustomize、systemd 与可观测性静态及运行时校验脚本
  repo/                    发布包的外部消费者工程、SMT 不变量模型与布局检查脚本

tools/xtask/               全 Rust 编写的门禁、文档与代码形状审计、clients 管理、测试服务与故障注入工具
clients/                   独立跨端客户端工作区与前端基座（core、tauri、capacitor、webview、fluent、solid、game）
fuzz/                      nightly cargo-fuzz 独立工作区（锁文件由 xtask 从根锁派生）
  src/                     全仓 fuzz target 登记表与有效初始种子生成器
  fuzz_targets/            与登记表一一对应的 libFuzzer 入口文件
  dict/                    按 target 命名的协议关键字字典
  regressions/             按 target 归档的最小化历史回归样本
  tests/                   种子有效性校验与历史回归样本回放测试
third_party/               带安全或功能补丁的上游 crate 本地副本
docs/                      产品规格、运行模型、Procedure、配置、容量、可靠性与设计文档
```

仓库不保留 `experiments/` 目录，原型验证完成后并入正式包或 `benchmark/`。`target/`、运行日志与 `.local/` 均为临时生成物，不纳入版本控制。

## 3. `kxed-core`

`kxed-core` 是框架契约内核，不持有任何网络监听器、连接实现、成员表或任务队列；HTTP 流水线在启动期一次性封存（seal），请求热路径零锁运行：

```text layout
crates/core/src/
  audit/                   审计 Actor、操作者 ID 类型配置、task-local 作用域与审计列 DDL
  auth/                    Cedar 统一授权契约：Authorizer、AuthContext、FilterPlan 与 SchemaRegistry
  cbor/                    与 ciborium 兼容的原生 CBOR 编解码器与超大 bignum 预扫拦截
  command/                 运维命令 Command 契约、参数规范、表格与键值输出及 /stat 段落接口
  config/                  ConfigSection、多源配置叠加、Secret 保护与加密配置文件解密
  crypto/                  app.key 派生、AES-256-GCM 加解密、签名 URL/token、Cookie 与入站 Webhook 验签
  database/                SQL 表名与前缀校验基座（TableNameError、validate_table_name、derive_index_name）与 SeaORM 错误分类
  debug_trace/             插件自报 trace 采集 SPI、脱敏管线、会话作用域与面板注册表
  event_bus/               轻量跨插件脱敏事件总线 SPI（EventEmitter、PluginEventBus、PendingEvents 与防循环跳数）
  handler/                 AppCtx、Authenticated 提取器、AppErr、失败分类、分页、Multipart 与库身份核验
  http/                    原生 HTTP 路由器、请求与响应体、提取器、中间件、Range、SSE 与 WebSocket 契约
  plugin/                  Plugin 六阶段生命周期、依赖拓扑排序、健康状态、回滚与受管任务组
  report/                  ErrorReporter 异常上报契约、有界缓冲队列与后台串行上报线程
  request/                 封存式 HTTP 流水线、RequestContext、多 guard 身份集、可信代理 ClientIp 与多租户提取器
  stream_guard/            长连接流守卫 GuardedStream：停机排空与每秒身份复查宽限
  testing/                 PluginHarness、请求与 WS 路由测试夹具、共享测试期限常量与可控时钟 TestClock
  transport/               ConnectionSink 抽象、Ws/WsRoutes 契约与运维端口 ManagementRoutes
  capability.rs            内部进程执行面开关 ProcessCapabilities
  clock.rs                 统一墙钟与单调钟读取入口（支持测试时钟接管）
  ctx.rs                   全上下文共用的 AppCtxAccess 与密码学扩展 AppCtxCrypto
  ctx_tests.rs             AppCtxAccess 在各类上下文上的行为测试
  execution.rs             防循环放大的执行来源标记 ExecutionOrigin
  fs_watch.rs              目录指纹扫描与停机轮询基础工具
  http_limit.rs            宿主注入的核心 HTTP 请求体上限 HttpBodyLimit 与 handler 时限 HttpHandlerTimeout
  kind.rs                  基于 blake3 的跨进程声明 64 位标识派生工具
  push_error.rs            在线推送错误分类 PushError
  push_spi/                按 uid 在线推送与通知刷新的宿主反向注入接口
  server_version.rs        外部数据库与检索引擎最低服务端版本判定
  sync.rs                  支持 cfg(kxed_loom) 切换的原子量与同步原语入口
  topology.rs              只升不降的集群拓扑锁存器 ProcessTopology（驱动进程内状态降级自检）
  trace.rs                 跨进程 TraceContext 与宿主 span 注入钩子
  wire.rs                  Uid 与投递拒绝基元 Reject
  wire_shape.rs            跨节点声明形状诊断指纹表 WireShape
  lib.rs                   内核精选公开导出面
```

## 4. `kxed-runtime`（Fabric）

`kxed-runtime` 是框架私有的运行时包，提供有界的节点通信与成员管理。所有队列同时受条数与字节配额约束，载荷按 `Bytes` 分段零拷贝传递，成员变化通过不可变快照无锁发布：

```text layout
crates/runtime/src/fabric/
  ask_table/               跨节点 ask/ack 等待槽、应答通道与超时管理
  codec/                   Envelope 帧编解码与协议头校验
  config/                  fabric 配置段、种子地址解析与参数校验
  discovery/               可插拔 PeerDiscovery 抽象与静态 seeds/DNS、UDP 组播、共享存储心跳实现
  fuzz_entry/              fuzz feature 下的帧、Noise 握手、加密记录、Hello 与 gossip 解码入口
  handle/                  FabricHandle 所有权与运行状态管理
    delivery/              本机与跨节点 tell、ask、用户及主题投递
    lifecycle/             运行时引导启动、后台任务监管与独立预算停机
    mesh/                  连接接纳、种子拨号、会话切换与成员快照发布
    placement/             放置候选集计算、quorum 一致性判定与周期探针
    tests/                 句柄投递、会话汇合与放置行为测试
  membership/              可插拔 MembershipBackend 抽象、chitchat gossip 实现（AEAD 与重放窗口）及 StaticMembership
  placement/               HRW 哈希打分、Pinned 归址与多数派裁决算法
  session/                 点对点加密会话状态机
    hello/                 Hello 协议版本核验、准入确认与 wire 形状表交换
    presence/              跨节点 Presence 路由广播与权威快照同步
    secure/                Noise NNpsk0 握手与原地 AES-256-GCM 记录层
    write/                 帧合批写出与控制帧优先级调度
    tests/                 握手认证、篡改拒绝、信用流控、远端取消与退出测试
  tests/                   真实 UDP gossip 与多节点会话集成测试
  auth.rs                  PSK 与回环默认密钥的 blake3 多用途派生
  budget.rs                进程级线路字节配额管理
  executor.rs              入站 Tell/Ask 处理器调用与 panic 隔离
  inbound.rs               入站租约与空闲回收
  metrics/                 运行时的低基数 Prometheus 指标
  parts.rs                 零拷贝分段载荷 Bytes 组装
  task_gate.rs             外部根任务与内部子任务双层准入门控
  task_load.rs             执行节点队列深度快照广播
  types/                   NodeId、Dest、Envelope、保留 KIND_* 与固定容量常量
  wire_shape.rs            对端 wire 形状差异比对与告警记录
  mod.rs                   面向能力包与自定义装配的底层导出面
```

## 5. `kxed-runtime`（Task）

`kxed-runtime` 独占后台任务与定时调度语义，发布唯一的 `TaskPlugin`。限定 `Normal`、`Map`、`MapReduce` 三种模式与 `Now`、`At`、`After`、`Cron` 四类触发器，输入在准入时一次编码为 `Bytes`：

```text layout
crates/runtime/src/task/
  commands/                task 与 cron 系列运维子命令实现
  context/                 TaskCtx、MapCtx、ReduceCtx、投递幂等键与取消令牌
  cron/                    Cron 计划与触发实例 ID 派生、状态控制与错误类型
  durable/                 持久任务领取、租约续期、重试检查点、存储时钟对齐与 Cron 补跑
  entry/                   内存任务生命周期状态与结果配额记账
  error/                   公开错误枚举、CallFailure 失败分类与 HTTP 状态码映射
  fuzz_entry/              远端执行信封、存储记录、Cron 表达式与游标解码 fuzz 入口
  graph/                   Map 与 MapReduce 子图准入、重排窗口与结果归集
  host/                    由宿主反向注入的跨进程执行路由、控制与 Cron 放置 SPI
  idempotency/             幂等键指纹计算与冲突预留
  metrics/                 kxed_task_* 指标族、耗时与排队直方图渲染
  middleware/              包裹每次 NormalTask 执行尝试的中间件链
  options/                 提交选项、两档重试策略、IdempotencyKey 与计划身份
  registration/            inventory 声明收集与跨类型唯一性校验
  registry/                任务编解码桥与子图注册表
  runtime/                 内存调度引擎、延时计时器、Cron 持有者与子图账本
    cron/                  显式内存模式下的 Cron 归属交接、栅栏与墓碑表
    engine/                执行派生与级联取消绑定
    execution/             Normal 与 MapReduce 工作协程、远端转发与并发槽位
  service/                 TaskService 核心门面、事务内提交（.within）与远端执行入口
    admission/             一次性任务准入与延时跨度校验
    control/               跨本机、远端与持久存储的状态查询、取消、队列控制与维护快照
    cron/                  Cron 计划注册、暂停恢复与存储同步
    dead/                  死信分页查询、单条与批量重放及清理
  settings/                tasks.* 配置段解析与队列并发校验
  storage/                 持久存储抽象协议、共享控制行与互斥键语义
    redis/                 基于 Lua 原子脚本的 Redis/Valkey 存储实现
    sql/                   支持 PostgreSQL、MySQL、TiDB、SQLite 的 SeaORM 存储与组提交实现
  submit/                  链式提交构建器 Submit（延时、唯一键、互斥键、重试与事务绑定）
  task_id/                 不透明 TaskId、子任务键与放置亲和键 TaskAffinity
  task_plugin/             TaskPlugin 六阶段生命周期接线与排空预算控制
  trigger/                 一次性触发器 InstanceTrigger 与五段/命名时区 Cron 解析器
  capacity.rs              准入容量硬上限常量
  codec.rs                 业务载荷严格无尾随字节 CBOR 编解码
  contract.rs              NormalTask、MapTask、MapReduceTask 执行契约
  ctx.rs                   注入所有上下文的 AppCtxTasks 扩展方法
  handle.rs                TaskHandle 与 TaskResult 结果读取器
  mode.rs                  封闭的三元枚举 TaskMode
  outcome.rs               终态 TaskOutcome、取消结局与 MapReport
  output_error.rs          业务输出错误包装及 HTTP 映射
  result_store.rs          内存终态结果账本
  sealed.rs                #[task(encrypted)] 落库载荷透明加解密
  status.rs                任务运行状态枚举 TaskStatus
  sync.rs                  支持 loom 模型检查的同步原语入口
  testing.rs               TestApp 使用的任务提交观察钩子
  mod.rs                   能力包公开 API 导出
```

## 6. Procedure、Event、Presence 与 Resident 能力模块

| 能力模块（`kxed-runtime`） | 目录 | 核心职责与依赖边界 |
|---|---|---|
| `kxed-runtime`（`procedure`） | `crates/runtime/src/procedure/` | `#[query]` / `#[mutation]` / `#[subscription]` 注册表、8 步 `execute` 流水线、REST 投影、`/_rpc` HTTP/WS 传输、`./app rpc` 命令与 `RpcRouter`；只依赖 `kxed-core`、`kxed-macros`、`kxed-duration` |
| `kxed-runtime`（`event`） | `crates/runtime/src/event/` | 类型化事件注册表、有界订阅队列、进程内扇出、解码与 panic 隔离及指标；与客户端 WebSocket 主题分离 |
| `kxed-runtime`（`presence`） | `crates/runtime/src/presence/` | 单持有者 LWW 在线路由表、`ConnectionSink` 绑定、快照反熵收敛与成员跟踪；客户端 `topic` 广播位于 facade 的 `topic/` 与 `events/` |
| `kxed-runtime`（`resident`） | `crates/runtime/src/resident/` | `#[resident]` 实体表、单实体邮箱协程、HRW 视图消费、进程级租约、接管门控与跨节点调用协议（合同见 [RESIDENT.md](../../crates/runtime/docs/RESIDENT.md)） |

## 7. `kxed` facade 与默认 assembly

`kxed` 整合 `#[kxed::main]`、`App` 构建器、协议运行循环、日志与 OTel 导出、官方插件重导出及精简 `prelude`。默认特性树不含任何 SQL 驱动或对象存储依赖（SQLite 存储通过可选特性 `task-sqlite` 或 `seaorm-sqlite` 选入），保证最小应用拥有精简的编译依赖树。

```text layout
crates/kxed/src/
  app/                     App 构建器、Policy 与健康检查登记、启停监督及 cli/ 运维命令树分发
  assembly/                私有默认装配：启动 Fabric、组装插件图并把运行时实现注入各能力 SPI
  connection/              TCP/WS 连接状态、线路长度校验、ConnectionSink 实现与出站过滤回调
  context/                 HTTP 请求守卫、AppCtx 重导出及命令进程内的投递拦截
  jobs.rs                  Task、Dispatch 与 Resident 跨注册表键冲突校验
  limits.rs                经 kxed::limits 公开的框架容量与期限常量
  logging/                 RUST_LOG 与 KXED_LOG_FORMAT 驱动的有界非阻塞日志订阅器
  mailbox/                 #[dispatch] 注册表、本机直调与跨节点 Ask 路由选路
  maintenance.rs           kxed::maintenance 维护模式公开类型重导出
  outbound/                连接帧与 UDP 报文出站队列、公平份额控制及字节许可
  plugin/                  kxed-core Plugin SPI 重导出
  plugins/                 按 feature 门控重导出的官方插件模块（每插件一文件）
  position/                Procedure 的 task 与 resident 执行位置桥接及内置 task.status/cancel
  prelude.rs               日常业务开发精选导入集
  protocol/                HTTP/1、HTTP/2、TLS、WebSocket（含 Socket 通道）、TCP、UDP 运行循环与维护模式
  serialization.rs         框架信封 postcard 与业务载荷 CBOR 编解码辅助函数
  server/                  宿主服务器运行引擎：Server 配置、连接配额、请求 ID、统一指标采集器与停机协调器
  task.rs                  kxed::task 后台任务与 Cron 公开类型重导出
  telemetry/               telemetry 配置段与 otel 特性下的 OTLP 追踪、日志及可插拔 OTel 指标导出
  testing/                 PluginHarness 重导出、TestApp 全栈测试客户端、可控时钟与多进程 TestCluster
  tests/                   宿主层集成与回归测试
  tokio.rs                 自动补齐 crate 路径的 kxed::tokio 包装模块
  topic/                   连接主题订阅表、广播快照与服务端 subscribe_topic 流
  __private.rs             供过程宏展开引用的隐藏实现桥
  api.rs                   框架 Result 别名与 AppErr 重导出
  ctx.rs                   宿主层扩展 trait：AppCtxPush、AppCtxPresence 与 AppCtxEvent
  fs.rs                    异步写入单个文件、提交和中止
  fuzz_entry.rs            请求 ID、traceparent 与频道控制帧解码 fuzz 入口
  lib.rs                   facade 根命名空间与主题模块定义
```

根路径与各主题模块的完整导出清单由 [SPEC 第 2 节](../reference/SPEC.md#2-应用依赖和入口) 维护。


## 8. 官方 integration plugin

[插件清单](../../crates/plugins/docs/README.md) 列出每个模块、feature 和注册入口。实现放在 `crates/plugins/src/`，对应用的导出由 `crates/kxed/src/plugins/` 提供。开发新插件前先读[生命周期](../../crates/core/docs/PLUGIN.md)。

## 9. Examples、benchmark 与部署示例

- [examples](../../examples/README.md) 放独立可运行的项目，每个示例写明依赖和预期结果。
- [benchmark](../../benchmark/README.md) 放测量程序和判定标准。
- [deploy](../../deploy/README.md) 放可运行的部署模板和各环境手册。

## 10. 测试所有权

| 验证层级与范围 | 必须证明的核心合同 | 运行入口 |
|---|---|---|
| 包内单测与集成测试 | 注册表校验、状态机转换、有界容量拒绝、错误码与资源自动释放 | `cargo xtask gate --only test` |
| `kxed-core` 与插件夹具 | 插件拓扑排序、激活屏障、启动失败逆序回滚、受管任务排空与流水线封存 | `cargo xtask gate --only test` |
| Task 全模式与竞态 | 三种模式、四种触发器、Cron 时区与重叠策略、子图流控、租约栅栏、幂等键与字节记账 | `cargo xtask gate --only test`、真实库轮次 |
| Fabric 与 Resident 协议 | 多数派 quorum、接管握手、Noise 篡改拒绝、Presence 反熵收敛与 wire 往返 | `cargo xtask gate --only test` |
| 零环境单进程全表面 | 默认装配下的全协议往返、Task/Event/Presence/Resident 协作与 SIGTERM 干净退出（见 [`tests/runtime/README.md`](../../tests/runtime/README.md)） | `cargo xtask default-process-smoke` |
| Livecell 与 Task 多进程冒烟 | 跨进程页面归址代理、共享上传、SIGKILL 快照重挂；共享库跨进程控制、故障接管与 Cron 延续 | `cargo xtask livecell-cluster-smoke`、`task-cluster-smoke` |
| 运行时终局故障自停机 | 注入 Fabric 内部任务异常后，进程无需外部信号即走停机路径并以非零码退出 | `cargo xtask fabric-failure-smoke` |
| Event 多进程扇出与隔离 | 单/多发布者完整序号、慢订阅者背压隔离、panic 恢复、崩溃无重放与停机排空 | `kxed-event-orchestrator` |
| 发布包外部消费者 | 打包 `.crate` 后在仓库外独立解析编译默认 facade、直接内核/插件组合与重命名宏展开 | `cargo xtask package` |
| Livecell 浏览器构建与端到端 | `runtime.js` 产物逐字节可复现；亮暗主题与移动端无脚本错误、无 CSP 违规、axe 的 WCAG A/AA 规则（`color-contrast` 除外）无违规且满足体积与 morph 预算 | `browser-check`、`browser-bundle`、`browser-regression` |
| Release 性能与饱和门禁 | 固定负载下的吞吐、尾延迟、超限 60s 内存零泄漏与多节点扩展比（见 [BENCH](../../benchmark/docs/BENCH.md)） | `cargo xtask perf-smoke`、各 benchmark 二进制 |
| 部署清单静态与运行时校验 | Compose、EC2、Kustomize 渲染、运维端口隔离、PSK 引用与 quorum 滚动不变量 | `deploy/compose/validate.sh`、`tests/deploy/static.sh`、`k8s-runtime` |

## 11. 文件形状与发布门禁

代码与测试约束见[贡献指南](../../CONTRIBUTING.md#仓库规则)。各项门禁的入口见 [xtask](../../tools/xtask/README.md)。

## 12. 教程的归属模块

修改公开行为时，在[教程目录](../guide/README.md)找到相关章节，同步[参考手册](../reference/README.md)和[示例](../../examples/README.md)。一个示例跨多个包时，分别核对注册位置、调用者能观察到的结果和失败后的恢复步骤。

| 涉及的实现 | 教程中要保留的验收条件 |
| --- | --- |
| 主包监听器、JSON-RPC 插件 | [独立监听](../guide/32-jsonrpc-listener.md)检查主端口不可访问该路由，并覆盖请求体恰好达到和超过上限两种情况 |
| 数据库插件与事务回调 | [事务超时](../guide/33-transaction-timeout.md)在回滚完成后重新查库，确认超时写入没有保留 |
| 派生宏、Fly 表单与资源 | [表单与记录](../guide/34-fly-records.md)检查重命名、类型校验和服务端字段保护 |
