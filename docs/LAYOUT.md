# 仓库布局

> [!NOTE]
> 本文规定 `kxed` 工作区的四层依赖边界、目录结构、模块职责与测试所有权。标为 `text layout` 的目录树由 `cargo xtask docs-check` 与 Git 跟踪文件实时核对。

- **锁文件管理**：根 `Cargo.lock` 是框架、示例与基准套件的唯一主锁；独立工作区 `fuzz/` 与 `desktop/` 的锁文件分别由 `cargo xtask fuzz lock` 与 `cargo xtask desktop lock` 从根锁派生，由门禁核对共有包版本一致。
- **可选便利层**：facade crate `kxed` 提供默认装配与重导出，但应用与第三方插件可直接依赖 `kxed-core`、`capabilities/*` 或 `kxed-plugin-*`。feature 仅控制编译期依赖导出，不隐式发起外部连接。

## 1. 分层和依赖方向

工作区按职责划分为严格的四层单向依赖边界（箭头表示「依赖」，即 `kxed-core` <- `capabilities/*` 与 `plugins/*` <- `kxed` facade <- 业务应用与桌面宿主）：

```mermaid
flowchart TD
    app["业务应用与 desktop/kxed-tauri"] --> facade["顶层宿主: kxed facade (默认装配与协议入口)"]
    app --> direct["直接装配: 按需选用 capabilities/* 与 plugins/*"]
    facade --> caps["能力层: kxed-procedure, kxed-task, kxed-event, kxed-presence, kxed-resident"]
    facade --> plugins["官方插件层: kxed-plugin-* 与 kxed-livecell-*"]
    direct --> caps
    direct --> plugins
    caps --> fabric["内部传输底座: kxed-fabric"]
    caps --> core["契约内核: kxed-core (生命周期、配置、上下文与错误)"]
    plugins --> core
    fabric --> core
    core --> leaf["叶子基础包: kxed-macros, kxed-duration"]
```

内核、能力层与顶层宿主的 Cargo 依赖图：

```mermaid
flowchart TD
    tauri["desktop/kxed-tauri"] --> kxed["kxed facade"]
    tauri --> procedure["kxed-procedure"]
    tauri --> core["kxed-core"]
    kxed -->|"默认装配"| procedure
    kxed -->|"默认装配"| task["kxed-task"]
    kxed -->|"默认装配"| epr["kxed-event, kxed-presence, kxed-resident"]
    epr --> fabric["kxed-fabric"]
    epr --> core
    procedure --> core
    task --> core
    fabric --> core
    procedure --> macros["kxed-macros"]
    task --> macros
    epr --> macros
    core --> macros
```

官方插件层的 Cargo 依赖图（只依赖 `kxed-core`、`kxed-procedure`、`kxed-duration` 及下层官方插件，严禁反向依赖 `kxed` 或 `kxed-fabric`）：

```mermaid
flowchart LR
    rpc_transports["kxed-plugin-rpc-mcp, -grpc, -ts, -java, -php"] --> procedure["kxed-procedure"]
    reliable_push["kxed-plugin-reliable-push"] --> procedure
    reliable_push -->|"可选"| redis["kxed-plugin-redis"]
    openapi["kxed-plugin-openapi"] --> procedure
    device_lease["kxed-plugin-device-lease"] --> cache["kxed-plugin-cache"]
    search["kxed-plugin-search"] --> seaorm["kxed-plugin-seaorm"]
    features["kxed-plugin-features"] --> seaorm
    settings["kxed-plugin-settings"] --> seaorm
    notify["kxed-plugin-notify"] --> seaorm
    notify --> http_client["kxed-plugin-http-client"]
    ip["kxed-plugin-ip"] -->|"可选"| http_client
    ledger["kxed-plugin-ledger"] -->|"可选"| seaorm
    consensus["kxed-plugin-consensus"] --> core["kxed-core"]
    seaorm --> seaorm_macros["kxed-plugin-seaorm-macros"]
    settings --> settings_macros["kxed-plugin-settings-macros"]
    procedure --> core
    redis --> core
    cache --> core
    seaorm --> core
    http_client --> core
```

Livecell 三层组件树独立于 `kxed-core`，仅通过宿主适配器 `kxed-plugin-livecell` 接入生命周期：

```mermaid
flowchart TD
    settings["kxed-plugin-settings"] -->|"可选"| fly["kxed-livecell-fly"]
    plugin_livecell["kxed-plugin-livecell"] --> livecell["kxed-livecell"]
    plugin_livecell -->|"可选"| fly
    plugin_livecell --> plugin_i18n["kxed-plugin-i18n"]
    plugin_livecell --> core["kxed-core"]
    fly --> sdui["kxed-livecell-sdui"]
    sdui --> livecell
    livecell --> i18n["kxed-i18n"]
    plugin_i18n --> i18n
    plugin_i18n --> core
```

各层边界与 `cargo xtask manifest-check` 机械约束汇总如下：

| 层级或检查项 | 职责与隔离规则 |
|---|---|
| `kxed-core` | 持有 `AppCtx`、`AppErr`、WebSocket 契约与 Plugin/Config 核心协议，工作区内只依赖 `kxed-macros` 与 `kxed-duration` |
| `kxed-fabric` | 位于 Plugin 图下方，不注册 `PluginId` 也不暴露给业务代码；先于插件启动、晚于全部插件关闭 |
| `capabilities/*` | `kxed-task` 与 `kxed-procedure` 不依赖 `kxed-fabric`（跨节点路由由宿主 SPI 反向注入）；其余三个能力仅消费 `kxed-fabric` 窄接口 |
| `kxed` facade | 负责默认能力组装、协议运行循环与模块重导出，对所有官方插件仅保持 optional 依赖 |
| `host` 特权开关 | `kxed-core/host` 与 `kxed-procedure/host` 暴露构造 `Caller` 的入口，仅允许 `kxed`、`kxed-procedure`、`kxed-plugin-rpc-grpc`、`kxed-plugin-rpc-mcp`、`kxed-plugin-livecell`、`kxed-plugin-auth` 与 `desktop/kxed-tauri` 开启，facade 不对外转发 |
| 私有宏包隔离 | `kxed-plugin-seaorm-macros` 仅允许被 `kxed-plugin-seaorm` 依赖，`kxed-plugin-settings-macros` 仅允许被 `kxed-plugin-settings` 依赖 |

## 2. 顶层目录

```text layout
Cargo.toml                 workspace 成员、共享依赖与 [workspace.lints]
Cargo.lock                 根工作区唯一依赖锁，fuzz 与 desktop 锁从它派生
deny.toml                  release license 步使用的许可证白名单
compose.yaml               真实库测试轮次使用的本地数据库、KV 与检索引擎
README.md                  项目概览、快速开始与入口导航
CHANGELOG.md               用户可见的行为变更记录
CONTRIBUTING.md            代码规范、本地门禁与真实库验证指南
SECURITY.md                信任边界、默认防线与漏洞报告流程

crates/                    契约内核、内部底座与顶层宿主，均不直接充当业务 Plugin
  core/                    Config、Plugin SPI、生命周期、请求流水线、加密与测试工具
  duration/                时长文本与时间戳解析格式化叶子包
  fabric/                  成员视图、加密会话、有界信箱、信用流控与跨节点 ask/tell
  macros/                  query/mutation/subscription、task、event、resident、Validate 等过程宏
  kxed/                    App 宿主、默认装配、HTTP/WS/TCP/UDP 运行时、CLI 与 prelude
  smoke/                   真实进程协议与故障冒烟二进制及集成测试

capabilities/              默认装配无条件注册的五大核心能力包
  procedure/               类型化契约、8 步安全流水线、REST 投影、/_rpc HTTP/WS 与 rpc 命令
  task/                    统一 Task 注册表、四种触发器、持久存储协议、图协调与指标
  event/                   类型化 Event 注册表、有界扇出队列与订阅生命周期
  presence/                在线 uid 路由表、连接绑定、跨节点收敛与成员跟踪
  resident/                有状态单活实体、HRW 放置、租约、接管门控与条件写栅栏

plugins/                   通过可选 feature 接入的官方插件包
  auth/                    可撤销 token 与会话认证、JWT、Argon2 密码与内置账户表
  authz/                   按 guard 隔离的多域 RBAC 路径与动作授权
  cache/                   Moka 内存与 Redis 双后端缓存及分布式互斥锁
  consensus/               复制状态机与 Raft 共识插件、WAL 顺序日志、快照压缩与线性一致读
  device-lease/            多端唯一操作权租约与跨端接管踢出
  draw/                    无偏随机洗牌、不放回抽取与 blake3 承诺揭示见证工具包
  features/                功能开关百分比放量、作用域覆盖表、路由守卫与运维命令
  http-client/             有界出站 HTTP 客户端、公网目标 SSRF 防护、重试与测试桩
  i18n/                    HTTP 多语言协商与文案加载（kxed-plugin-i18n）
    catalog/               独立于 kxed-core 的 Fluent 目录与回退引擎（kxed-i18n）
    locales/               内置 en、hi 与 zh-CN 校验文案
    src/                   I18nPlugin、i18n 配置段与 RequestLanguage 提取器
    tests/                 多语言协商与生命周期集成测试
  inspect/                 进程内最近请求与 SQL 形状环形缓冲及运维端口 /inspect/requests 与 /inspect/mcp
  ip/                      本地 MMDB 国家与 ASN 查询、国家路由守卫及后台热更新
  ledger/                  Sans-I/O 复式账本内核、分片攒批运行时、WAL/SQL 存储与局内子账本
  reliable-push/           delivery = reliable 订阅的序号分配与重放日志（内存与 Redis）
  notify/                  站内信、在线推送与外部通道的事务 outbox 投递与死信管理
  object-store/            S3 兼容与本地目录对象存储、流式缓冲配额、签名 URL 与图片变体
  openapi/                 utoipa OpenAPI 3.1 生成、Procedure REST/RPC 投影与文档页
  redis/                   有界 Fred Redis/Valkey 连接池与健康探测
  rpc-grpc/                对外 Procedure 的动态 protobuf 描述符、.proto 导出与 gRPC 服务
  rpc-java/                ./app rpc java 标准库 Java 21 单文件客户端生成器
  rpc-mcp/                 对外 Procedure 的 Streamable HTTP MCP 工具服务（POST /mcp）
  rpc-php/                 ./app rpc php PHP 8.2 单文件客户端生成器
  rpc-ts/                  ./app rpc ts TypeScript 客户端生成器与 client/ 浏览器运行时源码
  seaorm/                  SeaORM 多数据库池、具名连接、重放事务、审计、多租户、乐观锁与分页；macros/ 为实体属性宏
  search/                  全文检索、分析聚合与业务表 outbox 同步（内置 SQL/内存与六种外部引擎）
  security/                安全头、CORS、无状态 CSRF、WS Origin、可信代理与多档限流
  session/                 摘要落库的内存、Redis 与 SQL 会话存储及同步器令牌 CSRF
  settings/                带版本并发控制的运行期设置组、自动刷新与 Fly 设置页；macros/ 为派生宏
  state-machine/           扁平持久化业务状态机，支持 Guard、异步回调、CAS 并发、幂等重放与 Memory/SQL/Redis 存储适配器
  templates/               MiniJinja 服务端自动转义模板渲染与开发态热重载
  livecell/                服务端驱动 UI 框架及其 kxed 宿主集成层
    engine/                组件运行时、类型化 HTML、wire 协议、morph 与浏览器脚本构建
    sdui/                  表单字段、校验、表格、详情、仪表盘、通知、导航面板与设计系统
    fly/                   多租户管理后台应用层：Panel、Resource CRUD、账户契约与内置运维页
    plugin/                kxed 生命周期挂载、/_livecell 协议入口、跨节点转发重挂与账户路由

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
  livecell-cluster/        多进程 Livecell 归址转发、共享对象上传与快照重挂
  fly-tenant/              Fly 多租户后台：SeaORM 账户、两步验证与订单行级授权
  full-admin/              四种 Panel 布局共用同一套电商后台 Resource 与服务
  mailer/                  JWT 邮箱读取、SMTP 错误分类重试、durable 事件与通知通道
  webhook/                 事件驱动带死信的 HMAC 签名出站 webhook 投递
  mcp/                     挂载在业务端口并受 Auth 保护的手写 MCP 服务示例
  procedure-cluster/       多进程 task 与 resident 位置 Procedure 的崩溃接管与 quorum 验证
  resident-sql/            基于 SQL 条件写 fence 的有状态 Resident 示例
  result-dispatch/         #[dispatch] 跨进程调用、失败分类与重试边界
  rpc-clients/             /_rpc 值调用与流订阅示例，clients/ 含 Java 与 PHP 客户端验收样例
  search/                  Search 索引构建、outbox 同步、回表水合与引擎切换
  task-queues/             队列隔离、优先级、.within 事务下单、死信运维与积压告警 Cron
  site/                    基于 Livecell 与 SDUI 构建的 kxed.dev 官方文档与演示站点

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
      livecell_browser/    真实无头 Chrome 下的 Livecell 首连与 morph 延迟测量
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
  cloudflare/              kxed.dev 官网与在线演示的 Cloudflare Containers 编排

tests/                     工作区级黑盒进程测试、部署静态审计与打包消费者夹具
  runtime/                 真实进程协议往返、Task 恢复与优雅退出黑盒测试
  deploy/                  镜像、代理、Kustomize、systemd 与可观测性静态及运行时校验脚本
  repo/                    验证发布 tarball 独立可用性的外部消费者工程集合

tools/xtask/               全 Rust 编写的门禁、文档与代码形状审计、测试服务与故障注入工具
desktop/                   Tauri 2 桌面端独立工作区（锁文件由 xtask 从根锁派生）
  kxed-tauri/              连接桌面 WebView 与本机或远程 kxed Procedure 的 Tauri 插件包
    src/                   IPC 分发、窗口鉴权、取消流、系统钥匙串与离线身份快照插件
    capabilities/          仅授权主窗口调用的应用权限模板
    tests/                 三种混合路由拓扑、流取消、多窗口句柄隔离与 ACL 集成测试
  example/                 基于真实 wry 窗口运行三种部署模式的桌面端示例应用
fuzz/                      nightly cargo-fuzz 独立工作区（锁文件由 xtask 从根锁派生）
  src/                     全仓 fuzz target 登记表与有效初始种子生成器
  fuzz_targets/            与登记表一一对应的 libFuzzer 入口文件
  dict/                    按 target 命名的协议关键字字典
  regressions/             按 target 归档的最小化历史回归样本
  tests/                   种子有效性校验与历史回归样本回放测试
third_party/               带安全或功能补丁的上游 crate 本地副本
docs/                      产品规格、运行模型、Procedure、配置、容量、可靠性与设计文档
```

仓库不保留 `experiments/` 目录，原型验证收口后并入正式包或 `benchmark/`；`target/`、运行日志与 `.local/` 均为临时生成物，不纳入版本控制。

## 3. `kxed-core`

`kxed-core` 是框架契约内核，不持有任何网络监听器、连接实现、成员表或任务队列；HTTP 流水线在启动期一次性封存（seal），请求热路径零锁运行：

```text layout
crates/core/src/
  access/                  按 guard 组织的 Grants、GuardAccess 与对象级 Policy 注册表
  audit/                   审计 Actor、操作者 ID 类型配置、task-local 作用域与审计列 DDL
  cbor/                    与 ciborium 兼容的原生 CBOR 编解码器与超大 bignum 预扫拦截
  command/                 运维命令 Command 契约、参数规范、表格与键值输出及 /stat 段落接口
  config/                  ConfigSection、多源配置叠加、Secret 保护与加密配置文件解密
  crypto/                  app.key 派生、AES-256-GCM 加解密、签名 URL/token、Cookie 与入站 Webhook 验签
  handler/                 AppCtx、Authenticated 提取器、AppErr、失败分类、分页、Multipart 与库身份核验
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
  http_limit.rs            宿主注入的核心 HTTP 请求体上限 HttpBodyLimit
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

## 4. `kxed-fabric`

`kxed-fabric` 是框架私有的有界通信与成员底座。所有队列同时受条数与字节配额约束，载荷按 `Bytes` 分段零拷贝传递，成员变化通过不可变快照无锁发布：

```text layout
crates/fabric/src/
  ask_table/               跨节点 ask/ack 等待槽、应答通道与超时管理
  codec/                   Envelope 帧编解码与协议头校验
  config/                  fabric 配置段、种子地址解析与参数校验
  discovery/               可插拔 PeerDiscovery 抽象与静态 seeds/DNS、UDP 组播、共享存储心跳实现
  fuzz_entry/              fuzz feature 下的帧、Noise 握手、加密记录、Hello 与 gossip 解码入口
  handle/                  FabricHandle 所有权与运行状态管理
    delivery/              本机与跨节点 tell、ask、用户及主题投递
    lifecycle/             底座引导启动、后台任务监管与独立预算停机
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
  metrics/                 低基数底座 Prometheus 指标
  parts.rs                 零拷贝分段载荷 Bytes 组装
  sync.rs                  支持 loom 模型检查的同步原语入口
  task_gate.rs             外部根任务与内部子任务双层准入门控
  task_load.rs             执行节点队列深度快照广播
  types/                   NodeId、Dest、Envelope、保留 KIND_* 与固定容量常量
  wire_shape.rs            对端 wire 形状差异比对与告警记录
  lib.rs                   面向能力包与自定义装配的底层导出面
```

## 5. `kxed-task`

`kxed-task` 独占后台任务与定时调度语义，发布唯一的 `TaskPlugin`。限定 `Normal`、`Map`、`MapReduce` 三种模式与 `Now`、`At`、`After`、`Cron` 四类触发器，输入在准入时一次编码为 `Bytes`：

```text layout
capabilities/task/src/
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
  lib.rs                   能力包公开 API 导出
```

## 6. Procedure、Event、Presence 与 Resident 能力 crate

| 能力 crate | 目录 | 核心职责与依赖边界 |
|---|---|---|
| `kxed-procedure` | `capabilities/procedure/` | `#[query]` / `#[mutation]` / `#[subscription]` 注册表、8 步 `execute` 流水线、REST 投影、`/_rpc` HTTP/WS 传输、`./app rpc` 命令与 `RpcRouter`；只依赖 `kxed-core`、`kxed-macros`、`kxed-duration` |
| `kxed-event` | `capabilities/event/` | 类型化事件注册表、有界订阅队列、进程内扇出、解码与 panic 隔离及指标；与客户端 WebSocket 主题分离 |
| `kxed-presence` | `capabilities/presence/` | 单持有者 LWW 在线路由表、`ConnectionSink` 绑定、快照反熵收敛与成员跟踪；客户端 `topic` 广播位于 facade 的 `topic/` 与 `events/` |
| `kxed-resident` | `capabilities/resident/` | `#[resident]` 实体表、单实体邮箱协程、HRW 视图消费、进程级租约、接管门控与跨节点调用协议（合同见 [RESIDENT.md](../capabilities/resident/docs/RESIDENT.md)） |

## 7. `kxed` facade 与默认 assembly

`kxed` 整合 `#[kxed::main]`、`App` 构建器、协议运行循环、日志与 OTel 导出、官方插件重导出及精简 `prelude`。默认特性树不含任何 SQL 驱动或对象存储依赖（SQLite 存储通过可选特性 `task-sqlite` 或 `seaorm-sqlite` 选入），保证最小应用拥有精简的编译依赖树。

```text layout
crates/kxed/src/
  app/                     App 构建器、Policy 与健康检查登记、启停监督及 cli/ 运维命令树分发
  assembly/                私有默认装配：启动 Fabric、组装插件图并将底座实现反向注入各能力 SPI
  connection/              TCP/WS 连接状态、线路长度校验、ConnectionSink 实现与出站过滤回调
  context/                 HTTP 请求守卫、AppCtx 重导出及命令进程内的投递拦截
  grpc/                    grpc 特性下将 AppErr 与能力错误映射为保留重试分类的 tonic::Status
  logging/                 RUST_LOG 与 KXED_LOG_FORMAT 驱动的有界非阻塞日志订阅器
  mailbox/                 #[dispatch] 注册表、本机直调与跨节点 Ask 路由选路
  outbound/                连接帧与 UDP 报文出站队列、公平份额控制及字节许可
  plugin/                  kxed-core Plugin SPI 重导出
  plugins/                 按 feature 门控重导出的官方插件模块（每插件一文件）
  position/                Procedure 的 task 与 resident 执行位置桥接及内置 task.status/cancel
  protocol/                HTTP/1、HTTP/2、TLS、WebSocket（含 Socket 通道）、TCP、UDP 运行循环与维护模式
  runtime/                 内部 RuntimeConfig、连接配额、请求 ID、核心指标渲染器与停机协调器
  telemetry/               telemetry 配置段与 otel 特性下的 OTLP 追踪及指标导出
  testing/                 PluginHarness 重导出、TestApp 全栈测试客户端、可控时钟与多进程 TestCluster
  tests/                   宿主层集成与回归测试
  topic/                   连接主题订阅表、广播快照与服务端 subscribe_topic 流
  __private.rs             供过程宏展开引用的隐藏实现桥
  api.rs                   框架 Result 别名与 AppErr 重导出
  ctx.rs                   宿主层扩展 trait：AppCtxPush、AppCtxPresence 与 AppCtxEvent
  events/                  Event 跨节点帧封装、push/broadcast 适配与 Procedure 动态事件扇出
  fuzz_entry.rs            请求 ID、traceparent 与频道控制帧解码 fuzz 入口
  jobs.rs                  Task、Dispatch 与 Resident 跨注册表键冲突校验
  limits.rs                经 kxed::limits 公开的框架容量与期限常量
  log_window.rs            过载拒绝日志的时间窗限频器
  maintenance.rs           kxed::maintenance 维护模式公开类型重导出
  prelude.rs               日常业务开发精选导入集
  serialization.rs         框架信封 postcard 与业务载荷 CBOR 编解码辅助函数
  sync.rs                  支持 loom 模型检查的同步原语入口
  throttle.rs              进程级单条告警秒级限频器
  tokio.rs                 自动补齐 crate 路径的 kxed::tokio 包装模块
  lib.rs                   facade 根命名空间与主题模块定义
```

根路径与各主题模块的完整导出清单由 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) 维护。

## 8. 官方 integration plugin

官方插件同时提供独立 `kxed-plugin-*` 包与 `kxed::plugins::*` 重导出入口，共享完全相同的类型与生命周期。

### 8.1 安全、认证、会话与缓存插件

| 目录 | facade feature | facade 模块 | 核心职责与主要实现 |
|---|---|---|---|
| `plugins/security` | `security`、`security-redis` | `kxed::plugins::security` | 安全头、CORS、无状态 CSRF、WS Origin、可信代理与内存/Redis 限流 |
| `plugins/session` | `session`、`session-redis`（SQL 随 `seaorm-*`） | `kxed::plugins::session` | 摘要落库的内存、Redis 与 `SqlSessionStore` 会话及同步器令牌 CSRF |
| `plugins/auth` | `auth`、`auth-session`、`auth-sqlite`、`auth-postgres`、`auth-mysql` | `kxed::plugins::auth` | 可撤销认证记录、JWT、Argon2 密码升级、两步登录与 `SeaOrmAccounts` |
| `plugins/authz` | `authz` | `kxed::plugins::authz` | 按 guard 编译索引的多域 RBAC 路由与动作裁决 |
| `plugins/cache` | `cache`、`cache-redis` | `kxed::plugins::cache` | Moka 双维权重内存缓存、Redis 代次缓存与跨进程互斥锁 |
| `plugins/device-lease` | `device-lease` | `kxed::plugins::device_lease` | 基于 `Cache` CAS 与 Presence 断连通知的同账号单设备操作权租约 |

### 8.2 数据存储、检索、通知与外呼插件

| 目录 | facade feature | facade 模块 | 核心职责与主要实现 |
|---|---|---|---|
| `plugins/seaorm` | `seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite` 及 `seaorm-migration` 等扩展 | `kxed::plugins::seaorm`、`kxed::audit`、`kxed::tenant`、`kxed::lock_version` | 主从与具名连接池、重放事务、`Found<E>` 绑定、分页、Seeder 及审计/租户/乐观锁宏 |
| `plugins/redis` | `redis` 及 `redis-tls`、`redis-sentinel` 等传输特性 | `kxed::plugins::redis` | 有界 Fred 客户端池、响应超时换连与周期健康探测 |
| `plugins/search` | `search` 及 `search-elasticsearch` 等六种外部引擎特性 | `kxed::plugins::search` | 全文检索、分析查询与业务表 outbox 同步、重建及死信管理 |
| `plugins/object-store` | `object-store`（分片上传配 `multipart`） | `kxed::plugins::object_store` | S3 与本地目录存储、流式读写缓冲配额、Range 下载、签名 URL 与图片变体 |
| `plugins/notify` | `notify`（同开 `http-client` 时含 `HttpChannel`） | `kxed::plugins::notify` | 站内信、在线推送与自定义通道的事务 outbox relay 及死信重放 |
| `plugins/reliable-push` | `reliable-push`、`reliable-push-redis` | `kxed::plugins::reliable_push` | 为 `delivery = reliable` 订阅提供按主题递增序号与断线补发保留日志 |
| `plugins/http-client` | `http-client` | `kxed::plugins::http_client` | 同源重定向限制、公网目标 SSRF 拦截、在途回包预算与 `HttpFake` |

### 8.3 Procedure 传输与多端生成插件

| 目录 | facade feature | facade 模块 | 核心职责与主要实现 |
|---|---|---|---|
| `plugins/openapi` | `openapi` | `kxed::plugins::openapi` | utoipa OpenAPI 3.1 文档生成，自动合并 `Router::api` 与对外 Procedure REST/RPC 路由 |
| `plugins/rpc-grpc` | `rpc-grpc` | `kxed::plugins::rpc_grpc` | 从 `_describe` 动态构造 protobuf 描述符与 `.proto`，挂载 `POST /kxed.rpc.Kxed/{method}` |
| `plugins/rpc-mcp` | `rpc-mcp` | `kxed::plugins::rpc_mcp` | 在 `POST /mcp` 将对外 Procedure 暴露为 Streamable HTTP MCP `tools/list` 与 `tools/call` |
| `plugins/rpc-ts` | `rpc-ts` | `kxed::plugins::rpc_ts` | 登记 `rpc ts` 命令生成零依赖 `kxed-rpc.ts`，`client/` 提供浏览器与 Tauri 运行时 |
| `plugins/rpc-java` | `rpc-java` | `kxed::plugins::rpc_java` | 登记 `rpc java` 命令，生成基于 JDK 21 `HttpClient` 与 `Record` 的单文件客户端 |
| `plugins/rpc-php` | `rpc-php` | `kxed::plugins::rpc_php` | 登记 `rpc php` 命令，生成基于 PHP 8.2 与 PSR-18 的单文件客户端 |

### 8.4 多语言、模板、诊断与 Livecell 插件

| 目录 | facade feature | facade 模块 | 核心职责与主要实现 |
|---|---|---|---|
| `plugins/i18n` | `i18n` | `kxed::plugins::i18n` | 统一 `i18n.*` 语言配置与 `RequestLanguage` 提取器，底层复用 `kxed-i18n` Fluent 目录 |
| `plugins/templates` | `templates`、`templates-autoreload` | `kxed::plugins::templates` | MiniJinja HTML/XML 自动转义模板渲染与开发态后台指纹热重载 |
| `plugins/features` | `features` | `kxed::plugins::features` | blake3 稳定分桶放量、`kxed_features` 覆盖表刷新、`require_feature` 层与命令 |
| `plugins/settings` | `settings`（同开 `livecell-fly` 时含 `SettingsPage`） | `kxed::plugins::settings` | `#[derive(SettingsGroup)]` 版本化运行期设置表、自动刷新与 Fly 配置界面 |
| `plugins/ip` | `ip`、`ip-update` | `kxed::plugins::ip` | 本地 MaxMind MMDB 地理与 ASN 查询、`require_country` 守卫及校验热更新 |
| `plugins/inspect` | `inspect` | `kxed::plugins::inspect` | 采集请求耗时、WARN 日志与参数脱敏 SQL 形状，经运维端口暴露 `/inspect/requests` 与开发态 MCP `/inspect/mcp` |
| `plugins/draw` | `draw` | `kxed::plugins::draw` | 纯算法工具包：拒绝采样均匀随机数、Fisher-Yates 洗牌与 blake3 承诺揭示见证 |
| `plugins/livecell/engine` | `livecell` | `kxed::plugins::livecell` | 组件运行时 `kxed-livecell`：生命周期、类型化 HTML、wire 协议、测试驱动 `LiveTest`/`LiveBrowser` |
| `plugins/livecell/sdui` | `livecell-sdui` | `kxed::plugins::livecell::sdui` | 通用组件库 `kxed-livecell-sdui`：表单、校验、表格、详情、仪表盘、通知与导航布局 |
| `plugins/livecell/fly` | `livecell-fly`、`livecell-fly-seaorm` | `kxed::plugins::livecell::fly` | 多租户后台层 `kxed-livecell-fly`：Panel、Resource CRUD、内置成员/用户/队列/死信/请求页与 SeaORM 服务 |
| `plugins/livecell/plugin` | `livecell` 及上述子特性、`livecell-object-store` | `kxed::plugins::livecell` | 宿主适配器 `kxed-plugin-livecell`：`/_livecell` 挂载、跨节点转发重挂、`FlyAccountPlugin` 与上传桥接 |

应用既可通过 facade 特性统一引入，也可直接组合独立包（见 [README 快速开始](../README.md#快速开始)）：

```toml
[dependencies]
kxed = { version = "0.0.1-alpha", features = ["auth", "authz", "seaorm-postgres"] }
```

```toml
[dependencies]
kxed-core = "0.0.1-alpha"
kxed-task = "0.0.1-alpha"
kxed-plugin-auth = "0.0.1-alpha"
kxed-plugin-authz = "0.0.1-alpha"
kxed-plugin-seaorm = { version = "0.0.1-alpha", features = ["postgres"] }
```

### 两套账户表对照

因 `kxed-livecell-fly` 不依赖 `kxed-core` 与 `kxed-plugin-auth`，`AuthPlugin::with_accounts()`（`plugins/auth/src/accounts/`）与 Fly `SeaOrmAccountService`（`plugins/livecell/fly/src/seaorm/account/`）在最短密码长度（12 字符）、RFC 6238 TOTP 步长与窗口、Argon2id 参数升级写回、以及用户名 NFKC 小写规整与禁字清单上保持双向同步，修改任一侧必须在同一提交同步另一侧：

| 合同维度 | auth `with_accounts()` | Fly `SeaOrmAccountService` | 差异原因与同步约束 |
|---|---|---|---|
| 句柄获取入口 | `ctx.accounts()?` 返回 `SeaOrmAccounts` | `ctx.fly_accounts()?` 取 `FlyAccounts`（管理写取 `.admin_of(&viewer)` 或 `.admin()?`），JSON 两步登录用 `ctx.fly_two_factor()?` | 两端统一走 `ctx` 访问器，业务代码不直接调 `require_state` |
| 核心管理方法名 | 按 ID：`find_by_id`、`find_by_username`、`list_users`、`set_disabled`、`set_password`、`reset_totp`、`delete_user[_within]`、`rekey_totp`；当前户：`current`、`change_password`、`confirm_password`、`delete_current[_within]` | 同名按 ID 管理方法，另增 `find_user_id`、`require_user_id`、`list_users_by_prefix` 及租户成员管理方法；当前户确认密码在 `AccountService::confirm_password` | 同类操作方法同名同参；auth 缺记录回 `Option`/`bool`，Fly 管理面走 `AccountError` |
| 自助注册入口 | `register(username, password)` 仅建户并返回 `AuthPrincipal` | `FlyAccounts::register` 先扣来源限流配额、建户并写入 cookie 登录态 | Fly 服务现成注册页需内置限流与建会话；auth 交由业务 handler 选择签发方式 |
| 登录返回类型 | `LoginStep::{Authenticated(AuthPrincipal), Challenge(String)}` 与 `TotpRekey` | `FlyTwoFactor::login` 多收 `tenant` 并返回同形 `LoginStep`；页面登录返回 `AccountLogin` | Fly 具备多租户维度；平行类型字段保持一一对应，见 [GLOSSARY](GLOSSARY.md#平行类型) |
| 用户名规整与禁字 | NFKC、转小写、去首尾空白；拒绝控制字符、双向控制符与不可见码位 | 用户名、显示名、租户 ID/名称与角色均执行同一规整与禁字校验 | 两侧单测共同对齐 `plugins/livecell/fly/src/account/invisible.txt` |
| 登录失败限流 | 查库前扣 `SecurityPlugin` 的 `RateLimiter` 三维配额 | 写入数据库 `fly_login_limits` 表统计三维配额（窗口 300s） | Fly 不依赖 `kxed-core` 与 Security，计数落在自有业务表 |
| 外键冲突与跨库保护 | 删除被引用的账户回 409 `account_referenced`；跨库事务回 500 `account_transaction_database_mismatch` | 返回对应 `AccountError` 并映射为完全相同的 HTTP 状态码与错误码 | 库身份比对 SQL 共同对齐 `crates/core/src/handler/error/database/table_identity.txt` |
| 目标账户不存在 | 按 ID 查询或修改返回 `Ok(None)` 或 `Ok(false)`，不中断调用方事务 | `AccountAdmin` 返回 `NotFound`，`FlyAdmin` 映射为 404（非成员回 404 `fly_member_not_found`） | trait 错误模型差异；两侧 CLI 命令均在确认提示前统一以 404 退出 |
| 删户撤销会话 | `delete_current` 与 `delete_user` 方法内自动按 `RevokeScope::All` 撤销（`_within` 变体除外） | `delete_user` 仅删业务行，由宿主 `fly user delete` 命令提交后调用撤销 | Fly 层不依赖 auth 插件，会话撤销由宿主适配器执行 |
| CLI 参数与确认目标 | 支持 `--id <ID>`，破坏性命令确认提示输出清理控制字符后的 `user <id> "<username>"` | 完全相同，共用 `kxed_core::username_or_id_command!` 声明 | 无差异 |
| TOTP 迁入与密钥重加密 | 迁入在迁移或 Seeder 中调 `TotpAccounts::enable_totp`；重加密用 `auth totp rekey` | 提供 `fly totp import` 与 `fly totp rekey`（额外支持 `fly.accounts.totp_key`） | Fly 支持独立配置 TOTP 专有加密密钥 |
| 建表迁移与锁超时 | 启动期自动建表，PostgreSQL 设 5s `lock_timeout` 加 advisory lock，MySQL/TiDB 设 5s `lock_wait_timeout` 加 `GET_LOCK` | 并入应用 `Migrator`，由 SeaORM 迁移锁统一串行 | 适配独立使用与随业务表统一迁移两种接入习惯 |
| 错误码命名 | 共用 `username_taken`、`password_too_short`、`account_referenced`、`invalid_login_challenge`、`invalid_two_factor` 等基础码 | 共用全部同名基础码；多租户与角色专属错误带 `fly_` 前缀（如 `fly_invalid_name`、`fly_account_denied`） | 相同语义错误码完全一致，仅 Fly 独有领域带 `fly_` 前缀 |

## 9. Examples、benchmark 与部署示例

| 目录 | 编写边界与角色定位 |
|---|---|
| `examples/` | 全部以普通外部消费者身份编写，严禁调用 crate 私有符号，各自覆盖明确的协议、能力或插件组合（清单见第 2 节目录树） |
| `benchmark/` | 直接编译测试当前工作区产品代码（入口位于 `benchmark/src/bin/<target>/main.rs`），在 N=1 与 N>1 下共用同一套公开 API 测量吞吐、延迟、内存与停机，不设第二套运行时 |
| `deploy/` | 基于同一个 `kxed-example-full-backend` 镜像提供 Compose、EC2 systemd、Kubernetes、Prometheus 告警与 Dockerfile 模板，按配置裁剪角色；仅 `deploy/cloudflare/` 单独打包官网与演示站 |

## 10. 测试所有权

行为正确性由对应层级的自动化测试证明，严禁读取 `.rs` 源码文本推断实现存在（故障注入场景判据归属 [可靠性场景](RELIABILITY.md)）：

| 验证层级与范围 | 必须证明的核心合同 | 运行入口 |
|---|---|---|
| 包内单测与集成测试 | 注册表校验、状态机转换、有界容量拒绝、错误码与资源自动释放 | `cargo xtask gate --only test` |
| `kxed-core` 与插件夹具 | 插件拓扑排序、激活屏障、启动失败逆序回滚、受管任务排空与流水线封存 | `cargo xtask gate --only test` |
| Task 全模式与竞态 | 三种模式、四种触发器、Cron 时区与重叠策略、子图流控、租约栅栏、幂等键与字节记账 | `cargo xtask gate --only test`、真实库轮次 |
| Fabric 与 Resident 协议 | 多数派 quorum、接管握手、Noise 篡改拒绝、Presence 反熵收敛与 wire 往返 | `cargo xtask gate --only test` |
| 零环境单进程全表面 | 默认装配下的全协议往返、Task/Event/Presence/Resident 协作与 SIGTERM 干净退出（见 [`tests/runtime/README.md`](../tests/runtime/README.md)） | `cargo xtask default-process-smoke` |
| Livecell 与 Task 多进程冒烟 | 跨进程页面归址代理、共享上传、SIGKILL 快照重挂；共享库跨进程控制、故障接管与 Cron 延续 | `cargo xtask livecell-cluster-smoke`、`task-cluster-smoke` |
| 底座终局故障自停机 | 注入 Fabric 内部任务异常后，进程无需外部信号即走停机路径并以非零码退出 | `cargo xtask fabric-failure-smoke` |
| Event 多进程扇出与隔离 | 单/多发布者完整序号、慢订阅者背压隔离、panic 恢复、崩溃无重放与停机排空 | `kxed-event-orchestrator` |
| 发布包外部消费者 | 打包 `.crate` 后在仓库外独立解析编译默认 facade、直接内核/插件组合与重命名宏展开 | `cargo xtask package` |
| Livecell 浏览器构建与端到端 | `runtime.js` 产物逐字节可复现；亮暗主题与移动端无脚本错误、无 CSP 违规、通过 WCAG 2.1 AA 且满足体积与 morph 预算 | `browser-check`、`browser-bundle`、`browser-regression` |
| Release 性能与饱和门禁 | 固定负载下的吞吐、尾延迟、超限 60s 内存零泄漏与多节点扩展比（见 [BENCH](../benchmark/docs/BENCH.md)） | `cargo xtask perf-smoke`、各 benchmark 二进制 |
| 部署清单静态与运行时校验 | Compose、EC2、Kustomize 渲染、运维端口隔离、PSK 引用与 quorum 滚动不变量 | `deploy/compose/validate.sh`、`tests/deploy/static.sh`、`k8s-runtime` |

## 11. 文件形状与发布门禁

`cargo xtask code-shape` 机械审计代码物理形状，公开 crate（未标 `publish = false`）另须具备指向 `docs/README.md` 的 `documentation` 元数据、独立 README、零警告 rustdoc 及 `cargo xtask package` 验证：

- **模块布局**：有子模块时用 `<module>/mod.rs`，单文件用 `<module>.rs`，禁止同名文件与目录并存，禁止用 `#[path]` 篡改模块名（仅允许测试目标间共享同名测试模块）。
- **行数与注释上限**：每个代码或配置文件最多 350 个物理行，连续注释块最多 3 行（rustdoc 内 fenced 代码块除外）；超限按语义职责拆分模块，禁止数字编号分片。
- **注释语言**：代码注释与 rustdoc 使用简体中文，只解释代码无法自明的设计原因与边界约束。

本文 `text layout` 代码块由 `cargo xtask docs-check` 实时比对（普通 `text` 块不比对）：

| 书写要素 | 核对规则 |
|---|---|
| 块根路径 | 首行若为顶格且以 `/` 结尾的无说明路径，则作为本块根目录；否则相对仓库根目录解析 |
| 层级缩进 | 每深入一级固定缩进 2 个空格，允许写 `src/bin/` 这类多段相对路径 |
| 存在性与类型 | 所有条目必须受 Git 跟踪；以 `/` 结尾的必须是目录，其余必须是文件 |
| 子目录完整性 | 只要列出了某目录下的任一子项，就必须列全该目录的全部非隐藏直接子目录 |
| Rust 源文件完整性 | 只要列出了某目录下的任一 `.rs` 文件，就必须列全该目录直接包含的全部 `.rs` 文件 |

## 12. 教程的归属模块

每篇上手教程对应一个主责模块，合同细则留在主参考文档，教程只维护可独立编译运行的代码与验证步骤（阅读顺序与 `examples/site/config/nav.toml` 及 `docs/guide/README.md` 同步）：

| 教程分篇 | 主责模块 | 对应合同文档 |
|---|---|---|
| 01 第一个应用 | 仓库根 | [仓库 README](../README.md) |
| 02 HTTP 路由、21 路由进阶、22 响应进阶、25 快照测试 | `kxed` facade HTTP 层 | [SPEC 第 5 节](SPEC.md#5-http-和-websocket) |
| 03 WebSocket | `kxed` facade 与 `kxed-presence` | [SPEC 第 5.2 节](SPEC.md#52-websocket)、[Presence](../capabilities/presence/docs/PRESENCE.md) |
| 04 后台任务、05 Cron | `kxed-task` | [Task](../capabilities/task/docs/TASK.md) |
| 06 Resident | `kxed-resident` | [Resident](../capabilities/resident/docs/RESIDENT.md) |
| 07 Event 订阅 | `kxed-event` | [Event](../capabilities/event/docs/EVENT.md) |
| 08 配置、10 跑多进程、15 TLS | `kxed` facade | [配置参考](CONFIGURATION.md)、[扩容指南](SCALING.md) |
| 09 运维命令 | `kxed` facade 命令层 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| 11 Result dispatch | `kxed-fabric` 与 `kxed` facade | [运行模型](MODEL.md) |
| 12 Search、20 迁移与演示数据 | `kxed-plugin-search`、`kxed-plugin-seaorm` | [检索与分析](../plugins/search/README.md)、[SeaORM](../plugins/seaorm/README.md) |
| 13 认证 | `kxed-plugin-auth`、`kxed-plugin-authz` | [认证](../plugins/auth/docs/AUTH.md) |
| 14 HTTP 扩展 | `kxed` facade 与模板、多语言、缓存、对象存储插件 | [官方插件总表](../plugins/README.md) |
| 16 关系数据库、19 JSON API | `kxed-plugin-seaorm`、`kxed-plugin-openapi` | [SeaORM](../plugins/seaorm/README.md)、[OpenAPI](../plugins/openapi/README.md) |
| 17 通知 | `kxed-plugin-notify` | [通知](../plugins/notify/README.md) |
| 18 签名 URL 与 webhook | `kxed-plugin-security` | [安全说明](../SECURITY.md) |
| 23 procedure、24 procedure 的流 | `kxed-procedure` | [Procedure 参考](PROCEDURE.md)、[SPEC 第 4 节](SPEC.md#4-入站执行模型) |
