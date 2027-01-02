# 术语表

[参考手册](README.md)

[常用术语](#常用术语) · [后端](#后端能力) · [失败分类](#失败分类) · [界面](#livecellsdui-与-fly) · [运维](#部署与运维) · [内部机制](#框架内部机制) · [同名类型](#平行类型) · [多义词](#多义词)

## 常用术语

| 术语 | 含义 | 参考 |
| --- | --- | --- |
| binary | 项目编译出的单个可执行文件；单机与多节点集群跑同一个文件，只改配置不改代码 | [运行模型](../concepts/README.md) |
| Cron | 按时间表自动触发的后台任务，多节点部署时同一时刻全集群只会触发一次 | [定时任务教程](../guide/11-cron.md) |
| degraded | 在线节点不足多数派（quorum）时的保护状态，期间 Resident 调用返回 503，防止脑裂双主 | [RESIDENT 第 5.3 节](../../crates/runtime/docs/RESIDENT.md#53-租约与-degraded) |
| Event | 用 `ctx.emit` 发布的业务事件，支持本机执行、全节点广播和持久化至少执行一次三种订阅 | [事件教程](../guide/12-events.md) |
| expected_nodes | 配置项 `fabric.placement.expected_nodes`，声明集群预期节点总数，用于自动算出多数派门槛 | [配置参考](CONFIGURATION.md) |
| Fabric | 多节点之间的内部加密通信层，自动负责节点发现、请求转发与选主，业务代码无需直接调用 | [Fabric](../../crates/runtime/docs/FABRIC.md) |
| fence | Resident 每次激活拿到的单调递增序号，写数据库时带上它可挡住旧主节点迟到的脏写 | [RESIDENT 第 3.2 节](../../crates/runtime/docs/RESIDENT.md#32-fence-的单调性) |
| gossip | 节点之间周期性交换存活心跳的协议，让每台机器实时知道集群里有哪些节点在线 | [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| HRW | 一致性哈希选主算法：所有节点对同一业务 ID 独立算分，最高分节点即为唯一负责人，无需中心选主 | [RESIDENT 第 5.1 节](../../crates/runtime/docs/RESIDENT.md#51-候选集与-hrw) |
| membership | 当前集群在线节点的集合，由 gossip 心跳自动维护 | [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| mesh | 在线节点之间两两建立的加密 TCP 连接网格，跨节点转发请求和推送消息都走它（另见跨应用互联插件 `MeshPlugin`，区别见[多义词](#mesh)） | [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| owner | 当前负责某个 Resident（如聊天室 `lobby`）的那台节点；请求打到其他节点时框架自动转发给它 | [多实例集群](../guide/16-cluster.md) |
| Plugin | 具备标准启动与优雅停机生命周期的功能模块，数据库、认证、缓存等官方能力均以插件接入 | [Plugin 指南](../../crates/core/docs/PLUGIN.md) |
| PSK | 配置项 `fabric.psk`，集群节点间加密通信共用的预共享密钥（至少 32 字节，跨机器部署必填） | [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| quorum | 集群选主生效所需的最少在线节点数（默认 `expected_nodes / 2 + 1`），不足时拒绝分配新负责人 | [多实例集群](../guide/16-cluster.md) |
| Resident | 按业务 ID（如房间号）寻址的内存有状态对象，全集群同时只有一个实例，消息串行处理免加锁 | [有状态房间教程](../guide/14-residents.md) |
| seeds | 配置项 `fabric.seeds`，填入几个已知节点的 gossip 地址即可让新节点连入集群（另支持 `multicast` 与 `storage` 自动发现） | [多实例集群](../guide/16-cluster.md) |
| Task | 丢到后台异步执行的函数，支持失败自动重试；接入共享数据库或 Redis 后进程重启也不丢任务 | [后台任务教程](../guide/10-tasks.md) |
| topic | WebSocket 连接订阅的频道名，调用 `broadcast` 即可向全集群订阅了该频道的所有连接群发消息 | [WebSocket 教程](../guide/24-websocket.md) |
| Uid | 业务自定义的用户唯一标识，WebSocket 绑定后调用 `push` 即可跨节点向该用户的所有设备推消息 | [WebSocket 教程](../guide/24-websocket.md) |
| 持久模式 | 为后台任务配置了 SQL 数据库或 Redis 存储，节点崩溃后未跑完的任务由其他节点自动接手 | [Task 存储协议](../../crates/runtime/docs/TASK-STORAGE.md) |
| 接管 | 原负责节点宕机失联后，另一台存活节点自动接任新 owner 并从数据库恢复状态继续服务 | [RESIDENT 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控) |
| 死信 | 重试次数耗尽或遇到不可恢复错误而停下的后台任务，供运维用 `task dead` 命令排查和重放 | [运维命令教程](../guide/04-commands.md) |

## 应用开发

### 后端能力

- [应用装配与命令](#应用装配与命令) · [HTTP 路由与请求](#http-路由与请求) · [Procedure 与协议接入](#procedure-与协议接入) · [出站请求与 Webhook](#出站请求与-webhook)
- [登录会话与凭据](#登录会话与凭据) · [租户授权与审计](#租户授权与审计) · [数据库与迁移](#数据库与迁移) · [检索与数据处理](#检索与数据处理)
- [缓存与存储](#缓存与存储) · [任务与定时调度](#任务与定时调度) · [事件与在线连接](#事件与在线连接) · [跨进程调用与一致性](#跨进程调用与一致性)
- [设备识别与客户端交付](#设备识别与客户端交付) · [邮件与通知](#邮件与通知) · [国际化与通用工具](#国际化与通用工具) · [测试与错误处理](#测试与错误处理)

#### 应用装配与命令

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| App | 应用组装总入口：`App::new()` 链式挂载路由、后台任务、事件、Resident 与插件，最后调 `.run().await` 启动服务或执行 CLI 命令 | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| App::health_check | 注册外部依赖就绪探测闭包：定期检查下游服务，连续失败达阈值后将 `/readyz` 置为 503 让网关摘除流量，恢复成功一次即自动重新接流 | [配置教程的就绪检查](../guide/03-config.md#就绪检查) |
| App::provide、require_state | 注入与读取自定义全局业务单例：`App::new().provide(client)` 放入依赖，业务代码里用 `ctx.require_state::<T>()?`（或返回 `Option` 的 `ctx.state::<T>()`）取出 | [SPEC 第 5.1 节](SPEC.md#51-http) |
| AppCtx | 贯穿所有业务代码的统一上下文：读取配置与全局状态、提交 Task、发布 Event 及获取各插件句柄；`TaskCtx`、`ResidentCtx` 均实现 `AsRef<AppCtx>` 并共享 `AppCtxAccess` 方法（不用 `Deref` 以明确区分有无 HTTP 请求） | [SPEC 第 5.1 节](SPEC.md#51-http) |
| AppCtxAccess、AppCtxCrypto、AppCtxEvent、AppCtxPresence、AppCtxPush、AppCtxProcedures、AppCtxPublish、AppCtxResidents、AppCtxTasks | `kxed::prelude::*` 引入的上下文扩展，提供权限、加密、事件、推送、接口、常驻对象和任务操作 | [命名规范](../maintainers/NAMING.md#4-ctx-访问器与扩展-trait) |
| AppCtxHttp、AppCtxI18n、AppCtxLivecell、AppCtxNotify、AppCtxFeatures、AppCtxSettings、AppCtxTemplates | `prelude` 按已开启的功能引入 HTTP 客户端、翻译、页面、通知、功能开关、设置和模板扩展 | [上下文扩展](../../crates/kxed/src/prelude.rs) |
| ArgSpec、ArgKind、ParsedArgs、ParseArg、Validate、ArgError、EchoOff | 解析自定义运维命令（`#[derive(Command)]`）的参数。宏生成 `ArgSpec`（`ArgKind` 分 `Positional`、`Value`、`Flag`），参数经基于 `FromStr` 的 `Validate` / `ParseArg` 解析后存入 `ParsedArgs`，出错返回 `ArgError` 并退出 64。`EchoOff` 在输密码时隐藏终端回显 | [命令教程](../guide/04-commands.md) |
| BackgroundDrain、BackgroundBatchGuard、BatchLoop、BatchLoopOptions、BatchLoopSchedule、BatchLoopControl、BatchLoopCtx、IntoBatchLoopControl、HeartbeatLoop、HeartbeatOutcome | 供 `spawn_worker` / `spawn_batch_worker` 后台循环使用。`BackgroundDrain`（`BackgroundBatchGuard`）响应 `/drain/tasks` 的暂停、恢复与停机。`BatchLoop`（`BatchLoopOptions`、`BatchLoopSchedule`、`BatchLoopControl`、`BatchLoopCtx`）等全部插件激活后按固定延时或定频 `Skip` 跑批，响应 `PluginStopToken` 与 `BackgroundDrain`，等待期不计 `in_flight`；`HeartbeatLoop` 输出带 `service`（默认取 `app.slug`）的结构化心跳日志 | [运维端口](SPEC.md) |
| begin_drain、drain | 优雅停机的两阶段钩子：先调所有插件的 `begin_drain` 停止接收新请求，等全部返回后再按逆依赖顺序调 `drain` 等待在途工作跑完 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| capability 标记（AuthCapability 等） | 插件之间声明依赖关系的零大小类型标记（实现 `PluginCapability`）：包含 `AuthCapability`、`CacheCapability`、`DatabaseCapability`、`EventCapability`、`HttpClientCapability`、`I18nCapability`、`NotifyCapability`、`ObjectStoreCapability`、`RedisCapability`、`ResidentCapability`、`SearchCapability`、`SecurityCapability`、`SessionCapability`、`TemplatesCapability` | [PLUGIN 第 7 节](../../crates/core/docs/PLUGIN.md#7-声明依赖) |
| CleanupBarrier、PluginRegistry | 插件装配与停机屏障：`PluginRegistry` 收集待启动的 `Plugin` 交给 `PluginManager`；`CleanupBarrier`（`None`、`Drain`、`Shutdown`）声明该插件在停机哪一步充当等待屏障 | [PLUGIN 第 4 节](../../crates/core/docs/PLUGIN.md#4-lifecycle-与-rollback) |
| Command、#[command] | 编写自定义 CLI 运维子命令：给参数结构体加 `#[derive(Command)]` 与 `#[command(name = "..")]` 并实现 `Command::run` 返回 `Output`（字段经 `CommandArg` 解析，表格输出用 `IntoRow` 与 `Cell`） | [运维命令教程](../guide/04-commands.md#写一条命令) |
| CommandRegistration、CommandGroup、CommandTier、CommandExit | CLI 子命令底层注册结构：宏自动提交 `CommandRegistration`（分离线档 `CommandTier::Offline` 与启动插件档 `Boot`），`command_group!` 定义命令分组说明 `CommandGroup`，退出码归类为 `CommandExit` | [PLUGIN 第 13 节](../../crates/core/docs/PLUGIN.md#13-贡献运维命令) |
| ConfigSection、ConfigLoader | 结构体加 `#[derive(Deserialize, ConfigSection)]` 即成为强类型配置段，并自动注册预检 `SectionCheck`，敏感字段用 `Secret<T>` 或 `SecretString`。`ConfigLoader` 按优先级加载文件与环境变量，生成只读 `ConfigRepository`。来源记于 `ConfigSources` / `EnvironmentOrigin`，报错为 `ConfigError` | [配置教程](../guide/03-config.md#定义配置结构体)、[配置预检](CONFIGURATION.md#配置预检) |
| credentials、KXED_CREDENTIALS_KEY | 随代码入库的加密配置文件机制：用环境变量 `KXED_CREDENTIALS_KEY`（或 `ConfigLoader::credentials_key`）解密 `config/credentials/<env>.toml.enc`，失败报 `ConfigError::Credentials`；用 `credentials show` / `update` 查看和更新 | [加密配置文件](CONFIGURATION.md#加密配置文件) |
| facade | 指顶层入口包 `kxed` crate：把核心运行时、四大能力与官方插件组装在一起并统一导出常用 API，让业务项目只需引一个包 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| HealthGate、HealthVerdict、PluginHealth、PluginReadiness、PluginStatus、PluginActivation | 插件健康状态与启动屏障组件：`HealthGate` 对健康探测做连续失败去抖并给出 `HealthVerdict`（`Ready` / `NotReady`），汇总为 `PluginHealth`、`PluginReadiness` 与 `PluginStatus`；所有插件就绪后，`PluginActivation` 才放开外部流量 | [PLUGIN 第 10 节](../../crates/core/docs/PLUGIN.md#10-health-与-readiness) |
| HttpStage、PublicHttpGraphs、SealedHttpPipeline | 插件向 HTTP 请求链路挂载中间件的七个固定顺序阶段 `HttpStage`（`ErrorPages` -> `Security` -> `RequestScope` -> `Session` -> `Authentication` -> `Authorization` -> `ApplicationHooks`），插件通过 `PublicHttpGraphs` 读取并在启动时封存为 `SealedHttpPipeline` | [PLUGIN 第 5 节](../../crates/core/docs/PLUGIN.md#5-注册-http-路由) |
| #[kxed::main] | 标注在 `async fn main() -> kxed::Result<()>` 上的应用主入口宏，自动初始化多线程 Tokio 运行时并接管服务启动与 CLI 子命令分发 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| LifecyclePhase、PluginLifecycle、Published | 插件运行期状态追踪：`LifecyclePhase` 枚举记录 `Plugin` 当前处于 `Registering`、`Building`、`Built`、`Starting`、`Ready`、`Draining`、`Stopping`、`Stopped` 或 `Failed`（快照为 `PluginLifecycle`）；`Published` 存放插件声明期公开的静态元数据 | [PLUGIN 第 4 节](../../crates/core/docs/PLUGIN.md#4-lifecycle-与-rollback) |
| Maintenance（维护模式） | 停服维护开关：运行 `./app down` 开启后所有业务请求返回 503 `maintenance`（运维探针与后台任务照跑），`./app up` 恢复；底层由 `TaskService` 同步 `MaintenanceSnapshot`（`Unloaded` / `Loaded`，参数错返 `MaintenanceError`） | [维护模式](MAINTENANCE-MODE.md) |
| Plugin | 自定义扩展插件的核心 trait：按顺序经历 `declare`、`build`（收 `PluginBuild`）、`start` / `ready`（收 `PluginRun`）与 `begin_drain` / `drain` / `shutdown`（收 `PluginStop`）完整生命周期 | [PLUGIN 第 3 节](../../crates/core/docs/PLUGIN.md#3-plugin-trait-的完整表面) |
| CapturedLogs | 测试里捕获当前线程的 tracing 事件并按消息子串取字段，用来断言慢 poll、限流与仪表盘告警日志的内容 | [PLUGIN 第 11 节](../../crates/core/docs/PLUGIN.md#11-用-pluginharness-测试) |
| PluginHarnessError、RunningPluginHarness | 独立单元测试自定义插件的工具：用 `PluginHarness` 单独拉起待测插件得到 `RunningPluginHarness`，无需启动完整 HTTP 服务器（启动失败返 `PluginHarnessError`） | [PLUGIN 第 11 节](../../crates/core/docs/PLUGIN.md#11-用-pluginharness-测试) |
| PluginId、PluginPhase、PluginResult、PluginCapabilityId、CapabilityHint | `PluginId` 与 `PluginCapabilityId` 标识插件及能力。缺少能力时，`PluginError::MissingCapability` 用 `CapabilityHint` 提示该装的插件与 Cargo feature。生命周期钩子统一返回 `PluginResult<T>`，失败时 `PluginError` 附带出错阶段 `PluginPhase`（`Register`、`Build`、`Start`、`Ready`、`BeginDrain`、`Drain`、`Shutdown`） | [PLUGIN 第 3 节](../../crates/core/docs/PLUGIN.md#3-plugin-trait-的完整表面) |
| PluginTasks、PluginBlockingTask、PluginDetachable、PluginTaskAborted、PluginStopToken、PluginStopSignal | 托管插件内部的后台任务：通过 `PluginTasks` 派生异步任务、同步阻塞任务 `PluginBlockingTask` 与防中途取消任务 `PluginDetachable`。它们监听 `PluginStopToken`（测试用 `PluginStopSignal`），服务停机时框架等它们排空，超时返回 `PluginTaskAborted` | [PLUGIN 第 9 节](../../crates/core/docs/PLUGIN.md#9-managed-task) |
| RouteInfo、RouteKind、StatFn、StatSections | 插件向 `./app routes` 命令与运维 `/stat` 端点汇报信息的结构：`Plugin::routes` 返回带 `RouteKind`（`Http`、`Ws`、`Mount`、`Grpc`、`Management`）与 `long_lived` 长连接标记的 `RouteInfo`；`StatSections` 收集各插件的无阻塞统计函数 `StatFn` | [PLUGIN 第 13 节](../../crates/core/docs/PLUGIN.md#13-贡献运维命令) |
| ServiceUnit、ServiceUnitExtras | `kxed-cli-ops` 统一 systemd 单元渲染器：`ServiceUnit::render` 输出默认硬化单机单元，`render_with_extras` 配合 `ServiceUnitExtras` 支持多 `EnvironmentFile`、`LoadCredentialEncrypted`、`ConditionPathExists` 与 `%i` 槽位模板 | [部署指南](../../deploy/README.md) |
| 第三方再导出 | 框架原样导出的常用生态基础类型：`StatusCode`、`Bytes`、出站 HTTP `Method`、SeaORM `DatabaseConnection`、会话 `SessionStore` 与 `Expiry`、对象存储 `ObjectPath`（上游 `Path`）、Redis `RedisPool`（上游 `Pool`）及 JSON `Value` | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |

#### HTTP 路由与请求

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AddrFile、Exit、PluginSet、Supervised | 应用启动辅助类型：`AddrFile` 读回随机绑定的实际端口文件；`Exit` 携带 CLI 非零退出码；`PluginSet` 支持 `App::plugins_with` 一次返回多个插件元组；`Supervised` 供自定义前置流程接管退出信号 | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| after_response | 响应写完后执行的收尾闭包：`ctx.after_response(\|ctx\| async move { .. })?` 在 HTTP 非 5xx 响应发出后本机串行执行（进程崩溃不恢复，关键任务请用 Task） | [HTTP 进阶教程](../guide/19-http-advanced.md) |
| AppCtxSite、ErrorPageMeta、HeadTagError、IfNoneMatch | 多站点与 HTTP 响应元信息的辅助类型：`AppCtxSite` 读取当前站点策略，`ErrorPageMeta` 描述错误页上下文，`HeadTagError` 表示页面 `<head>` 标签校验错误，`IfNoneMatch` 解析请求条件头以支持 304 协商 | [HTTP 参考](HTTP.md) |
| AssetManifest、asset_url | 静态资源 `blake3` 8 位十六进制内容指纹表：由 `static-files` 启动扫描注入 `AppState`，模板内建 `asset_url(path)` 自动拼接 `?h=<8hex>`，命中时下发一年 `immutable` 缓存头 | [HTTP 参考](HTTP.md) |
| ClientIp | 提取真实客户端 IP 的 handler 参数（或调 `ctx.client_ip()` 得 `Option<IpAddr>`），自动按 `security.trusted_proxy` 规则剥除可信代理还原用户真实地址 | [客户端 IP](../guide/25-tls-grpc.md#客户端-ip) |
| CookieLayer、CookieService、SameSite | 框架内置的 HTTP Cookie 解析与下发中间件（`CookieLayer` / `CookieService`），支持配置 `SameSite` 同站策略并与 `Cookies` 参数配合读写 | [加密与签名](CRYPTO.md) |
| Cookies、ScopedCookies | HTTP handler 读写浏览器 Cookie 的提取器参数，支持明文 `add`、防篡改签名 `add_signed` 与加密 `add_private`；调用 `cookies.scoped()` 返回 `ScopedCookies`，自动为读写拼接 `app.slug`/`app.name` 前缀并保持 `__Host-`/`__Secure-` 置顶 | [加密与签名](CRYPTO.md) |
| Etagged | 自动计算哈希缓存头的 JSON 响应包装器：返回 `Etagged<T>`（用法同 `Json<T>`）会自动附加弱 `ETag`，客户端带 `If-None-Match` 命中时直接回 304 省流量 | [HTTP 进阶教程](../guide/19-http-advanced.md) |
| ExtraHttpListeners、HttpListenerBindPolicy、HttpListenerService、RegisteredHttpListener | 独立 HTTP 监听的注册表、启用策略、服务和已登记项 | [独立 HTTP 监听](HTTP.md#独立-http-监听) |
| FormPart、FilePart、MultipartError | `Multipart` 文件表单流式提取器与解析错误（`MultipartError`）：逐项读出文本 `FormPart::Text` 或文件流 `FormPart::File(FilePart)`，配合 `FileRule` 校验大小类型并通过 `FilePartStore::store` 直传对象存储得到 `StoredFile` | [表单上传](UPLOADS.md) |
| HostCaptures | 提取 `Router::host_pattern` 泛域名模板命名的主机标签参数集合 | [SPEC HTTP 导出](SPEC.md) |
| idempotency key | 防客户端网络超时重复提交的幂等键：HTTP 接口用 `IdempotencyKeyHeader` 读取 `Idempotency-Key` 请求头传给 Task，有效期内同键同参数重发直接复用原任务，同键换参数报 `IdempotencyConflict` | [幂等键请求头](HTTP.md#幂等键请求头) |
| Identity | 当前请求通过认证后的用户身份（含所属 `Guard`、用户 ID、租户与元数据；强类型提取用 `Authenticated<G>`）：handler 调 `ctx.require_identity().await?` 获取，传给后台任务时转为 `TaskIdentity`（自定义中间件重复写入 `RequestContext` 返 `IdentitySetError`） | [HTTP 参考](HTTP.md#上下文的方法) |
| Json、Query、Form、Path | 改进版请求参数提取器：用法与 axum 同名提取器完全一致（支持 `Option<Path<T>>` 与 `Valid<..>`），但解析失败时统一返回结构化 JSON `AppErr` 而非纯文本报错 | [HTTP 参考](HTTP.md#路由与错误写法) |
| layer（中间件） | 通过 `Router::layer(..)` 挂载的 HTTP 中间件，按挂载位置自动包裹全局、单个路由组或单条路由 | [HTTP 参考](HTTP.md#路由分组与局部中间件) |
| MethodRoute::name、ctx.route_url | 给 HTTP 路由起名字并反向生成 URL：写 `get(show).name("orders.show")` 后，代码里调 `ctx.route_url("orders.show", &[("id", "42")])?` 安全拼出转义后的路径 `/orders/42` | [HTTP 进阶教程](../guide/19-http-advanced.md) |
| PageHead、HeadAlternate、HeadPreload、OpenGraph、TwitterCard、ArticleJsonLd、SoftwareJsonLd | 跨模板、Livecell 与 SPA 注入共享的 `<head>` SEO/GEO 模型：汇总标题、描述、canonical、多语言 `HeadAlternate`、`markdown_alternate`、`HeadPreload`、`OpenGraph`、`TwitterCard` 与防注入 JSON-LD | [HTTP 参考](HTTP.md) |
| PeerAddr | 提取直连当前进程网卡的对端 `SocketAddr`（经过反向代理时拿到的是代理服务器 IP；获取真实用户 IP 请用 `ClientIp`） | [请求协议与对端地址](../guide/25-tls-grpc.md#请求协议与对端地址) |
| RateLimiter、RateQuota、RateBudget | 在业务代码里按用户、IP（IPv6 自动按 `/64` 聚合）或业务键限流，由 `SecurityPlugin` 提供。配额可用静态 `RateQuota`（参数错返 `RateQuotaError`），或按请求动态给出 `RateBudget`（`check_dynamic`/`hit_dynamic`）。余量查 `RateStatus`，超限转 429（错误 `RateLimitError`） | [安全插件限流参考](../../crates/plugins/docs/HTTP-SECURITY.md#handler-内按主体限流) |
| RawRequestUri | 提取未解码原始请求路径与查询串的 handler 参数（优先读 `OriginalUri`），用于原始 URI HMAC 验签与路径防穿越校验 | [SPEC HTTP 导出](SPEC.md) |
| RequestOrigin | 提取请求规范化来源（`http(s)://host[:port]`）的 handler 参数。协议优先取 `RequestScheme`，不采信未授信的 `X-Forwarded-Proto`；`Host` 含 CRLF、空白、非法主机名或重复出现时拒绝。提供 `scheme()`、`host()`、`host_without_port()`、`port()`、`origin()`、`url_builder()` 与 `resolve_path(&str)` | [SPEC HTTP 导出](SPEC.md) |
| RequestScheme | 提取客户端真实访问协议（`Http` 或 `Https`）的 handler 参数，开启可信代理转发头时自动识别反向代理前端的 HTTPS 协议 | [请求协议与对端地址](../guide/25-tls-grpc.md#请求协议与对端地址) |
| ResourceRoutes、Router::resource | 按 REST 惯例一行代码批量注册资源的增删改查路由：`router.resource("posts", ResourceRoutes::new().index(list).show(detail).store(create))` | [HTTP 进阶教程](../guide/19-http-advanced.md) |
| ResponseCache、ResponseCacheConfig、ResponseCacheLayer、ResponseCacheQueryMode、ResponseCacheService | 缓存匿名整页 HTTP 响应的中间件（`cache-http` feature），防缓存投毒。按 `ResponseCacheConfig` 与查询策略 `ResponseCacheQueryMode` 挂入 `ResponseCacheLayer`（`ResponseCacheService`），有态请求绕过缓存，私密响应不入缓存，并发未命中只回源一次。用 `ResponseCache` 按代失效 | [cache README](../../crates/plugins/docs/CACHE.md) |
| RobotsTxt、LlmsTxt、EtaggedMarkdown、XRobotsTag、accepts_markdown | `kxed::http::seo` 内置的 SEO/GEO HTTP 工具：`RobotsTxt`（含 `AI_TRAINING_BOTS` / `AI_SEARCH_BOTS`）、`LlmsTxt`（`LlmsSection` / `LlmsLink` / `strip_html_comments`）、`EtaggedMarkdown`（`llms_response`）、`XRobotsTag` 中间件与 `accepts_markdown` 协商判定 | [HTTP 参考](HTTP.md) |
| RouteGroup | `router.group("/api", \|group\| ..)` 闭包接收的子路由表，组内挂载的路径自动拼接前缀，组内挂载的 `layer` 只对该组路由生效（顶层为 `Router`） | [路由分组与局部中间件](HTTP.md#路由分组与局部中间件) |
| RouteGroup::deprecated、RouteGroup::sunset | 为即将下线的接口组添加标准 HTTP 弃用响应头（`Deprecation` 与 `Sunset`），提醒调用方迁移 | [HTTP 进阶教程](../guide/19-http-advanced.md) |
| Router、CoreRouter | `App::routes` 注册 HTTP 路由的核心路由器（泛型区分顶层 `TopLevel` 与分组 `Grouped` / `RouteGroup`），底层原生路由器为 `CoreRouter`：单路径多方法组合为 `MethodRoute`（支持任何 `IntoMethodRoute` 与 `MethodFilter`） | [HTTP 参考](HTTP.md#路由分组与局部中间件) |
| Request、Response、Body、BodyLimit、BodyLimitError、BoxError | 原生 HTTP 请求、响应、流式请求/响应体 `Body`、请求体大小上限层 `BodyLimit`（超限错误 `BodyLimitError`）与统一中间件错误类型 `BoxError` | [HTTP 参考](HTTP.md) |
| BodyDataStream | `Body::into_data_stream` 返回的数据帧字节流，仅产出数据块并跳过 trailers，供流式上传与代理透传使用 | [HTTP 参考](HTTP.md) |
| BodyLimitLayer | 由 `BodyLimit::layer` 构造的请求体字节上限中间件，同时覆盖提取器与直接消费 `Body` 流的 handler | [HTTP 参考](HTTP.md) |
| HeaderMap、HeaderName、HeaderValue、Uri、Version、Extensions、ConnectInfo、MatchedPath | 标准 HTTP 报文头、URI、协议版本、扩展容器与连接/匹配路径元信息，供原生 handler 与中间件直接读取 | [HTTP 参考](HTTP.md) |
| FromRequest、FromRequestParts、OptionalFromRequest、OptionalFromRequestParts、State、RawPathSegments、Utf8Bytes | 原生 HTTP 提取器 trait、状态提取器 `State`、原始路径参数 `RawPathSegments` 与 WebSocket 文本帧类型 `Utf8Bytes` | [HTTP 参考](HTTP.md) |
| SitePolicy、SiteAuthPolicy、SiteSessionPolicy、SiteSessionCookieOverride、SiteSameSite、SiteSecurityPolicy、SiteCsrfPolicy、SiteLocalePolicy、SiteTemplatePolicy | 按 Host 或路径前缀生效的站点策略。安全方面可设认证准入（`SiteAuthPolicy`）、会话、CSRF 模式、CSP `frame-ancestors` 追加与请求体上限（`with_max_body_bytes`）。展示方面可设语言边界、词库域（`catalog`）、模板命名空间与品牌错误页（`SiteTemplatePolicy`） | [SPEC HTTP 导出](SPEC.md) |
| SpaHeadInjector、SpaInjection、inject_spa_html | 向 CSR SPA 首屏注入 `<head>` 与初始态（`kxed::http::seo`）：按请求替换 `SPA_HEAD_PLACEHOLDER` 与 `SPA_STATE_PLACEHOLDER`，安全转义 `window.__KXED_STATE__` 并输出 blake3 弱 ETag 与 304 | [HTTP 参考](HTTP.md) |
| Sse | 服务端单向持续推送响应类型（Server-Sent Events）：`Sse::new(&ctx, stream)` 将异步流推送给浏览器，节点优雅停机时自动下发 `kxed.drain` 通知前端重连（自定义长响应也可直接监听 `HttpDrainSignal`） | [Server-Sent Events](SPEC.md#server-sent-events-与长响应) |
| Valid、ValidationRejection、FieldViolation、ToSchema | 参数包一层 `Valid<Json<T>>`（或 `Form`/`Query`），非法入参在进业务函数前就被拦下并返回 422。响应含逐字段错误 `FieldViolation`，拒绝类型为 `ValidationRejection`，接入 `I18nPlugin` / `ValidationMessages` 后自动翻译提示。`ToSchema` 为接口出入参生成文档模型 | [HTTP 参数校验教程](../guide/18-http.md#验证) |
| WebManifest、ManifestIcon、ManifestShortcut、ManifestScreenshot、ManifestRelatedApplication、service_worker_response | 轻量 PWA 辅助（`kxed::http::pwa`）：`WebManifest` 序列化为 `application/manifest+json; charset=utf-8` 并附带 `Cache-Control: no-cache`、弱 `ETag` 与 304 协商，`service_worker_response` 返回带安全缓存与作用域头的 Service Worker 脚本响应 | [HTTP 参考](HTTP.md) |
| 具名监听 | 用 `App::tcp(name, TcpService)` 与 `App::udp(name, UdpService)` 注册的自定义二进制协议端口，处理函数分别接收连接句柄 `Tcp` 与数据报句柄 `Udp` | [SPEC 第 3 节](SPEC.md#3-app-组合根) |

#### Procedure 与协议接入

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| Access、LayerUse、ProcedureDescriptor、ProcedureKind、Position、HttpMethod、HttpRoute | 描述单个 procedure 元数据的描述结构：`ProcedureDescriptor` 记录名称、种类 `ProcedureKind`、REST 路由 `HttpRoute`（`HttpMethod`）、执行位置 `Position`、权限要求 `Access` 与入口层 `LayerUse` | [Procedure 参考](PROCEDURE.md)、[SPEC 第 4 节](SPEC.md#4-入站执行模型) |
| Caller、Origin、CallMeta、Credential、SystemCall | 描述接口调用方身份与来源：`Caller` 携带来源 `Origin`（`Remote`、`Local`、`InProcess`）或待经 `IdentityResolution` 核验的 `Credential`；`CallMeta` 存放幂等键与版本头；`SystemCall` 供后台任务以系统身份调用内部接口 | [SPEC 第 4 节](SPEC.md#4-入站执行模型) |
| Collection、PageQuery、CursorQuery | 标准 JSON 列表分页组件：请求收页码 `PageQuery` 或游标 `CursorQuery`，SeaORM 查询调 `PaginateJson` 的 `.paginate_json(..)` 或 `.cursor_json(..)`（排序列满足 `SortColumns`）即返回含 `PageMeta`、`PageLinks` 与 `Cursor` 的 `Collection` | [分页与 OpenAPI 教程](../guide/22-openapi-http-client.md#列表分页) |
| GrpcProceduresPlugin、McpPlugin、McpGovernanceConfig、ProcedureGovernance、ProcedureRisk | 把 procedure 导出到其他协议：`GrpcProceduresPlugin` 暴露 gRPC 服务，`McpPlugin` 在 `POST /mcp` 暴露 MCP 工具端点。`McpGovernanceConfig` 切换到治理模式，客户端可按 `ProcedureGovernance` 里的分组与风险等级 `ProcedureRisk` 筛选工具，支持预演的高危操作会建议先预演 | [gRPC 导出插件](../../crates/plugins/docs/RPC-GRPC.md)、[MCP 工具导出插件](../../crates/plugins/docs/RPC-MCP.md) |
| GrpcRoutes | 在同一 HTTP 端口挂载原生 `tonic` gRPC 服务的适配器（用法与 tonic `Routes` 相同，自动记录 `NamedService` 供 `./app routes` 列出） | [gRPC 教程](../guide/25-tls-grpc.md#grpc) |
| GuardedStream、Guarded、StreamEnd | 检查 SSE 与流式接口的登录态：`GuardedStream` 每秒复查登录态，并监听停机信号。会话撤销或服务排空时产出 `Guarded::End(StreamEnd)`，结束长流 | [SPEC 第 4.2 节](SPEC.md#42-对外传输-_rpc) |
| Id、WithId、ListInput、FilterRule、FilterMatch、SortKey、SortDirection、FilterValue、OptionsInput | Procedure 的标准入参。按主键绑定用 `Id<K>`，还要带业务字段时用 `WithId<K, I>`。分页列表用 `ListInput`（排序 `SortKey`、`SortDirection`，筛选规则 `FilterRule`、组合模式 `FilterMatch`、筛选值 `FilterValue`），下拉远程搜索用 `OptionsInput` | [Procedure 参考](PROCEDURE.md)、[SPEC 第 4 节](SPEC.md#4-入站执行模型) |
| JsonRpcCaller、JsonRpcAuthFailure、JsonRpcAuthenticator、JsonRpcCallCtx | 核验调用方并把身份与上下文交给方法 | [身份校验](../../crates/plugins/docs/RPC-JSONRPC.md) |
| JsonRpcClient、JsonRpcClientError、JsonRpcStrictResponseOptions、JsonRpcBatchItem、JsonRpcBatchOutcome | 单条或批量出站调用、响应校验和逐项结果 | [JSON-RPC 客户端](../../crates/plugins/docs/RPC-JSONRPC.md) |
| JsonRpcDispatchResult、JsonRpcDispatcher、JsonRpcFuture | 自定义方法分发结果、接口及异步返回类型 | [方法分发](../../crates/plugins/docs/RPC-JSONRPC.md) |
| JsonRpcPlugin、JsonRpcRouter、JsonRpcStrictSingleOptions | 将方法挂载到应用，或单独构建 JSON-RPC 服务。严格模式限定请求形状 | [服务端](../../crates/plugins/docs/RPC-JSONRPC.md) |
| JsonRpcProtocolErrorKind、JsonRpcProtocolErrorCtx、JsonRpcProtocolErrorFormatter | 选择协议错误的响应格式 | [协议错误](../../crates/plugins/docs/RPC-JSONRPC.md) |
| JsonRpcRequest、JsonRpcResponse、JsonRpcId、JsonRpcError | 通过请求 ID 关联调用、返回值和错误 | [协议](../../crates/plugins/docs/RPC-JSONRPC.md) |
| OpenApiPlugin、Router::api | 自动生成 OpenAPI 3.1 文档与调试页的插件：用 `router.api(routes!(handler))`（生成 `Routes` 并汇总进 `RouteDocs`）注册带注解的路由，挂载 `OpenApiPlugin` 后即可访问 `/openapi.json` 与在线文档页 | [OpenAPI 文档教程](../guide/22-openapi-http-client.md#openapi-文档) |
| OutputShape、ProcedureReturn、Streamed、WireOutput、WireItem、Frame、Begin | Procedure 返回值与流编码：业务函数统一返回 `Result<O, AppErr>`（`ProcedureReturn`，`O: OutputShape`，流式返回 `Streamed<T>`）；传输层将其转为 `WireOutput` / `WireItem` 并按 `Frame` 编码（兼容 Tauri `Channel`；`Begin` 为上传签发 future） | [SPEC 第 4.2 节](SPEC.md#42-对外传输-_rpc) |
| ProcedureBind、AppCtxList、ListSpec、FilterColumnSpec、FilterSpecKind | `Found<E>` 实现 `ProcedureBind`，按主键查记录。`ListSpec` 列出允许排序、筛选和搜索的列，`FilterColumnSpec` 逐列规定匹配方式（`FilterSpecKind`：精确/区间/前缀/包含）与索引要求（`strict_index` / `assert_indexed`）。`ctx.list::<E>(&input, &SPEC)`（`AppCtxList`）按租户和软删除过滤后返回分页 `Collection` | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md) |
| ProcedureLayer、ProcedureLayers、LayerKey | 挂在 procedure 宏属性上的前置拦截层（如限流）：插件在构建期向 `ProcedureLayers` 注册 `ProcedureLayer`，运行时按 `LayerKey`（登录用户或客户端 IP）执行检查 | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md#handler-内按主体限流) |
| ProcedurePlacement、RemoteProcedures、RpcRouter、Placement | 桌面端混合架构下的本地/远程路由分流：`ProcedurePlacement`（由 `RpcRouter` 实现 `RemoteProcedures`）根据配置判断接口是 `Placement::Local` 本机执行还是 `Remote` 转发云端 | [SPEC 第 4.3 节](SPEC.md#43-放置本机执行与转发远程) |
| ProcedurePlugin、ProcedureTransportEndpoint、RpcConfig、RpcState、AllowedOrigins、BearerResolution | Procedure HTTP/WS 传输插件及其状态：内置 `ProcedurePlugin` 读取 `RpcConfig` 挂载 `/_rpc` 与 `/_rpc/ws`，维护 `RpcState`、`ProcedureTransportEndpoint`、跨域白名单 `AllowedOrigins` 与令牌解析 `BearerResolution` | [Procedure 参考](PROCEDURE.md)、[SPEC 第 4.2 节](SPEC.md#42-对外传输-_rpc) |
| ProcedureRegistration、JsonCall、JsonAdmit、JsonValidate、IdentityResolution | Procedure 编译期注册与身份核验底层结构：宏自动提交 `ProcedureRegistration`（含 `JsonCall`、`JsonAdmit`、`JsonValidate`）；`IdentityResolution` 负责向认证存储核验凭据有效性 | [AUTH](../../crates/plugins/docs/AUTH.md) |
| #[query]、#[mutation]、#[subscription]、Procedure、AppCtxProcedures | 声明强类型服务端业务接口的三个宏（分别对应只读查询、写操作与实时流订阅），自动生成同名 `Procedure` 结构体，统一供进程内 `ctx.call`（`AppCtxProcedures`）、REST、`/_rpc`、Livecell 与桌面端调用 | [Procedure 参考](PROCEDURE.md)、[Procedure 教程](../guide/02-procedures.md) |
| RestrictedMcpConfig、RestrictedMcpAuthenticator、RestrictedMcpRequest、RestrictedMcpIdentity、RestrictedMcpAuthError | `McpPlugin::restricted` 只开放显式注册的只读查询，用 `RestrictedMcpConfig` 限制单请求预算。`RestrictedMcpAuthenticator` 按 `RestrictedMcpRequest` 校验 PAT，得到 `RestrictedMcpIdentity`，失败返 `RestrictedMcpAuthError`。每个请求再按对应的 Cedar Action 裁决 | [MCP 工具导出插件](../../crates/plugins/docs/RPC-MCP.md) |
| RpcEndpoint | `ProcedurePlugin` 放入 `AppState` 的挂载标记，供 `OpenApiPlugin` 识别 `/_rpc` 与 REST 投影是否已启用 | [OpenAPI 插件](../../crates/plugins/docs/OPENAPI.md#procedure) |
| RpcTarget、RpcInt64Mode、RpcTsOptions、createRpc | TypeScript 前端 SDK 生成工具：运行 `./app rpc ts` 按 `RpcTarget`（`web` 或 `desktop`）、`RpcInt64Mode`（`number` 或 `string`）与 `RpcTsOptions` 生成类型安全的 `createRpc` 客户端（支持 `fetchTransport`、`wsTransport`、`autoTransport`、`tauriTransport`，报错抛 `RpcError`） | [TypeScript 客户端生成](../../crates/plugins/docs/RPC-TS.md) |
| Session、Capabilities、Connection、CallRequest、Delivery | 多协议接入 procedure 的统一会话入口：`Session` 根据传输层 `Capabilities`（连接形态 `Connection`、是否支持流式推送等）处理 `CallRequest`，并按 `Delivery` 策略投递数据流 | [SPEC 第 4 节](SPEC.md#4-入站执行模型) |
| SnapshotRead | 实时订阅的首帧快照函数签名：`#[subscription(snapshot = read)]` 在客户端刚连上或断线重连时先调一次 `read(ctx: &AppCtx)` 下发初始全量状态 | [SPEC 第 4 节](SPEC.md#4-入站执行模型)、[procedure 流教程](../guide/17-procedure-streams.md) |
| UploadRef、UploadService、UploadTicket | Procedure 文件上传安全凭证：客户端先通过 `UploadService::begin` 获取 `UploadTicket` 上传文件，再将签名令牌 `UploadRef` 传给业务接口由框架核验归属 | [LIVECELL 第 9 节](../../crates/livecell/docs/LIVECELL.md#9-安全合同) |

#### 出站请求与 Webhook

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| crypto、signer | 上下文加解密与防篡改签名入口：`ctx.crypto()?` 按业务用途加密敏感 JSON，`ctx.signer()?` 签发带有效期的签名 URL（路由挂 `require_signature()` 自动拦截伪造或过期链接） | [签名与 webhook 教程](../guide/23-signing-webhooks.md#加密与签名) |
| HttpClientPlugin、HttpClient、HttpRequest、HttpResponse、HttpClientError | 配置出站请求，读取响应或处理失败 | [HTTP 客户端](../../crates/plugins/docs/HTTP-CLIENT.md) |
| InboundWebhookVerifier、InboundWebhookCredential、InboundWebhookCtx、InboundWebhookSecretResolver、InboundAuthMode、InboundWebhookError、InboundDedupeStore、InboundClaimOutcome、MemoryInboundDedupeStore、SqlInboundDedupeStore | 入站 Webhook 的验签与幂等去重：按路径参数加载凭据，校验 Host 白名单，用常时间比较核对 SecretHeader 或 HMAC 签名。去重记录可放内存，也可在 SQL 事务内抢占（支持多种方言） | [入站验签](../../crates/plugins/docs/WEBHOOK.md#入站验签与去重) |
| MemoryWebhookOutboxStore、SqlWebhookOutboxStore | 管理待投递的 Webhook 和迁移表 | [出站投递](../../crates/plugins/docs/WEBHOOK.md#出站签名与入队) |
| OutboundPacer、PacerConstraint、PacerPriority、PacerDecision、AimdConfig | 同时按多个条件控制出站请求的速率 | [出站节流](../../crates/plugins/docs/HTTP-CLIENT.md) |
| RedirectPolicy、ProtocolRetryPolicy、MultipartForm、MultipartPart、parse_retry_after | 重定向、协议重试、分段表单和服务端建议的等待时长 | [请求策略](../../crates/plugins/docs/HTTP-CLIENT.md) |
| replay_key、Cache::once | 入站 Webhook 防重放去重步骤：先调 `VerifiedWebhook::replay_key()` 提取报文唯一指纹，再调 `ctx.cache()?.once(&hook, ttl, work)` 同一通知在有效期内全集群只处理一次 | [接收 webhook 教程](../guide/23-signing-webhooks.md#接收-webhook) |
| SignedWebhookOutbox、WebhookSigner、mask_headers | 签署 Webhook，隐藏请求头中的凭据 | [出站投递](../../crates/plugins/docs/WEBHOOK.md#出站签名与入队) |
| TargetCircuitBreaker、CircuitBreakerConfig、CircuitState、CircuitPermit | 根据目标服务的近期故障决定是否允许新请求 | [熔断](../../crates/plugins/docs/HTTP-CLIENT.md) |
| TcpClient、TcpClientSession、TcpSessionWriter、TcpClientOptions、TcpReconnectPolicy、TcpFrameCorrelator、TcpSubmitOutcome、TcpLateResponse、TcpClientError | 与 `TcpService` 对应的出站 TCP 长连接客户端，支持多路复用、自定义 `codec`、滑动窗口限流和指数退避重连（`TcpReconnectPolicy`）。`TcpFrameCorrelator` 配对请求与响应并分出推送帧。`TcpSubmitOutcome` 区分没发出的 `NotSent` 与结果不明的 `Unknown`，响应超时后可用 `TcpLateResponse` 在宽限期内继续等。断开前可经 `TcpSessionWriter` 发退登帧 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| UdpRpcClient、UdpRpcCodec、UdpRpcOptions、UdpRpcError | 与 `UdpService` 对应的出站 UDP 请求-响应客户端。按 `UdpRpcCodec` 提取的关联 ID 并发收发，按 `UdpRpcOptions` 定时重发，取消或超时时自动清理等待槽 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| VerifiedWebhook、WebhookSource、WebhookScheme | 第三方入站 Webhook 自动验签提取器：为 Stripe/GitHub 等来源定义实现 `WebhookSource`（指定 `WebhookScheme`）的类型，handler 参数写 `VerifiedWebhook<来源>` 即可自动校验签名与防重放时间戳（区别于 `Identity` 的认证方式名，见[多义词](#scheme)） | [接收 webhook 教程](../guide/23-signing-webhooks.md#接收-webhook) |
| webhook_outbox_migrations、HttpWebhookTransport、WebhookOutboxStore、WebhookOutboxRecord、WebhookEnqueueRequest | 保存待发消息和重试记录 | [出站投递](../../crates/plugins/docs/WEBHOOK.md#出站签名与入队) |
| WebhookAttemptRecord、WebhookDeliveryStatus、WebhookBackoffPolicy、OutboxTickReport | 记录投递状态、退避策略和轮询结果 | [出站投递](../../crates/plugins/docs/WEBHOOK.md#出站签名与入队) |
| WebhookDeliveryRequest、WebhookDeliveryResponse、WebhookTransport、WebhookTransportError、WebhookOutboxError | 定义传输接口、响应和错误 | [出站投递](../../crates/plugins/docs/WEBHOOK.md#出站签名与入队) |
| WebhookSources、WebhooksConfig、WebhookConfigError、WebhookSecretError | Webhook 密钥预检与配置管理：调 `App::webhook::<S>()` 将来源登记进 `WebhookSources`，启动预检自动读取 `WebhooksConfig` 校验密钥合法性（失败返脱敏的 `WebhookConfigError` 或 `WebhookSecretError`） | [签名与 webhook 教程](../guide/23-signing-webhooks.md) |

#### 登录会话与凭据

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AnonymousPaths、AnonymousRule | 插件自动放行公开路由的注册表：依赖 `AuthCapability` 的插件在构建期通过 `AnonymousPaths` 登记 `AnonymousRule`（`Prefix` 或 `Exact`），由 `AuthPlugin` 合并进免登录白名单 | [请求怎么认证](../../crates/plugins/docs/AUTH.md#请求怎么认证) |
| AppCtxAuth、AppCtxSession、AppCtxRateLimiter、AppCtxDevice、AppCtxIp | 启用相应功能后，通过 `prelude` 使用认证、会话、限流、设备信息和 IP 查询。设备租约另需导入 `AppCtxDeviceLease` | [设备租约](../../crates/plugins/docs/DEVICE-LEASE.md) |
| AppleClientSecretConfig、AppleFormPostUser、AppleUserName、TelegramLoginPayload、TelegramMiniAppData、TelegramMiniAppUser | 处理特定提供方的凭据和身份资料 | [提供方](../../crates/plugins/docs/OAUTH.md) |
| AuthObserver、AuthEvent、AuthPlugin::with_observer | 登录与会话安全事件监听器：实现 `AuthObserver` 并挂到 `AuthPlugin::with_observer`，即可异步接收登录、登出、撤销与限流等 `AuthEvent`（或用 `with_audit_log()` 直接落库） | [AUTH 认证事件](../../crates/plugins/docs/AUTH.md#认证事件) |
| AuthRateLimiter、AuthRateQuotas | 身份无关的三维登录与校验防撞库限流器：按来源（IP）、`(identifier, source)` 与 `identifier` 分别限流，供手机、邮箱、OAuth 或自定义凭证登录复用 | [AUTH 合同](../../crates/plugins/docs/AUTH.md) |
| AuthSessions、PasswordVerifier | 登录会话管理与密码哈希工具：`ctx.auth_sessions()?` 签发和撤销登录凭证；`ctx.password_verifier()?` 执行 Argon2id 密码哈希与校验，返回 `PasswordCheck`（`Invalid`、`Valid`、`Rehashed`）或 `PasswordVerifyError` | [认证教程](../guide/07-auth.md#编写登录登出与二次密码确认) |
| AuthSessions::impersonate、stop_impersonating、Identity::impersonator | 切换到目标身份、恢复会话、查询实际操作者。 | [模拟登录](../../crates/plugins/docs/AUTH.md#模拟登录) |
| AuthSessions::record_login_rejection | 供自定义登录入口（如 Fly 登录页与 `FlyTwoFactor`）上报登录失败或限流的方法：按 `AppErr` 状态码自动发出 `LoginFailed`（401）或 `LoginRateLimited`（429）审计事件 | [AUTH 认证事件](../../crates/plugins/docs/AUTH.md#认证事件) |
| AuthStore、MemoryAuthStore、RedisAuthStore、SqlAuthStore、SharedAuthStore、AuthBackendKind | 登录会话与可撤销 Token 的存储接口 `AuthStore`（包装为 `SharedAuthStore`）。内置内存 `MemoryAuthStore`、Redis / Valkey `RedisAuthStore` 与数据库 `SqlAuthStore`（带 `AuthAudit`），由 `AuthBackendKind` 选择（`memory`、`redis`/`valkey`、`database`/`sql`）。配套类型含 `AuthSessionInfo`（`AuthKind`）、`IssuedToken`、`LoginOptions`（`LoginPolicy`）、`RevokeScope`、`AuthSessionValidator` 及 `AuthError`（`UnavailableCause`） | [AUTH 存储与生命周期](../../crates/plugins/docs/AUTH.md#存储与生命周期) |
| CacheOAuthStateStore、OAuthStateStore、OAuthStoredState、JwksCache、OidcClaims、OidcDiscoveryDocument | 暂存一次性登录状态，发现提供方并缓存校验所需的公钥 | [登录校验](../../crates/plugins/docs/OAUTH.md) |
| Crypto、CryptoError、AppKey、AppKeyRing、AppKeyError、AppConfig | 保存应用密钥与轮换历史，按用途派生加密密钥 | [加密与签名](CRYPTO.md) |
| DeviceLease、Lease、acquire、renew、takeover、holder | 每个 UID 一份租约。`acquire` 申请，`renew` 续期，`holder` 查询持有者。`takeover` 接管后可能断开同一 UID 的全部连接 | [设备租约](../../crates/plugins/docs/DEVICE-LEASE.md) |
| DeviceLeasePlugin、DeviceLeaseCapability、DeviceLeaseError、AppCtxDeviceLease | 启用 `session-lease`，注册 `DeviceLeasePlugin` 并显式导入 `kxed::plugins::session::AppCtxDeviceLease`，再用 `ctx.device_lease()?` 获取租约服务。冲突返回 409 | [设备租约](../../crates/plugins/docs/DEVICE-LEASE.md) |
| encrypt_secret、decrypt_secret、encrypt_secret_with_aad、decrypt_secret_with_aad、is_encrypted_secret、mask_secret | 加密、解密、判前缀或脱敏敏感字段；`AppKeyRing` 直接提供主备轮换加解密、防二次加密（`encrypt_secret_once*`）与历史明文透传（`decrypt_secret_or_plaintext*`） | [加密与签名](CRYPTO.md) |
| guard | 一套独立的用户账号体系（如普通用户 `user` 与后台员工 `admin`）：通过 `AuthGuard::new`（名称 `GuardName`）配置各自独立的 `AuthStore` 与角色源，所有已注册集合为 `AuthGuards`，共同决定登录身份 `Identity` 与 `AuthSessions` | [AUTH 多用户体系](../../crates/plugins/docs/AUTH.md#多用户体系) |
| GuardNameError | guard 名称包含非法字符或使用了系统保留名时返回的错误（在 `AuthGuard`、`TwoFactorLogin`、`TotpSetup`、`FlyAccounts` 构造时返回，可转为 `PluginError` 或 `AppErr`；`Viewer::with_guard` 不做此校验） | [AUTH 多用户体系](../../crates/plugins/docs/AUTH.md#多用户体系) |
| IdentityRevalidation、Initiator | 长连接或延后操作中复查身份的数据与发起方。 | [认证](../../crates/plugins/docs/AUTH.md) |
| login page（未登录跳转） | 服务端页面应用的未登录自动跳转配置：在 `AuthPlugin` 或 `AuthGuard` 上设置登录页地址后，未登录访问受保护页面会跳往登录页，登录成功后用 `AuthSessions::take_intended` 跳回原页面 | [接入认证](../../crates/plugins/docs/AUTH-SETUP.md#服务端渲染页面的未登录跳转) |
| OAuthAuthorizationOptions、OAuthAuthorizationStart、OAuthPendingState、OAuthTokenResponse、OAuthUserInfo | 启动授权、核对回调、换取令牌并读取身份 | [授权码](../../crates/plugins/docs/OAUTH.md) |
| OAuthClient、OAuthClientConfig、OAuthProviderConfig | 用外部账号登录。客户端提供方配置和签发服务端的同名类型分别位于 `auth` 与 `auth::provider` | [第三方登录](../../crates/plugins/docs/OAUTH.md) |
| OAuthIdentityStore、MemoryOAuthIdentityStore、SqlOAuthIdentityStore、OAuthIdentityLink、OAuthIdentityProfile、OAuthEmailMatch、OAuthError | 绑定外部身份，检查邮箱和剩余登录方式 | [账号关联](../../crates/plugins/docs/OAUTH.md) |
| OAuthProviderPlugin、OAuthProviderService、OAuthProviderError、OAuthSubjectSource | 授权服务器从业务会话识别主体，向获准的客户端签发令牌 | [签发与撤销](../../crates/plugins/docs/OAUTH-PROVIDER.md) |
| OAuthResourceLayer、OAuthResourceVerifier、OAuthBearer、VerifiedAccessToken | 在资源端验证访问令牌并提取身份。远程公钥不携带撤销状态 | [资源端验签](../../crates/plugins/docs/OAUTH-PROVIDER.md#资源端验签) |
| OtpPlugin、OtpService、AppCtxOtp、OtpFormat、OtpError | 一次性验证码（`auth-otp` feature）。注册 `OtpPlugin`（能力 `OtpCapability`、配置 `OtpConfig`、指标 `OtpMetrics`）后用 `ctx.otp()?` 取 `OtpService`。它按 `OtpFormat` 与 `OtpIssueOptions` 签发 `IssuedOtp`，校验返回 `OtpVerification`，状态查 `OtpStatus`，错误为 `OtpError` | [OTP 插件](../../crates/plugins/docs/OTP.md) |
| OtpStore、CacheOtpStore、OtpRecord、OtpStoreFuture、OtpStoreDecision、OtpStoreMutation | 自定义验证码存储时实现 `OtpStore`，默认是基于缓存与互斥锁的 `CacheOtpStore`。每次读写 `OtpRecord` 都由 `OtpStoreDecision` 给出结果和变更 `OtpStoreMutation`，并原子落盘（异步返回 `OtpStoreFuture`）。同一验证码被并发校验时只有一次成功 | [OTP 插件](../../crates/plugins/docs/OTP.md) |
| PasskeyConfig、PasskeyConfigError、PasskeyCredential、PasskeyStore、PasskeyStoreError、PasskeyTables、SharedPasskeyStore、MemoryPasskeyStore、SqlPasskeyStore | WebAuthn / Passkey 无密码登录（`auth-passkey`）。`PasskeyConfig` 描述依赖方，不合法返 `PasskeyConfigError`。`PasskeyStore`（共享 `SharedPasskeyStore`）保存 `PasskeyCredential`，内置 `MemoryPasskeyStore` 与按 `PasskeyTables` 落库的 `SqlPasskeyStore`，失败返 `PasskeyStoreError` | [接入认证](../../crates/plugins/docs/AUTH-SETUP.md) |
| recent_auth、require_recent_auth | 修改密码、绑定两步验证等高危操作前的「再次输入密码确认」机制：调 `ctx.recent_auth()?.confirm(..)`（`RecentAuth`）验证通过后，放行挂了 `require_recent_auth`（`RequireRecentAuth`）的敏感路由 | [确认密码教程](../guide/07-auth.md#确认密码与两步验证设置) |
| RecentAuthVerifier | 敏感操作「近期刚完成重认证（密码、资金密码、OTP 或自定义因子）」的校验接口，由 `AuthPlugin` 自动注入供 procedure 的 `recent_auth` 属性调用 | [SPEC 第 4 节](SPEC.md#4-入站执行模型) |
| SecretString、ExposeSecret | 防日志泄密的敏感字符串包装类型：密码、API Key 用 `SecretString` 接收后，打印 `Debug` 或报错时一律输出 `<redacted>`，真正使用时显式调 `ExposeSecret::expose_secret()` 取出明文 | [认证与授权教程](../guide/07-auth.md) |
| session_block、SessionBlock、SessionBlockService | 同一用户会话并发请求排队锁：在路由上挂 `session_block`（返回 `SessionBlock` / `SessionBlockService`，基于 `SessionBackend` 租约），防止同一用户连点两下导致会话状态互相覆盖，等锁超时回 429 `session_busy` | [会话锁](../../crates/plugins/docs/SESSION.md#会话锁) |
| Session、SessionPlugin（cookie session） | 浏览器 Cookie 会话插件，内置内存 `MemorySessionStore`、Redis `RedisSessionStore` 与数据库 `SqlSessionStore` 存储。会话键为 `SessionKey`（`ParseSessionKeyError`），错误为 `SessionError`。防 CSRF 用 `CsrfToken` 与 `RequireCsrfHeader`（`CsrfError`），长连接复查会话用 `SessionReader` | [会话管理插件](../../crates/plugins/docs/SESSION.md) |
| Session::flash、take_flash、FlashedInput | 跨重定向一次性闪存消息（如表单提交成功提示或报错回显）：`flash` 存入的值在下一页 `take_flash` 读出后自动清除；`flash_input`（自动剔除密码字段）与 `take_input` 读写带 `AppErr` 字段错误的 `FlashedInput` | [闪存与表单回显](../../crates/plugins/docs/SESSION.md#闪存与表单回显) |
| SessionBackend、SessionRecords | 自定义 Session 存储后端扩展接口：只需实现字节级存取 `SessionBackend`（接收 `SessionKey`），框架的 `SessionRecords` 自动处理序列化（`LoadedRecord` / `StoredRecord`）、容量分池 `SessionClass` 并适配为 `SessionStore`（含过期策略 `Expiry`） | [会话存储边界](../../crates/plugins/docs/SESSION.md#record-与-memory-边界) |
| Signer、SignatureError、RequireSignature、RequireSignatureLayer | URL 与轻量令牌防篡改签名器：`ctx.signer()?` 返回 `Signer` 用 `app.key` 签发和校验（失败返 `SignatureError`：`Invalid`、`Expired`、`Payload`、`Unsignable`）；路由挂 `require_signature()`（`RequireSignatureLayer` / `RequireSignature`）自动拦截无签名请求 | [加密与签名](CRYPTO.md) |
| totp_setup、totp_setup_of、TotpAccounts | 为用户开通和解绑手机验证器（TOTP）的工具：内置账户表或自定义 `TotpAccounts` 调 `TotpSetup::begin` 生成含二维码链接与密钥的 `TotpEnrollment` 交给前端展示确认 | [JSON 应用的 TOTP 管理](../../crates/plugins/docs/AUTH-SETUP.md#json-应用的-totp-管理) |
| two_factor_login、two_factor_login_of、TwoFactorLogin、TotpSecret | JSON 接口的两步验证登录。第一步验过密码返回 `LoginStep::Challenge`，内部挂起 `PendingLogin`。第二步由 `TwoFactorLogin`（Fly 用 `FlyTwoFactor`）用账户表 `TwoFactorAccounts` 交回的 `StoredTotp` / `TotpSecret` 核验动态码，密钥异常返 `TotpError` | [JSON 两步登录](../../crates/plugins/docs/AUTH-SETUP.md#json-两步登录) |
| 两步验证（two_factor） | 账号密码通过后再校验一次手机验证器动态码（TOTP）或一次性恢复码的安全登录方式，JSON 接口与 Fly 管理后台均内置完整流程 | [NAMING 第 2 节](../maintainers/NAMING.md#2-公开类型与-trait) |

#### 租户授权与审计

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AccessPrincipal、AccessResource、EntityUid、PrincipalUid、AttrValue、ActionMeta、ColumnMapping、ActionSchema、AttrSchema、AttrType、EntityTypeSchema、RouteAuthDecl、SchemaFragment、SchemaRegistry | 为 Cedar 声明授权主体（`AccessPrincipal`、`PrincipalUid`）、资源（`AccessResource`、`EntityUid`、`ColumnMapping`）、属性值 `AttrValue` 与动作（`ActionMeta`、`RouteAuthDecl`）。声明汇总为 `SchemaFragment`（含 `ActionSchema`、`AttrSchema`、`AttrType`、`EntityTypeSchema`），注册到 `SchemaRegistry` | [Cedar 授权设计](../concepts/AUTHZ-CEDAR.md) |
| AppAuthzManifest、RoleTemplateManifest | 应用上报的动作、角色和可选作用域模板 | [多站点授权](../concepts/AUTHZ-MULTI-SITE-MANIFEST.md) |
| audit、#[audit]、Actor、AuditColumnPart | 自动记录创建人、修改人和软删除时间的宏。实体加 `#[kxed::audit]` 后，框架从当前登录者提取 `Actor`，按 `ActorIdValue`（`Int`、`Uuid`、`Text`）生成 `Stamp` 写入 9 个审计列。`AuditColumnPart` 给出每个审计列的名称、列定义与中文注释，建表和给存量表补注释时共用 | [AUDIT](AUDIT.md) |
| #[audit(history)]、#[audit(redact)]、kxed_audit_log、AuditLogEntry | 数据行变更历史追踪：实体加 `#[audit(history)]` 后每次增删改同事务写入 `kxed_audit_log`（标 `#[audit(redact)]` 或 `Encrypted` 的敏感列只记列名不记明文），用 `audit::history` 查出 `AuditLogEntry` 列表 | [AUDIT 的变更历史](AUDIT.md#变更历史) |
| Authorizer、AuthHandle、AuthContext、AuthzRequest、AuthzDecision、DenyReason、AuthzError | 按主体、动作、资源与上下文作出授权判断。策略拒绝和引擎错误分别处理 | [授权](../../crates/plugins/docs/AUTHZ.md) |
| AuthSyncHub、AuthSyncSpoke、AuthSyncConfig、AuthSyncMode | 权威总台、同步子站和运行模式 | [授权同步](../../crates/plugins/docs/AUTH-SYNC.md) |
| AuthzAuditSink、MemoryAuthzAuditSink、SqlAuthzAuditSink、AuthzAuditRow、TracingAuthzAuditSink | 记录裁决和权限变更的接口、记录与实现 | [授权审计](../../crates/plugins/docs/AUTHZ.md) |
| AuthzChangeEvent、AuthzChangeKind、AuthzDecisionEvent、AuthzDecisionOutcome | 授权审计事件契约：记录策略/实体变更的 `AuthzChangeEvent`（类别 `AuthzChangeKind`）与单次裁决结果的 `AuthzDecisionEvent`（结果 `AuthzDecisionOutcome`） | [审计字段](AUDIT.md) |
| BatchAuthzRequest、BatchResource | 对一批指定资源检查访问权限 | [批量授权](../../crates/plugins/docs/AUTHZ.md) |
| CedarAuthorizer、EntityStore、MemoryEntityStore、SqlEntityStore | Cedar 策略求值器及其内存和数据库存储 | [Cedar 授权设计](../concepts/AUTHZ-CEDAR.md) |
| CurrentTenant、tenant_route | 多租户身份提取与路径核对：参数 `CurrentTenant` 提取当前登录用户的所属租户，路由中间件 `tenant_route`（`TenantRoute` / `TenantRouteService`）校验 URL 租户与登录身份一致；`TenantSource` 统一供 `AppCtx`、`TenantId`、`Ws`、`TaskIdentity`、`RequestContext` 传入租户作用域 | [AUTH 的租户](../../crates/plugins/docs/AUTH.md#租户) |
| AuthzDecision（对象级授权） | `ctx.auth().authorize(action, &resource)` 检查单个资源：通过时返回 `AuthzDecision`，拒绝返 403，未认证返 401，未配置授权引擎返 500。只想展示结果时用 `inspect`，策略拒绝不报错，`allowed` 与 `deny_reason` 给出结论和原因 | [AUTH 对象级授权](../../crates/plugins/docs/AUTH.md#对象级授权) |
| FilterRequest、FilterPlan、CompiledFilter、FilterExpr、FilterOp | 将列表授权条件交给数据库，或编译后对内存记录求值 | [列表过滤](../../crates/plugins/docs/AUTHZ.md) |
| HubPatVerifier、AuthSessionsPatVerifier、SubjectActiveCheck、VerifyPatRequest、VerifyPatResponse、TokenAbilityMap | 子站校验个人 API Token 时，`AuthSyncSpoke` 向 `AuthSyncHub` 发 `VerifyPatRequest`，总台用 `HubPatVerifier`（内置 `AuthSessionsPatVerifier` 与 `SubjectActiveCheck`）核验后回 `VerifyPatResponse`。`CedarAuthorizer` 用 `TokenAbilityMap` 把令牌的 `token_abilities` 展开为 Cedar action 列表，默认 fail-closed | [Cedar 授权设计](../concepts/AUTHZ-CEDAR.md) |
| ManifestMaterializer、AppRoleManifestMaterializer、AppRoleMaterializeConfig | `AuthSyncHub` 保存 `AppAuthzManifest` 时，`ManifestMaterializer` 在同一事务里写入对应的业务实体。内置 `AppRoleManifestMaterializer` 按 `AppRoleMaterializeConfig` 生成 `App`/`AppRole`，并弃用清单里已缺失的角色 | [Cedar 授权设计](../concepts/AUTHZ-CEDAR.md) |
| ProcedureAuthorizer | 对 Procedure 调用执行权限检查的接口。 | [授权](../../crates/plugins/docs/AUTHZ.md) |
| PullDeltaRequest、StoreDelta、AuthzDeltaSnapshot、AuthzInvalidationEvent、AuthzInvalidationReport、AuthzInvalidationFailure、DeactivatePrincipalReport | 请求变更、保存快照、多副本并发通知失效（报告 `AuthzInvalidationReport` 与单目标失败 `AuthzInvalidationFailure`）和报告主体停用 | [权限镜像](../../crates/plugins/docs/AUTH-SYNC.md) |
| RegisterManifestOpen、RegisterManifestAck、ManifestStatusRequest、ManifestStatusResponse、SpokeManifestStatus | 发起清单注册，读取受理结果，核对子站与总台的登记状态 | [清单同步](../../crates/plugins/docs/AUTH-SYNC.md) |
| RequestContext | 单次 HTTP 请求的底层身份容器（持有 `IdentitySet`），供框架与认证中间件按 guard 存取登录身份及区分「未登录」与「认证库故障」 | [AUTH 身份合同](../../crates/plugins/docs/AUTH.md#身份合同) |
| StoredEntity、StoredEdge、StoredPolicy、EntityStatus | 已保存的授权实体、关系、策略和实体状态 | [授权存储](../../crates/plugins/docs/AUTHZ.md) |
| StoredManifest、StoredPolicyTemplate、StoredTemplateLink | 应用声明、策略模板和具体授权链接 | [站点作用域](../concepts/AUTHZ-MULTI-SITE-MANIFEST.md) |
| TenantId | 经过可信校验的当前租户 ID（故意不实现 `From<&str>` 防止误把未鉴权的外部参数直接当可信租户）：请求内从 `CurrentTenant` 提取，定时任务或 CLI 用 `TenantId::trusted(val)` 构造（格式错返 `IdentityError`，服务端脏数据转 `Settled` 的 `AppErr::invariant`） | [AUTH 的租户](../../crates/plugins/docs/AUTH.md#租户) |
| TokenScope | 有状态 API Token 的权限范围枚举：支持继承完整账号权限 `Account`、收窄为指定权限子集的 `Abilities`，或已撤销状态 `Revoked` | [AUTH 签发与使用](../../crates/plugins/docs/AUTH.md#签发与使用) |
| 角色与权限 | 角色表示成员关系。授权策略决定主体可以对哪些资源执行某个动作。 | [Cedar](../../crates/plugins/docs/AUTHZ.md) |

#### 数据库与迁移

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| Attachment、seaorm-object-store | 数据库表的对象存储附件列类型：开启 `seaorm-object-store` 后用 `Attachment` 列保存上传文件的路径、MIME、大小与原文件名，并提供上传和删除对象的快捷方法 | [SeaORM 附件列](../../crates/plugins/docs/SEAORM.md#附件列) |
| BackfillGuard、SharedBackfillGuard、BackfillGuardConfig、BackfillGuardDecision、BackfillGuardMetrics | 分批回填或清理时，`BackfillGuard` 按每批耗时决定降速还是熔断：偶尔一批偏慢就降速，单批超过上限或滑动窗口内慢批达到上限就熔断。多个并发分片共用 `SharedBackfillGuard`，指标快照为 `BackfillGuardMetrics` | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#state-与-lifecycle) |
| begin_write | 开启 `task-sql` 后通过 `BeginWrite` 进入写事务：`ctx.db()?.begin_write().await?` 在 SQLite 上直接拿写锁（避免先读后写升级锁报 503），可传给 `.within(&txn)` 实现业务写库与发任务同事务提交 | [Event 教程](../guide/12-events.md#与业务写入同提交) |
| CancellableTransaction、TransactionTimeoutOptions、TimeoutPhase、RollbackConfirmation、RollbackHandle、TimedTransactionError | `transaction_for` 按 `TransactionTimeoutOptions` 限时执行整笔事务，超时返回 `TimedTransactionError`（含 `TimeoutPhase` 与可 `.await` 的 `RollbackHandle`）。自管事务用 `CancellableTransaction`，语句 `timeout_at` 超时后调 `cancel_and_rollback` 取消在途 SQL 并回滚。结果为 `RollbackConfirmation`（`Confirmed` / `TimedOut` / `Isolated`），后两种的连接直接丢弃，不回池 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#带超时的事务取消与回滚确认) |
| TxRetryConfig | `with_tx_retry_with_config` 的事务冲突退避重试配置（最大尝试次数、初始退避与最大退避），仅在 `is_retryable_tx_conflict` 认定的死锁、写冲突、锁等待超时或 SQLite BUSY/LOCKED 时回滚重放 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#事务与冲突重试) |
| WorkerLease、WorkerLeaseStore、LeaseRenewer | 基于数据库服务端统一时钟的分布式后台任务租约原语，提供 `acquire`、`renew`、`verify_owned`、`verify_owned_for_update`（事务内 `FOR UPDATE` 行锁）、`spawn_renewer` 后台续租守卫、`release` 与单调递增 `fencing_token`；释放仅将过期时间置 `0` 而不删行以防 ABA | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#分布式任务租约) |
| database_backend_unsupported | 当前数据库驱动不支持某项特性时，SeaORM `DbErr::BackendNotSupported` 转换出的 500 `AppErr` 错误码（分类为确定未执行的 `Settled`，区别于结果未知的 `Indeterminate`） | [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| database.read_connection、AppCtxDatabase::read_db | 读写分离从库入口：配置 `database.read_connection` 后调 `ctx.read_db()?` 走只读从库；同一 HTTP 请求一旦调过主库 `ctx.db()` 后会自动切回主库，防止主从延迟导致读不到刚写的数据 | [SeaORM 读写分离](../../crates/plugins/docs/SEAORM.md#读写分离) |
| DatabaseCapability、SqlDialect、ErrorCause | 数据库插件运行时元信息：`SeaOrmPlugin` 启动后发布 `DatabaseCapability` 供业务代码通过 `ctx.db_dialect()?` 查询当前 `SqlDialect`（PG/MySQL/TiDB/SQLite）；`ErrorCause` 提取脱敏后的 `DbErr` 故障原因供日志记录 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#state-与-lifecycle) |
| db_of、ctx.transaction、transaction_of、AsConnection | 多数据库连接池与自动重试事务：`ctx.db()?` 取主库 `DatabaseConnection`，`ctx.db_of("analytics")?` 从 `NamedConnections` 取具名库（均实现 `AsConnection`）；`ctx.transaction`（及 `transaction_of`）在遇到死锁时自动重跑事务闭包 | [关系数据库教程](../guide/05-database.md#事务第二个数据库与乐观锁) |
| DEFAULT_INSERT_CHUNK_SIZE、DEFAULT_QUERY_IN_CHUNK_SIZE、DEFAULT_PRUNE_BATCH_SIZE、DEFAULT_PRUNE_PAUSE、DEFAULT_MAX_SINGLE_BATCH_DURATION、DEFAULT_SLOW_BATCH_DURATION、DEFAULT_SLOW_BATCH_WINDOW、DEFAULT_SLOW_BATCH_THRESHOLD、DEFAULT_SOFT_BACKOFF | SeaORM 分批读写清理与 `BackfillGuard` 保守默认参数常量 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#state-与-lifecycle) |
| Encrypted、db rekey | 数据库字段透明加密类型：SeaORM 实体列类型写为 `Encrypted<T>` 即可在入库时用 `app.key` 自动加密；更换主密钥后运行 `./app db rekey` 批量重加密存量数据 | [SeaORM 加密列](../../crates/plugins/docs/SEAORM.md#加密列) |
| Factory、TestDatabase | 数据库集成测试工具：`Factory` 为实体定义测试假数据模板并批量造数据；`TestDatabase::create` 为每个并发测试自动创建独立临时库并在跑完后自动删库 | [SeaORM 测试数据](../../crates/plugins/docs/SEAORM.md#测试数据) |
| Found、FoundOf、FoundWithTrashed、FoundWithTrashedOf、RouteBinding、DatabaseConnectionName | 按路径里的主键查库的提取器：实体实现 `RouteBinding` 后，handler 参数写 `Found(row): Found<Entity>` 就能拿到记录，不存在自动回 404。要含软删除行用 `FoundWithTrashed`。查具名数据库用 `FoundOf<Entity, C>` / `FoundWithTrashedOf<Entity, C>` 配合 `DatabaseConnectionName` | [路由模型绑定](../../crates/plugins/docs/SEAORM.md#路由模型绑定) |
| insert_many_chunked、query_in_chunks、prune_in_batches、PruneOptions、PruneReport | SeaORM 分批写入、分片查询与限速批量清理，默认批次偏小，防止共用 TiDB 过载 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#state-与-lifecycle) |
| lock_version、database_version_conflict | 数据库乐观锁：实体加 `#[kxed::lock_version]` 与 `lock_version: i64` 列后，调用 `update_checked` 更新时若发现数据已被他人抢先修改，立即返回 409 `database_version_conflict` 防止覆盖 | [乐观锁教程](../guide/05-database.md#事务第二个数据库与乐观锁) |
| on_conflict_update | 多租户实体的安全 Upsert 方法：`Entity::insert(&ctx, model)?.on_conflict_update(..)` 在主键或唯一索引冲突时自动校验既有行是否属于当前租户，不会覆盖其他租户的数据 | [SeaORM 读写规则](../../crates/plugins/docs/SEAORM.md#读写规则) |
| render_create_index | 生成独立的 `CREATE INDEX` 语句。索引注释只写入 MySQL 和 TiDB | [表与索引注释](../../crates/plugins/docs/SEAORM.md#表与索引注释) |
| SeaOrmMigrations、MigrationLock、load_app_migration_models、app_pending_migrations、registered_plugin_migrations、is_registered_plugin_migration | `SeaOrmPlugin::migrate::<M>(lock)` 注册迁移后发布 `SeaOrmMigrations`，可查每步 `MigrationState`、`pending`、`app_status`、`plugin_migration_names`，回滚报错为 `RollbackError`。多节点同时启动时靠分布式锁 `MigrationLock`（持锁事务为 `SerializedMigration`）串行迁移。插件与应用共用迁移元表时，`load_app_migration_models`/`app_pending_migrations` 自动滤掉已注册的插件迁移 | [迁移与演示数据教程](../guide/06-migrations.md) |
| Seeder | 开发与演示环境初始化测试数据的接口：实现 `Seeder::run(seed: &Seed)` 并用 `SeaOrmPlugin::new().seed::<DemoSeeder>()` 注册（主库为 `Seeders`，具名库为 `NamedSeeders`，对应具名迁移 `NamedMigrations`），运行 `./app db seed` 在单事务内安全灌入数据 | [演示数据教程](../guide/06-migrations.md#演示数据) |
| TenantInsert | 多租户表 `Entity::insert(&ctx, model)?` 返回的插入构建器，自动填入当前租户 ID，冲突时只更新本租户的行 | [SeaORM 读写规则](../../crates/plugins/docs/SEAORM.md#读写规则) |
| TenantInsertMany | 多租户表批量插入 `Entity::insert_many(&ctx, models)?` 的返回构建器，用法同 `TenantInsert` | [SeaORM 读写规则](../../crates/plugins/docs/SEAORM.md#读写规则) |
| TenantUpdateMany | 多租户表批量更新 `Entity::update_many(&ctx, ..)?` 的返回构建器，强制自动附带当前租户 `WHERE` 过滤条件 | [SeaORM 读写规则](../../crates/plugins/docs/SEAORM.md#读写规则) |
| TiDbMigrationTarget、TiFlashOutcome、ColumnCommentExt、index_exists、drop_index_if_exists、reject_duplicates、ensure_index、ensure_index_with_comment、build_mysql_add_index_ddl、DEFAULT_DUPLICATE_SAMPLE_LIMIT | 选择迁移目标、读取 TiFlash 结果、设置列注释。索引方面可跨方言探测和删除、建唯一键前查重、带注释重建 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#state-与-lifecycle) |
| TiDbTableOptions、TiDbTtl、RangePartition、RangeBound | 指定 TiDB 表属性、过期策略和范围分区 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#state-与-lifecycle) |
| TiDbSessionPresetConfig、TiDbSessionPresetFailurePolicy | TiDB 专用具名连接池的可选会话预设：建连与重连时设置 `READ COMMITTED` 并读回校验，不改库全局变量。公平锁变量无权限或不存在时只预设隔离级别。校验失败时，`Reject` 拒绝连接入池，`Fallback` 告警并退回逐笔设置 | [SeaORM plugin](../../crates/plugins/docs/SEAORM.md#tidb-专用连接池会话预设) |
| Translatable | SeaORM 泛型多语言 JSON 字段包装类型：`Translatable<T>` 以语言标签为键存为数据库 JSON 列，支持按 BCP 47 标签链式回退读取本地化内容 | [SeaORM 文档](../../crates/plugins/docs/SEAORM.md) |
| <a id="db-identity"></a>库身份 | 在调用 `.within(&txn)` 同事务写任务或账户前，框架用来核对「当前传入的事务与目标表确实连着同一个物理数据库实例」的底层校验机制 | [事务内接纳](../../crates/runtime/docs/TASK-STORAGE.md#事务内接纳) |

#### 检索与数据处理

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AnalyticsQuery、AnalyticsRows、RawQuery | 检索插件的聚合分析接口。`AnalyticsQuery` 可设维度 `Dimension`、时间桶 `Interval`、指标 `Metric`、过滤 `Having`（`Comparison`：`Eq`/`Gt`/`Gte`/`Lt`/`Lte`）与排序 `AnalyticsOrder`，返回带 `ColumnMeta`（`ColumnRole`）的 `AnalyticsRows`。`RawQuery` 执行受限只读 SQL | [search README](../../crates/plugins/docs/SEARCH.md#原生只读-sql) |
| AsyncSpreadsheetRunner、AsyncImportRequest、AsyncImportOutcome、AsyncExportRequest、AsyncExportOutcome、SpreadsheetJobProgress、SpreadsheetJobNotification | 异步大文件表格任务：`AsyncSpreadsheetRunner` 执行 `AsyncImportRequest` / `AsyncExportRequest` 并产出 `AsyncImportOutcome` / `AsyncExportOutcome`，通过 `SpreadsheetJobProgress` 与 `SpreadsheetJobNotification` 上报进度和完成通知 | [spreadsheet README](../../crates/plugins/docs/SPREADSHEET.md) |
| BatchIngestPlugin、BatchIngestConfig、BatchIngestBackendKind、BatchIngestCapability、AppCtxBatchIngest、BatchIngestService、BatchIngester、BatchIngestMetricsSnapshot、BatchIngestError | 把高频写入攒成批再落库的插件。注册 `BatchIngestPlugin`（配置 `BatchIngestConfig`、`BatchIngestBackendKind`、能力 `BatchIngestCapability`）后，经 `AppCtxBatchIngest` 取 `BatchIngestService` / `BatchIngester` 入队。指标为 `BatchIngestMetricsSnapshot`，错误为 `BatchIngestError` | [batch-ingest README](../../crates/plugins/docs/BATCH-INGEST.md) |
| BatchPipelineSpec、BatchPipelineOptions、BackpressurePolicy、BatchSink、BatchOutcome、BatchItemOutcome、BatchFlushError、BatchRecordCodec、JsonRecordCodec、BatchDeadLetterSink、DeadLetterKind、DeadLetterReason | 用 `BatchPipelineSpec`、`BatchPipelineOptions`、`BackpressurePolicy` 与 `DeadLetterPolicy` 声明攒批管道，编解码用 `BatchRecordCodec`（`JsonRecordCodec`）。`BatchSink` 写出整批，可用 `BatchOutcome::Partial` 逐条回 `BatchItemOutcome`，失败返 `BatchFlushError`。无法处理或重试耗尽的条目交 `BatchDeadLetterSink`（`DeadLetterKind`、`DeadLetterReason`） | [batch-ingest README](../../crates/plugins/docs/BATCH-INGEST.md) |
| DatabaseEngine、MemoryEngine、ElasticsearchEngine、OpenSearchEngine、ClickHouseEngine、MeilisearchEngine、TypesenseEngine、LakeEngine | 全文检索与分析插件的各后端实现（统一实现 `SearchEngine`）：包含零外部依赖的 `DatabaseEngine` / `MemoryEngine`，外部搜索引擎（配 `ElasticsearchOptions`、`OpenSearchOptions`、`ClusterAuth`、`Refresh`、`ClickHouseOptions`），以及只读数据湖 `LakeEngine`（配 `LakeTable`、`TextMatch`） | [search README](../../crates/plugins/docs/SEARCH.md#引擎) |
| DiskSpoolPipeline、DiskSpoolOptions、DiskSpoolMode、DiskSpoolRecord、DiskSpoolMetricsSnapshot、BatchDeliveryMode、JsonlDiskSpool、JsonlRecoveryReport、SqliteDiskSpool | 把攒批数据先存到本地磁盘的后端。可选合并提交的 JSONL 文件（`JsonlDiskSpool`、`JsonlRecoveryReport`），或 SQLite WAL（`SqliteDiskSpool`）。积压超过水位时从 `BatchDeliveryMode::Live` 切到 `Backfill`，回落后切回 | [batch-ingest README](../../crates/plugins/docs/BATCH-INGEST.md) |
| FactFeed、SourceFacts、FactSourceSpec、FactPageOptions、FactPage、FactRecord、FactCountEntry、SinceCursor | 预聚合水位线事实流：`FactFeed`（内置 `SourceFacts` 按 `FactSourceSpec` 注册多张源表）按 `FactPageOptions` 与 `SinceCursor` 翻页输出 `FactPage`（含 `FactRecord`）及按日计数 `FactCountEntry` | [rollups README](../../crates/plugins/docs/ROLLUPS.md) |
| ImportMode、ImportOptions、ImportReport、ImportRowError、ImportedRow、RawRow、MappedRow、RowMapper、FieldIssue、HeaderResolution、ReceiptColumns、BatchApplyOutcome | 表格导入流水线与回执：按 `ImportMode` / `ImportOptions` 与 `HeaderResolution` 解析 `RawRow`，经 `RowMapper` 产出 `MappedRow` / `ImportedRow`（字段错 `FieldIssue`、行错 `ImportRowError`、回执列 `ReceiptColumns`），分批返回 `BatchApplyOutcome` 与 `ImportReport` | [spreadsheet README](../../crates/plugins/docs/SPREADSHEET.md) |
| RedisStreamPipeline、RedisStreamTransport、FredStreamTransport、RedisStreamEnvelope、RedisStreamEntry、RedisAutoClaimReply、RedisBatchAddOutcome | 攒批 Redis Streams 持久化后端：`RedisStreamPipeline` 借 `RedisStreamTransport`（默认 `FredStreamTransport`）原子批量入队（返 `RedisBatchAddOutcome`）并读写 `RedisStreamEnvelope` / `RedisStreamEntry`，消费者崩溃后经 `RedisAutoClaimReply` 接管挂起消息 | [batch-ingest README](../../crates/plugins/docs/BATCH-INGEST.md) |
| RollupClock、SharedRollupClock、SystemRollupClock、UtcDay、RollupDayValue、ReportCutoff | 预聚合时钟与报表水位线：`RollupClock`（共享 `SharedRollupClock`、默认 `SystemRollupClock`）与 `UtcDay` / `RollupDayValue` 驱动刻度推进；`ReportCutoff` 缓存发布水位线并提供截断与结果缓存 | [rollups README](../../crates/plugins/docs/ROLLUPS.md) |
| RollupKey、RollupSlice、RollupMeasures、RollupRow、RollupSpec、RollupSource、RollupSourceSpec、WatchedTableRule | 预聚合强类型声明契约：`RollupSpec` 绑定派生的 `RollupKey`、`RollupSlice`、`RollupMeasures`（行载体 `RollupRow`），通过 `RollupSource` / `RollupSourceSpec` 与 `WatchedTableRule` 声明来源表游标和监视列 | [rollups README](../../crates/plugins/docs/ROLLUPS.md) |
| RollupsPlugin、RollupsConfig、RollupsGuardMode、RollupsCapability、AppCtxRollups、Rollups、RollupEngine、RollupError、UnmarkedSourceWriteError | 增量预聚合插件与句柄：注册 `RollupsPlugin`（`RollupsConfig`、`RollupsGuardMode`、`RollupsCapability`）后经 `AppCtxRollups` 取 `Rollups` 驱动 `RollupEngine`（错误 `RollupError`，漏打标拦截为 `UnmarkedSourceWriteError`） | [rollups README](../../crates/plugins/docs/ROLLUPS.md) |
| RollupStore、WindowRow、MarkRow、DoneDays、RollupWriteLock、WriteLockGuard | 预聚合账本存储与写锁：`RollupStore` 管理水位线行 `WindowRow`、切片标记行 `MarkRow` 与完成日集合 `DoneDays`，并通过 `RollupWriteLock` / `WriteLockGuard` 串行化跨实例写提交 | [rollups README](../../crates/plugins/docs/ROLLUPS.md) |
| SeaOrmImporter、SeaOrmImportCtx、SeaOrmImportStrategy、SeaOrmRowBinder、SeaOrmFindFuture、XlsxExportFormat、XlsxImportFormat | 表格数据库与 Fly 集成：`SeaOrmImporter`（`SeaOrmImportCtx`、`SeaOrmImportStrategy`、`SeaOrmRowBinder`、`SeaOrmFindFuture`）将行批量写入 SeaORM；`XlsxExportFormat` / `XlsxImportFormat` 为 Fly 后台注入 XLSX 读写能力 | [spreadsheet README](../../crates/plugins/docs/SPREADSHEET.md) |
| Searchable | 让数据库实体支持全文检索与聚合分析的 trait：实现 `Searchable` 声明索引字段与文档结构，每次检索自动带上多租户与权限过滤条件 `Scope` | [search README](../../crates/plugins/docs/SEARCH.md#接入) |
| SearchEngine、AnalyticsEngine、IndexWriter | 检索引擎的能力分层 trait：基础 `Engine`（含 `EngineCapabilities`）之上分全文检索 `SearchEngine`、聚合分析 `AnalyticsEngine` 与索引写入 `IndexWriter`（写入操作 `IndexOperation` 返回 `OperationOutcome`；按配置选出的实例为 `ConfiguredSearchEngine`，如 `DatabaseEngine`） | [search README](../../crates/plugins/docs/SEARCH.md#引擎) |
| SearchPlugin、Search | 全文检索插件与查询句柄：注册 `SearchPlugin` 后调 `ctx.search()?` 获取 `Search`（索引定义为 `IndexSchema` / `FieldType`，分页上限 `SearchLimits`，外部搜索引擎故障返 `SearchError::Unavailable`，不影响就绪探针） | [search README](../../crates/plugins/docs/SEARCH.md#接入) |
| SearchRequest、SearchHits、SearchPage | 一次全文检索的请求与回表结果：`SearchRequest` 组合关键词、`Filter`（`Eq`/`In`/`Range` + `FilterValue`）与 `Sort`（`SortOrder`：`Asc`/`Desc`），引擎先返回主键列表 `SearchHits`（带命中总数 `Total`：`Exact`/`AtLeast`/`Unknown`），再回主库查出完整业务行 `Hydrated` / `SearchPage` | [search README](../../crates/plugins/docs/SEARCH.md#接入) |
| SnapshotBackend、SnapshotSession、SnapshotCtx、SnapshotUsage、SnapshotUsageCollector、NoopSnapshotUsageCollector、WriteGuard、GuardedConnection、GuardedTransaction | 预聚合一致快照与写入护栏：`SnapshotBackend` 开启 `SnapshotSession` / `SnapshotCtx` 并经 `SnapshotUsageCollector`（默认 `NoopSnapshotUsageCollector`）采 `SnapshotUsage`；`WriteGuard` 借 `GuardedConnection` / `GuardedTransaction` 检查源表写入 | [rollups README](../../crates/plugins/docs/ROLLUPS.md) |
| SpreadsheetPlugin、SpreadsheetConfig、SpreadsheetCapability、AppCtxSpreadsheet、SpreadsheetError、TabularFormat、TabularSchema、TabularSheet、ColumnSpec、ColumnFormat、CellValue | 电子表格导入导出插件：`SpreadsheetPlugin` 注入 `SpreadsheetConfig` 与 `SpreadsheetCapability`（经 `AppCtxSpreadsheet` 读取，错误 `SpreadsheetError`）；以 `TabularFormat`、`TabularSchema`、`TabularSheet`、`ColumnSpec`、`ColumnFormat` 与 `CellValue` 描述表结构 | [spreadsheet README](../../crates/plugins/docs/SPREADSHEET.md) |
| StreamingExport、ExportOptions、ExportSheet、CursorPage、ExportAuditEvent、TransferDispatchMode | 同步流式表格导出与分流：`StreamingExport` 按 `ExportOptions`、`ExportSheet` 与 `CursorPage` 游标分页输出并发出 `ExportAuditEvent`；`TransferDispatchMode` 决定同步直出还是转异步后台 | [spreadsheet README](../../crates/plugins/docs/SPREADSHEET.md) |
| TabularReader、TabularWriter、TabularReadOptions、TabularWriteOptions、CsvReader、CsvWriter、CsvOptions、XlsxReader、XlsxWriter、XlsxOptions、ZipInspection、TemplateOptions | 同步表格编解码器：统一读写 `TabularReader` / `TabularWriter`（`TabularReadOptions` / `TabularWriteOptions`）封装 `CsvReader`、`CsvWriter`（`CsvOptions`）与 `XlsxReader`、`XlsxWriter`（`XlsxOptions`、`ZipInspection` 压缩检查及 `TemplateOptions` 模板生成） | [spreadsheet README](../../crates/plugins/docs/SPREADSHEET.md) |
| TickReport、WorkReport、RollupWorkKind、CheckReport、RollupsStatusSnapshot、RollupStatusEntry | 预聚合运行与诊断报告：`TickReport` 汇报单轮刻度写入，`WorkReport` 汇报 `RollupWorkKind` 按天任务，`CheckReport` 汇报只读校验漂移，`RollupsStatusSnapshot` / `RollupStatusEntry` 汇总各表状态 | [rollups README](../../crates/plugins/docs/ROLLUPS.md) |

#### 缓存与存储

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AppCtxCache、AppCtxDatabase、AppCtxList、AppCtxObjectStore、AppCtxRedis、AppCtxSearch | `prelude` 按已开启的功能引入缓存、数据库、列表、对象存储、Redis 和搜索扩展 | [插件清单](../../crates/plugins/docs/README.md) |
| Cache、run_exclusive、CacheLock、CacheLockRenewal、try_lock、SqlCacheStore、cache_migrations | 缓存与分布式锁句柄，由 `CachePlugin` 提供，用 `ctx.cache()?` 取得（键值类型 `CacheKey`、`CacheValue`，内存用量 `CacheUsage`，错误 `CacheError`）。`run_exclusive` 让一段代码跨节点互斥执行，底层是 `try_lock`、`CacheLock` 与后台续租的 `CacheLockRenewal`。`cache-sql` feature 下提供 `SqlCacheStore` 与 `cache_migrations()` | [cache README](../../crates/plugins/docs/CACHE.md#cache-句柄) |
| CooldownDeduper | 用 `Cache` 的 `cooldown()` 创建冷却窗口，在一段时间内抑制同一事件重复触发，可用 `with_namespace` 隔离业务。`try_acquire(key, cooldown)` 占用窗口，`remaining(key)` 查剩余时间，`clear(key)` 提前解除。跨进程去重要选共享 Redis 或 SQL，进程内缓存只约束本机实例 | [缓存](../../crates/plugins/docs/CACHE.md) · [Redis 后端](../../crates/plugins/docs/REDIS.md#分布式锁与冷却去重) |
| ObjectStorePlugin、ObjectStoreClient、SignedUrlOptions、VersionedDeleter | 对象存储插件，兼容 AWS S3 / MinIO / R2 与本地磁盘。注册 `ObjectStorePlugin` 后用 `ctx.object_store()?` 取 `ObjectStoreClient`，按 `ObjectPath` 读写、列举（`ObjectPage`）、签发预签名 URL（`SignedUrlOptions`）或按版本原子删除（`VersionedDeleter`）。大文件用 `ObjectReader` / `ObjectWriter` 流式分段传输，报错为 `ObjectStoreError` | [object-store README](../../crates/plugins/docs/OBJECT-STORE.md#用法) |
| RedisError、redis_error_of | Redis 命令失败的错误枚举：命令确定没执行是 `Unavailable`，可能已执行是 `Indeterminate`，命令写错是 `Rejected`，空值是 `NotFound`。在 HTTP handler 中用 `.map_err(redis_error_of)?` 转为 `AppErr`（连接池见 `RedisPlugin`） | [Redis plugin README](../../crates/plugins/docs/REDIS.md#在-handler-里执行命令) |
| RedisPlugin、AppCtxRedis、RedisPool | 共享 Redis 连接池插件。配置 `redis.url` 并注册 `RedisPlugin` 后，缓存、会话和限流都可用它存数据。业务代码通过 `ctx.redis()?`（`AppCtxRedis`）拿到 `RedisPool`，直接执行 Redis 命令（报错见 `RedisError`） | [Redis plugin README](../../crates/plugins/docs/REDIS.md#state-与-lifecycle) |
| BroadcastBus、AppCtxBroadcast、BroadcastEvent、BroadcastChannelName、BroadcastSubscribeOptions、BroadcastSubscription、RawBroadcastSubscription、BroadcastError | 同应用多副本跨进程广播通道：通过 `ctx.broadcast()` 向全部在线 `web`/`worker` 副本推送实时消息与缓存失效事件（断线重连发出 `Reconnected`，无 Redis 自动降级进程内广播） | [全副本跨进程广播](../../crates/plugins/docs/REDIS.md#全副本跨进程广播broadcastbus) |
| S3ClientPool、MediaKind、MediaProbe、sniff_media、probe_image_dimensions、classify_media_kind | `S3ClientPool` 按桶或租户缓存 S3 客户端，数量有上限，按 LRU 淘汰。`sniff_media`、`probe_image_dimensions` 与 `classify_media_kind` 只读文件头就能判断 MIME 和图片宽高，不解码整张图（结果类型 `MediaProbe`、`MediaKind`） | [object-store README](../../crates/plugins/docs/OBJECT-STORE.md) |
| SlotLeasePool、SlotLeaseOptions、SlotLease、SlotLeaseReleaseReason、SlotPoolHeartbeat、SlotLeaseError、SlotLeaseStore、SlotLeaseFuture、MemorySlotLeaseStore、RedisSlotLeaseStore | 让多个节点分担固定数量的外部连接或分片：`0..N` 号槽位按租约分配，每个节点最多持有 `ceil(N / alive)` 个，多出的让出。续租失败时在租约到期前主动断开，节点失联后由其他节点接管，写结果时用 `epoch` 挡住旧持有者。内置内存与 Redis/Valkey 两种 `SlotLeaseStore` | [Redis plugin README](../../crates/plugins/docs/REDIS.md#state-与-lifecycle) |
| SortedSet、Cache::sorted、sorted_in、compare_and_swap | 排行榜有序集合与原子 CAS：`Cache::sorted` 返回 `SortedSet`（内存与 Redis 语义一致，适合实时榜单）；`compare_and_swap` 实现带期望值的条件更新 | [cache README 的有序集合](../../crates/plugins/docs/CACHE.md#有序集合) |
| TaggedCache、Cache::tags、get_or_compute_stale、touch | `Cache::tags` 返回 `TaggedCache`，可按业务标签批量失效。`get_or_compute_stale` 先返回旧值，再在后台刷新。`touch` 顺延过期时间 | [cache README](../../crates/plugins/docs/CACHE.md#cache-句柄) |
| TusService、TusConfig、TusHooks、TusCreateRequest、TusCompletedUpload、TusSession、TusSessionLock、TusSessionStore、CacheTusSessionStore、TusSweepReport、TusError | TUS 1.0 断点续传服务端（`object-store-tus` feature），文件存入 `ObjectStoreClient`。`TusService` 按 `TusConfig` 与 `TusHooks` 校验 `TusCreateRequest`，用 `TusSessionStore`（默认 `CacheTusSessionStore` + `TusSessionLock`）保存进度 `TusSession`，传完交付 `TusCompletedUpload`。`sweep_expired` 清理孤儿分片并返回 `TusSweepReport`，报错为 `TusError` | [object-store README](../../crates/plugins/docs/OBJECT-STORE.md) |
| 对象存储具名 disk | 在默认存储之外配置的多个独立存储盘（`object_store.disks.<name>.*`），代码中调 `ctx.object_store_of(name)?` 取用，支持单独设目录前缀或设为只读（写只读盘返 `ObjectStoreError::ReadOnly`） | [具名存储](../../crates/plugins/docs/OBJECT-STORE.md#具名存储) |
| 对象存储合并结局未知 | 分片上传最后一步 `ObjectWriter::finish` 合并超时返回的 `ObjectStoreError::CommitUnknown`（504，`FailureClass::Indeterminate`），此时存储端可能已合并成功，框架会在后台自动尝试清理未完成的残片 | [分段读写](../../crates/plugins/docs/OBJECT-STORE.md#分段读写) |
| 对象存储图片变体 | 自动生成图片缩略图的能力：调 `ObjectStoreClient::variant(path, &VariantSpec)` 按指定尺寸、缩放模式（`VariantFit::{Contain, Cover}`）、质量与格式（PNG/JPEG/WebP）经 Singleflight 去重生成缩略图写回存储（非合法图片或超尺寸返 422 `ObjectStoreError::InvalidImage`） | [图片变体](../../crates/plugins/docs/OBJECT-STORE.md#图片变体) |
| 对象存储本机目录 | 配置 `object_store.local.root` 启用的本地文件夹对象存储后端，API 与 S3 一致，适合本地开发或挂载了共享网络盘的部署 | [object-store README](../../crates/plugins/docs/OBJECT-STORE.md#本机目录与内存存储) |
| 对象存储镜像 | 为具名存储盘配置 `mirror_to` 开启的同步双写备份：写完主盘后自动同步写往备盘，备盘失败时按 `ObjectStoreMirrorPolicy` 返回 `ObjectStoreError::Mirror`（500）或仅打告警 | [对象存储镜像](../../crates/plugins/docs/OBJECT-STORE.md#镜像) |

#### 任务与定时调度

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AfterTrigger、AtTrigger、InstanceTrigger、TriggerError | 后台任务的触发时间设置：`InstanceTrigger` 支持立即执行 `Now`、指定绝对时刻 `At(AtTrigger)` 或延迟一段时间 `After(AfterTrigger)`（不合法返 `TriggerError`；定时计划用 `CronSchedule`，运行时查来源用 `TaskOrigin`） | [TASK 第 5 节](../../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence) |
| aliases | 任务与持久事件重命名兼容属性：改名时加 `#[task(aliases = ["OldName"])]`，让数据库里未跑完的旧名字记录仍能找到新函数 | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |
| attempt | 后台任务的第几次执行尝试，每次失败重试或节点崩溃接管时递增，防止旧节点迟到的结果覆盖当前执行 | [TASK 第 4 节](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等) |
| BatchProgress | Map / MapReduce 批量父子任务的实时进度快照：`handle.progress().await?` 返回 `Option<BatchProgress>`（普通 `Normal` 任务或纯内存模式返回 `None`） | [TASK 第 3 节](../../crates/runtime/docs/TASK.md#3-normalmap-和-mapreduce) |
| CommitUnknown | 提交后台任务时数据库网络超时导致「不确定是否写入成功」的错误（带候选 `TaskId`，HTTP 返回 504），客户端应拿原幂等键重试或按 ID 查询确认 | [TASK 第 7 节](../../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability) |
| CronMisfire、CronOverlap | 定时任务的两个防事故策略：`CronMisfire` 控制停机恢复后错过的班次是否补跑，`CronOverlap` 控制上一班还没跑完时下一班是否跳过或排队 | [Cron 教程](../guide/11-cron.md#停机积压与重叠) |
| CronSchedule、CronHandle、occurrence | 定时任务计划与执行班次：`CronSchedule`（实现 `IntoCronSchedule`，唯一标识 `CronScheduleId`）注册后返回控制句柄 `CronHandle<T>`（取消返 `CronCancelOutcome`）；每次到点触发产生一条带 `CronOccurrenceId` 的 `CronOccurrence`（翻页游标 `CronOccurrenceCursor`） | [TASK 第 5 节](../../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence) |
| CronScheduleInfo、CronSchedulePage、CronScheduleRow | 定时计划运维查询与错误类型：`TaskService` 查询计划返回 `CronScheduleInfo` 或分页 `CronSchedulePage`（行类型 `CronScheduleRow`，ID 入参 `IntoCronScheduleId`）；细分错误含 `CronScheduleError`、`CronLookupError`、`CronReadError`、`CronControlError`、`CronTriggerError`、`CronReconcileError`、`ParseCronScheduleIdError`、`ParseCronOccurrenceIdError` | [Cron 教程](../guide/11-cron.md) |
| encrypted（Task 输入加密） | 后台任务敏感参数加密属性：标注 `#[task(encrypted)]` 后，任务入参在写入数据库或 Redis 前自动经 `Crypto` 加密成密文，工作节点领取后才在内存解密 | [后台任务教程](../guide/10-tasks.md#声明参数与改名) |
| exclusive（互斥键）、ExclusivePolicy | 后台任务的跨节点互斥锁：标 `#[task(exclusive = "user:{id}")]` 或提交时调 `.exclusive(key)`（封装为 `Exclusive`）。同一时刻全集群同键任务最多跑一条，后来者按 `ExclusivePolicy` 排队（`Queue`）或跳过（`Skip`） | [后台任务教程](../guide/10-tasks.md#去重与并发限制) |
| Expired | 持久化任务执行完已超过 `tasks.results.ttl` 保留期、即将被物理清理的过渡状态，此时读取结果返回 HTTP 410 以区分「从未存在（404）」 | [TASK 第 2 节](../../crates/runtime/docs/TASK.md#2-taskidhandle状态和结果) |
| failed（失败钩子）、then、catch | 后台任务的善后回调与编排链：`NormalTask` 实现 `failed` 方法可在任务最终 `Failed` 或进死信后做补偿；提交时链式调用 `.then(next)` 与 `.catch(fallback)` 编排串行任务流 | [失败钩子与任务链](../guide/10-tasks.md#失败钩子与任务链) |
| global_concurrency、rate、TaskRate | 全集群共享的后台任务速率与并发上限：写 `#[task(rate = "60/1m", global_concurrency = 2)]`（速率类型 `TaskRate`），所有节点合计每分钟最多启动 60 条且同时最多跑 2 条 | [后台任务教程](../guide/10-tasks.md#去重与并发限制) |
| key（Task） | 后台任务涉及的两类键：一类是框架按任务名自动算出的 64 位数字标识 `TaskSpec::KEY`，另一类是业务传入的防重/排队字符串键（如幂等键、唯一键、互斥键、子任务 `ChildKey`、亲和键，区别见[多义词](#key)） | [TASK 第 1 节](../../crates/runtime/docs/TASK.md#1-封闭类型和声明) |
| kind（wire 与 Task 存储） | 框架底层内部使用的数字消息类别编号（Fabric 帧头保留 `0..=33`，Task 存储表的 `kind` 列存放 64 位声明哈希键），业务代码无需接触 | [Task 存储协议](../../crates/runtime/docs/TASK-STORAGE.md) |
| Lost | 后台任务的异常终态之一，表示执行该任务的节点崩溃失联且超出最大接管恢复次数 | [TASK 第 2 节](../../crates/runtime/docs/TASK.md#2-taskidhandle状态和结果) |
| MapReport、MapChildOutcome、ChildOutcomeOf | 批量分片任务的汇总结果类型：`MapTask` 返回子任务成功失败计数表 `MapReport`；`MapReduceTask` 的汇总阶段逐条接收 `MapChildOutcome`（泛型别名 `ChildOutcomeOf<C>`，带 `ChildKey` 与 `TaskOutcome`；拆分期重名报 `MapEmitError`） | [TASK 第 3 节](../../crates/runtime/docs/TASK.md#3-normalmap-和-mapreduce) |
| NormalTask | 最常用的单条后台任务 trait：在输入结构体上写 `#[task]` 并实现 `NormalTask::run(self, ctx: &TaskCtx)` 即可（拆分子任务请用 `MapTask` 或 `MapReduceTask`；内部装箱 future 为 `TaskFuture`） | [后台任务教程](../guide/10-tasks.md) |
| submit_all | 批量提交同类型任务。内置 SQL 和 Redis 整批接纳，内存模式逐条接纳。提交成功后仍可能有个别任务执行失败 | [后台任务教程](../guide/10-tasks.md#提交与结果) |
| TaskAffinity | 让后台任务优先路由到指定 Resident 所在节点执行的亲和提示：提交任务时加 `.affinity(TaskAffinity::new(R::NAME, key)?)`，减少跨机器网络跳转 | [TASK 第 7 节](../../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability) |
| TaskCtx、MapCtx、ReduceCtx、CancellationToken | 后台任务上下文。`TaskCtx` 可查来源 `TaskOrigin`、存检查点 `checkpoint`、推迟执行 `snooze_for`，滚动发布前用 `is_draining`、`drain_token`、`yield_for_handoff` 配合排空和交接。分片用 `MapCtx`/`ReduceCtx`，外部取消绑 `CancellationToken` | [TASK 第 3 节](../../crates/runtime/docs/TASK.md#3-normalmap-和-mapreduce) |
| TaskHandle、Submit、TaskStatus、TaskOutcome | `ctx.submit(task)` 返回可链式配参的 `Submit`，`.await` 后拿到带 `TaskId` 的 `TaskHandle<T>`。用它查 `TaskStatus`（`Queued`/`Running`/`Succeeded`/`Failed`/`Dead` 等），或等待最终 `TaskOutcome`（含 `Cancelled`/`DeadlineExceeded`/`Lost`，别名 `TaskResult`）。`cancel()` 返 `CancelOutcome`，来不及取消时为 `TooLate` | [后台任务教程](../guide/10-tasks.md#提交与结果) |
| TaskIdentity | 可安全序列化进后台任务参数的用户身份快照：在 HTTP 请求里调 `identity.for_task()` 生成 `TaskIdentity`，任务异步执行时用 `ctx.auth().authorize_as` 代发起人鉴权 | [对象级授权教程](../guide/07-auth.md#对象级授权) |
| TaskInfo、TaskBacklog、TaskDrainStatus、DeadCensus、PendingCancelReport | 后台任务运维巡检数据结构：`TaskService` 提供通用查询与预排空控制，对应单条详情 `TaskInfo`、积压统计 `TaskBacklog`、预排空状态 `TaskDrainStatus`（`begin_task_drain` / `task_drain_status`）、死信统计 `DeadCensus` 与批量取消报告 `PendingCancelReport` | [TaskService 接入](../../crates/runtime/docs/TASK-STORAGE.md#taskservice-接入) |
| TaskLookupError、TaskStatusError、ResultReadError、TaskControlError | 按 ID（`IntoTaskId` / `TaskId`）查找任务报 `TaskLookupError`（`InvalidId`/`NotFound`/`OwnerUnavailable`/`Storage`），ID 格式错返 `ParseTaskIdError`，子键 `ChildKey` 不合法返 `TaskKeyError`。查状态报 `TaskStatusError`，取结果报 `ResultReadError`（`ResultExpired`/`Codec`）。取消与续租报 `TaskControlError`（`Timeout`/`Closed`/`LeaseLost`），启动组装报 `TaskServiceError` | [TASK 第 2 节](../../crates/runtime/docs/TASK.md#2-taskidhandle状态和结果) |
| TaskMiddleware、TaskNext、App::task_middleware | 后台任务的全局中间件（类似 HTTP 中间件）：实现 `TaskMiddleware` 并用 `App::task_middleware` 注册，在 `next.run().await`（`TaskNext`）前后统一加日志、埋点或异常拦截（返回 `AppErr` 按 `CallFailure` 决定是否重试） | [Task 中间件教程](../guide/10-tasks.md#task-中间件) |
| TaskMode、TaskPriority、TaskOptionsError | 后台任务的模式与队列优先级：`TaskMode` 分 `Normal`、`Map`、`MapReduce`；`TaskPriority` 分 `Low`、`Normal`、`High` 三档（高优任务优先被工作节点领取）；超时或重试参数配置越界时返回 `TaskOptionsError` | [TASK 第 8 节](../../crates/runtime/docs/TASK.md#8-死信优先级与队列分组) |
| TaskRef、TaskRefInput、TaskView、TaskViewFailure、DelegatedCaller、DelegatedScope、DelegationLifetimes | 异步后台化执行的 procedure：标了 `task` 位置的接口立即返回签名句柄 `TaskRef<R>`，客户端用 `TaskRefInput` 查询进度得到 `TaskView`（含 `TaskViewFailure`）；跨进程执行靠 `DelegatedCaller`、`DelegatedScope` 与 `DelegationLifetimes` 传递调用者权限 | [SPEC 执行位置](SPEC.md#执行位置) |
| TaskSubmitError | 提交后台任务入队失败时的错误枚举（实现 `CallFailure`，持久事件提交失败 `EmitError::Submit` 同样复用它）：包括 `Closed`、`ForbiddenOrigin`、`CancelledBeforeAdmission`、`NoExecutor`、`TooLarge`、`IdempotencyConflict`、`AdmissionTimeout`、`ResultsFull`、`TransactionUnsupported`、`InvalidTrigger`、`InvalidOptions`、`Serialization` 与 `Storage`（含 `CommitUnknown`）等 | [TASK 第 4 节](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等) |
| unique（唯一键）、UniquePolicy、UniqueConflict、Unique | 后台任务防重复排队锁：设置 `#[task(unique = "order:{id}")]`（封装为 `Unique`），在同键任务跑完前（`UniquePolicy::UntilFinished`）或开始跑前（`UntilStarted`）再次提交时，按 `UniqueConflict` 直接复用旧任务（`Keep`）或替换未开始的旧任务（`Replace`） | [去重与并发限制](../guide/10-tasks.md#去重与并发限制) |
| 事务内提交 | 调 `ctx.submit(task).within(&txn)` 或 `ctx.emit(event).within(&txn)` 把后台任务或事件放进当前数据库业务事务里一起提交，业务回滚则任务和事件自动撤销不发出 | [TASK 第 4 节](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等) |
| 投递键（delivery key） | 任务上下文方法 `TaskCtx::delivery_key()` 返回的稳定幂等键 `IdempotencyKey`（优先取提交时传的幂等键，否则由 `TaskId` 派生），任务重试多少次该值都不变，专供调第三方扣款/发信接口去重 | [TASK 第 4 节](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等) |
| 持久模式 | Task 把接纳记录、执行结果和调度状态交给 SQL 或 Redis 存储。要让另一节点接管，双方须连接同一个共享后端，使用一致的命名空间，并等待旧执行租约释放或到期 | [Task 存储协议](../../crates/runtime/docs/TASK-STORAGE.md) |
| 显式内存模式 | `tasks.storage.backend = "memory"` 让 Task 只保留本进程内的记录，即使同时给出存储 URL 也不会持久化。进程退出后未完成的任务无法恢复 | [选择任务存储](CONFIGURATION.md#任务存储的选择顺序) |
| 死信（Dead） | 标了 `#[task(dead_letter)]` 的任务在重试耗尽或遇到不可恢复错误后进入的保留队列：可通过 CLI 或 `TaskService::dead_letters`（入参 `DeadLetterQuery`、游标 `DeadLetterCursor` / `ParseDeadLetterCursorError`，返回带 `DeadLetterFailure` 的 `DeadLetterPage`）查看并重放 | [TASK 第 8 节](../../crates/runtime/docs/TASK.md#8-死信优先级与队列分组) |
| 沿用业务库 | 未单列任务 URL 时，可复用非内存 SQL 业务库。须同时启用匹配的 SeaORM 和 Task SQL 驱动，并声明任务或持久订阅才会自动打开任务队列。`.within(&txn)` 还要求事务与任务存储位于同一 SQL 数据库 | [任务存储的选择顺序](CONFIGURATION.md#任务存储的选择顺序) |
| 队列分组（queue） | 后台任务按业务隔离并发配额的命名队列：写 `#[task(queue = "report")]` 即可限制报表任务不占满核心交易队列（配置对应 `QueueSettings`，运行期通过 `TaskService::queue_states` 查 `QueueState` 或在线暂停队列，控制报错为 `QueueControlError`） | [TASK 第 8 节](../../crates/runtime/docs/TASK.md#8-死信优先级与队列分组) |

#### 事件与在线连接

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AppCtxEventFanout | 自定义宿主用 `emit_fanout` 同步向默认和 `every_process` 订阅者投递事件 | [事件](../../crates/runtime/docs/EVENT.md) |
| BackoffSchedule、JitterMode、LeaseOwner、DueScanWindow、OutboxRelayPolicy、ManagedRoundOutcome、StopBudget、StopGate、DeliveryDisposition、ManagedWorkerConfig、RedisWakeupBus、RedisWakeupSubscriber、WebhookPlugin、WebhookCapability、WebhookSignerResolver、WebhookDeliveryAuthorizer、WebhookAuthDecision | 各 Outbox 共用的调度类型：退避、租约、停机、后台配置 `ManagedWorkerConfig` 与 Redis 唤醒（`RedisWakeupBus`/`RedisWakeupSubscriber`）。投递结论为 `DeliveryDisposition`，其中 `Uncertain` 不重试，直接进死信。`WebhookPlugin` 支持动态密钥，投递前可再做授权检查 | [可靠推送与 Webhook](../../crates/plugins/docs/RELIABLE-PUSH.md) |
| channel（频道） | 浏览器在 `Socket::relay` 连接上订阅的广播主题（单连接最多订 256 个），纯透传不带权限校验；需要鉴权的实时订阅请用 `#[subscription]` procedure | [WebSocket 参考](WEBSOCKET.md#relay-通道) |
| ChannelParams | 从 `orders.{id}` 这类频道模板中提取出的路径参数容器（类似 HTTP 的 `Path`，仅作取参，不负责鉴权） | [SPEC 的订阅帧](SPEC.md#订阅帧) |
| DomainEventEnvelope、DomainEventRoute、NewOutboxRecord、OutboxMeta、OutboxRecord、OutboxStatus | 记录事件、路由和发件箱状态 | [domain-events README](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| DomainEventsPlugin、DomainEventsConfig、DomainEventsCleanupConfig、DomainEventsCleanup、DomainEventsCleanupReport、CleanupLease、DomainEventsCapability、AppCtxDomainEvents、DomainEvents、DomainEventError | 注册领域事件插件，读取配置和上下文，按保留期分批限速清理三张表并协调多实例互斥租约 | [domain-events README](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| DomainEventStore、MemoryDomainEventStore、SqlDomainEventStore、domain_events_migrations、insert_outbox_in_tx、insert_outbox_batch_in_tx | 在提交业务事务时写入待发送的事件 | [domain-events README](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| DomainEventTransport、MeshDomainEventTransport、BridgedTransport、NoopTransport、WebhookBridge | 选择事件传输方式，可桥接到 Mesh 或 Webhook | [domain-events README](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| Event、#[event]、ctx.emit、#[on] | 进程内与跨节点业务事件：结构体标 `#[event]`，调 `ctx.emit(event).await`（返回 `Emit` `Future`）发布，用 `#[on(E)]` 订阅；底层由 `EventPlugin` 提供 `EventService`，将消息编码为 `EncodedEvent`（转 JSON 错返 `EventJsonError`） | [Event 教程](../guide/12-events.md#三种订阅) |
| EventConfig | 普通内存与跨节点 Event 订阅者的配置结构体，控制 `event.handler_timeout`（默认 `30s`）执行超时 | [配置参考](CONFIGURATION.md) |
| EventRegistration、EventName、StreamElement、TopicBus、SharedTopicBus、AppCtxPublish | 实时订阅事件总线：用 `ctx.publish::<E>(key, event)`（`AppCtxPublish`）向 `#[subscription(topic = "..")]` 推送事件；底层由 `EventRegistration`、`EventName`（默认取 `ToSchema` 名）、`StreamElement`、`TopicBus`（`SharedTopicBus`）与 `EventStream`（产出 `TopicEvent`）驱动 | [SPEC 第 4 节](SPEC.md#4-入站执行模型) |
| filter_outbound | 按单条 WebSocket 连接定制的广播过滤器：调 `ws.filter_outbound`（底层对接 `ConnectionSink`）可在频道广播帧发出前按连接权限改写或丢弃 `WsFrame` | [SPEC 第 5.2 节](SPEC.md#52-websocket) |
| InboxCommit、InboxOutcome、InboxReceipt、InboxSkipReason、InboxStatsSnapshot、VersionedKey、WatermarkRecord、WatermarkSnapshot | 记录收件结果、丢弃原因、统计与消费水位进度 | [domain-events README](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| kind（Event） | WebSocket 推送给前端的 JSON 消息体中的事件类型字段名（默认等于 `Event` 声明名称；其他含义见[多义词](#kind)） | [EVENT 第 1 节](../../crates/runtime/docs/EVENT.md#1-发布与投递) |
| Msg、Topic、FromConn、EventCx、Conn | `Socket::relay` 处理函数的提取器参数：可提取消息体 `Msg<E>`、当前频道 `Topic`、`AppCtx` 与连接 `Conn`，也可实现 `FromConn` 从 `EventCx` 自定义提取 | [relay 通道](WEBSOCKET.md#relay-通道) |
| notify（通知 plugin） | 多渠道消息通知插件。业务通知实现 `Notification`，用 `Channels` 指定站内信、实时弹窗或外部渠道。`ctx.notify` / `ctx.notify_many`（返回 `Notify` / `NotifyMany`）先落库，再由 `NotifyPlugin`（含 `NotifyStore`、`NotifyRelay`）投递并重试；配套含 `Notifications`、`DatabaseNotification`、`ChannelStatus`、`NotifyError` | [通知教程](../guide/13-notifications.md) |
| OutboxRelay、DomainEventDispatcher、SubscriptionRegistry、SubscriptionHandle、SubscriptionMode、HistoryCursor、OutboxHistoryQuery、OutboxHistoryPage、MAX_HISTORY_QUERY_LIMIT | 分派领域事件、配置订阅模式（逐条或按实体最新）、匹配订阅者与按游标只读拉取历史事件对账 | [domain-events README](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| Presence | 在线长连接路由表能力：连接调 `Ws::bind(uid)` 登记在线状态后，全集群任意节点均可调 `push(uid, event)` 定向推消息；内置 `PresencePlugin` 管理 `PresenceRuntime` 与 `PresenceService`（启停错误为 `PresenceStartError` / `PresenceShutdownError`） | [PRESENCE 第 1 节](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast) |
| presence、topic_presence | 聊天室或协作房间的实时在线成员列表：调 `ctx.topic_presence(topic, limit)?` 读取当前房间的 `TopicPresence`（含去重后的用户列表 `PresenceMember` 及进出增量 `PresenceDiff`）。只判断有没有人或统计人数时，用 `ctx.has_topic_presence(topic)?`、`ctx.topic_presence_count(topic)?` 与 `ctx.has_topic_subscribers_local(topic)`，都是 O(1) | [presence 成员表](WEBSOCKET.md#presence-成员表) |
| RelayTickReport、ReplayRequest、ReplayReport | 查看投递报告或重放事件 | [domain-events README](../../crates/plugins/docs/DOMAIN-EVENTS.md) |
| ReliablePush、SharedReliablePush、Replay、ReliablePushPlugin、ReliablePushConfig、ReliablePushBackendKind、SqlPush、reliable_push_migrations | 断线后可补发的订阅插件。注册 `ReliablePushPlugin`（配置 `ReliablePushConfig` / `ReliablePushBackendKind`）后，每条推送带递增序号；客户端重连时 `ReliablePush`（`SharedReliablePush`）按序号补发历史帧，结果为 `Replay`。后端有内存、Redis/Valkey 与 SQL（`SqlPush`、`reliable_push_migrations`） | [插件 README](../../crates/plugins/docs/RELIABLE-PUSH.md)、[SPEC 第 4.2 节](SPEC.md#42-对外传输-_rpc) |
| Route | `Socket::relay` 内部单条事件路由的处理函数封装（接收 `EventCx` 异步返回待广播消息体） | [relay 通道](WEBSOCKET.md#relay-通道) |
| Socket、relay | 轻量无状态 WebSocket 广播转发器：`App::socket(path, Socket::new().relay::<E>("room.{id}"))` 将客户端发在 `Ws` 上的消息直接广播给同房间其他连接（不带身份，适合公开白板光标等高频透传） | [WebSocket 参考](WEBSOCKET.md#relay-通道) |
| topic | WebSocket 群发频道：`Ws::join(topic)` 加入频道，调 `ctx.broadcast(topic, event)`（返回 `Broadcast`）向全集群该频道连接群发；调 `ctx.topic_members`（底层基于 `TopicMemberSource`）跨节点查询去重在线成员 `TopicMembers`（报错 `TopicMembersError`） | [PRESENCE 第 1 节](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast) |
| TopicPresenceListener | 供底层宿主监听房间成员进出变动的回调接口（默认组装下直接调 `ctx.topic_presence` 读取即可，无需手动实现） | [成员跟踪](../../crates/runtime/docs/PRESENCE-GUIDE.md#成员跟踪) |
| TopicSubscription、TopicMessage、TopicEvents | 在服务端代码里订阅频道广播流（常用于桥接到 SSE）：`ctx.subscribe_topic(topic)?` 返回产出 `Result<TopicMessage, AppErr>` 的 `Stream` `TopicSubscription`，调 `.into_events::<E>()` 可过滤解码为强类型流 `TopicEvents<E>` | [服务端订阅 topic](WEBSOCKET.md#服务端订阅-topic) |
| Uid | 在线推送使用的用户唯一标识类型 `Uid(Bytes)`（支持传入 `&str` / `String` 绑定到 `Ws`）：登录用户统一用 `Identity::uid()` 生成 `<guard>:<subject>`，自定义标识切勿模仿带冒号的格式以免报 `PushError::InvalidGuard` | [PRESENCE 第 1 节](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast) |
| Unconfirmed（push） | 跨节点 `push` 在网络抖动时返回的状态（HTTP 504 `push_unconfirmed`），表示消息已发往目标节点但未收到确认回执，可能已送达用户也可能未送达 | [PRESENCE 第 1 节](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast) |
| Ws、WsFrame、CloseReason | 原生 WebSocket 服务端连接句柄：`recv().await` 读取文本或二进制 `WsFrame`（`Text` / `Binary`），`connection_id()` 取本机 `ConnectionId`；调 `ctx.disconnect_user(uid, CloseReason)`（底层经 `AppState` 的 `ConnectionControl` / `SharedConnectionControl`）可按 `Unauthorized`（4001）、`Replaced`（4002 顶号）或 `PolicyViolation`（1008 封禁）踢用户下线 | [WebSocket 参考](WEBSOCKET.md#ws-的方法) |
| WsExt、Ws | `WsExt` 为 `Ws` 提供 `send`，向当前 WebSocket 连接发送事件 | [WebSocket](WEBSOCKET.md) |
| WsRoutes、ConnectionSink | 供底层自定义插件直接向运行时注册 WebSocket 路由的接口：在插件启动期向 `WsRoutes` 登记 `Vec<WsRoute>`（含 `WsHandlerFn` 与可选 `WsGetFn`），运行时通过 `ConnectionSink` 与空闲检测 `ReadPumpExit::IdleTimeout` 托管连接 | [PLUGIN 第 6 节](../../crates/core/docs/PLUGIN.md#6-注册-websocket-handler) |
| 持久订阅 | 标注 `#[on(E, durable)]` 的事件订阅函数：发布事件时自动为每个持久订阅者创建一条持久化后台任务，保证至少执行成功一次（可用 `TaskCtx::delivery_key()` 对外部副作用做幂等去重） | [EVENT 第 1 节](../../crates/runtime/docs/EVENT.md#1-发布与投递) |

#### 跨进程调用与一致性

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| ConsensusEngine、RaftEngine、StandaloneEngine、StateMachine、KvStateMachine、KvCommand、KvQuery、KvQueryResponse、KvResponse、ClientRequestId | 共识协议引擎与确定性状态机：`ConsensusEngine` 内置多节点 `RaftEngine` 与单机 `StandaloneEngine`，驱动 `StateMachine`（内置 `KvStateMachine`、`KvCommand`、`KvResponse`、`KvQuery`、`KvQueryResponse`）并按 `ClientRequestId` 幂等去重 | [consensus README](../../crates/plugins/docs/CONSENSUS.md) |
| ConsensusPlugin、ConsensusConfig、ConsensusMode、PeerConfig、ConsensusCapability、ConsensusHandle、ClusterStatus、NodeRole、ConsensusError | 共识插件与运行句柄：注册 `ConsensusPlugin`（声明 `ConsensusCapability`，读取 `ConsensusConfig`、`ConsensusMode` 与 `PeerConfig`）后经 `ConsensusHandle` 提案、查 `ClusterStatus` / `NodeRole`，失败返 `ConsensusError` | [consensus README](../../crates/plugins/docs/CONSENSUS.md) |
| ConsensusTransport、TcpConsensusTransport、InMemoryTransport、FaultNetwork、ConsensusRpc、ConsensusRpcResponse、RpcHandler | 共识节点间传输契约：`ConsensusTransport` 经 `RpcHandler` 收发 `ConsensusRpc` / `ConsensusRpcResponse`，内置私网 TCP `TcpConsensusTransport` 及支持故障注入的 `InMemoryTransport` / `FaultNetwork` | [consensus README](../../crates/plugins/docs/CONSENSUS.md) |
| CreateAccountResult、CreateTransferResult、CommittedBatch、CommittedTransfer、PendingState、StoredTransfer、TombstoneRecord、RefundDelta、ResolvedPending | 复式账本执行结果与持久化增量：账户/转账结果码 `CreateAccountResult`、`CreateTransferResult` 与落盘快照 `CommittedBatch`（含 `CommittedTransfer`、`TombstoneRecord`、`RefundDelta`、`ResolvedPending`，内存态 `StoredTransfer` 与 `PendingState`） | [复式账本](../../crates/plugins/docs/LEDGER.md) |
| fence | Resident 每次激活递增的 64 位防护令牌，写数据库时做 `WHERE fence <= 新值` 条件更新，拦住旧节点残余写入 | [RESIDENT 第 3.2 节](../../crates/runtime/docs/RESIDENT.md#32-fence-的单调性) |
| GroupCommitter、LedgerPlacement、LedgerOwnership、LocalLedgerPlacement、InstalledLedgerPlacement | 复式账本分片运行时组件：`GroupCommitter` 负责攒批落盘与优雅排空；`LedgerPlacement` 返回 `LedgerOwnership`（单机默认 `LocalLedgerPlacement`，集群由宿主注入 `InstalledLedgerPlacement`） | [复式账本](../../crates/plugins/docs/LEDGER.md) |
| LedgerEngine、LedgerEngineConfig、LedgerPolicy、AllowAllPolicy、Account、AccountFlags、Transfer、TransferFlags、TransferStatus、TrialBalance | Sans-I/O 复式账本内核：`LedgerEngine`（配置 `LedgerEngineConfig`、策略 `LedgerPolicy` / `AllowAllPolicy`）以 `u128` 账户 `Account`（`AccountFlags`）与转账 `Transfer`（`TransferFlags`、`TransferStatus`）执行记账并输出 `TrialBalance` | [复式账本](../../crates/plugins/docs/LEDGER.md) |
| LedgerPlugin、LedgerConfig、LedgerBackendKind、LedgerCapability、AppCtxLedger、LedgerService、LedgerRuntimeConfig、LedgerError | 复式账本官方插件与异步服务：注册 `LedgerPlugin`（声明 `LedgerCapability`，读取 `LedgerConfig` 与 `LedgerBackendKind`）后经 `AppCtxLedger` 获取 `LedgerService`（配置项 `LedgerRuntimeConfig`，错误类型 `LedgerError`） | [复式账本](../../crates/plugins/docs/LEDGER.md) |
| LedgerStore、StoreFuture、StoreError、MemoryLedgerStore、LocalWalStore、SqlLedgerStore、GroupState、GroupSnapshot、CommitReceipt、ColdTransferLookup、LedgerCommitEvent | 复式账本存储契约与三类后端：`LedgerStore`（返回 `StoreFuture`、`StoreError`）由 `MemoryLedgerStore`、`LocalWalStore`、`SqlLedgerStore` 实现，操作 `GroupState`、`GroupSnapshot`、`CommitReceipt`、`ColdTransferLookup` 与 `LedgerCommitEvent` | [复式账本](../../crates/plugins/docs/LEDGER.md) |
| LogStore、MemoryLogStore、FileWalLogStore、log_store_contract_tests、LogEntry、EntryPayload、CommittedEntry、LogId、LogIndex、Term、VoteState、Snapshot、SnapshotMeta | 共识持久化日志与快照契约：`LogStore`（内存 `MemoryLogStore` 与顺序追加 `FileWalLogStore`，契约套件 `log_store_contract_tests`）保存 `Term`、`VoteState`、`LogEntry`（`LogId`、`LogIndex`、`EntryPayload`）、`CommittedEntry` 及 `Snapshot`（`SnapshotMeta`） | [consensus README](../../crates/plugins/docs/CONSENSUS.md) |
| MachineDefinition、MachineBuilder、StateKey、EventKey、TransitionRule、GuardCtx、TransitionGuard、AfterTransitionEvent、AfterTransitionHook、BoxFuture、FireOptions、TransitionOutcome | 状态机定义与流转契约：用 `MachineDefinition` / `MachineBuilder` 声明状态 `StateKey`、事件 `EventKey`、规则 `TransitionRule`、守卫（`GuardCtx`、`TransitionGuard`）与回调（`AfterTransitionEvent`、`AfterTransitionHook`、`BoxFuture`），按 `FireOptions` 产出 `TransitionOutcome` | [插件 README](../../crates/plugins/docs/STATE-MACHINE.md) |
| MeshPlugin、MeshConfig、MeshPeerConfig、MeshCapability、AppCtxMesh、MeshClient、MeshPeerClient、MeshStream、MeshStreamSender、MeshStreamReceiver、MeshCaller、MeshDirection、MeshPeerInfo、MeshBroadcastReport、MeshBroadcastFailure、MeshError | 多应用私网双向互联插件：注册 `MeshPlugin` 后经 `AppCtxMesh` 取 `MeshClient` / `MeshPeerClient` 发起同步 RPC、通知、`broadcast` / `broadcast_all` 与双向流 `MeshStream`，对端收 `MeshCaller` | [mesh README](../../crates/plugins/docs/MESH.md) |
| MeshDelegation、MeshDelegationGrant、MeshScope、MeshScopeError | 应用 A 经 B 调用 C 时，说明资产归谁并校验 B 能否代办：`MeshPeerClient::on_behalf_of` 把资产归属应用与操作人写进消息头，对端 `MeshCaller::delegation` 读成 `MeshDelegation`，`MeshCaller::resolve_scope` 按 `MeshDelegationGrant` 授权规则得出生效的 `MeshScope`。没有匹配的规则就拒绝，失败返回 `MeshScopeError`（转 403） | [mesh README](../../crates/plugins/docs/MESH.md) |
| MeshBoundAddr、MeshTlsConfig、MeshDialMode、MeshE2eMode、MeshInstanceInfo | Mesh 独立私网监听与多副本配置视图：`MeshBoundAddr` 发布实际绑定地址，`MeshTlsConfig` 配原生 TLS，`MeshDialMode` 选 `failover`/`all` 拨号，`MeshE2eMode` 配 E2E 协商，`MeshInstanceInfo` 按实例聚合在线连接 | [mesh README](../../crates/plugins/docs/MESH.md) |
| name（跨进程名字） | 后台任务、事件、远程函数与 Resident 在网络传输和数据库存储中使用的唯一识别名（支持显式指定 `name = ".."` 防止重构改函数名导致线上失联） | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |
| Reject | 消息发送或连接队列满载时的本地拒绝原因（目标尚未执行）：包含可退避重试的 `Busy`、`Closed`、`PeerDead`（转 503）以及不可重试的 `NoRoute`（404）、`TooLarge`（413）、`Encode`（500），内嵌于 `Ws`、`EmitError`、`PushError`（含 `InvalidGuard`）、`BroadcastError` 的 `Rejected` 变体中 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| Resident、ResidentCtx | 每个 `(类型, ResidentId)` 全集群最多激活一个实例，串行处理 `Handles<M>` 消息。`ResidentCtx` 提供 `fence()`、归属取消信号 `OwnershipToken` 与停用原因 `DeactivateReason`。外部用 `ctx.resident::<R>(id)` 取 `ResidentRef<R>`，发起问答（`ResidentCallFuture`）或单向通知（`ResidentNotifyFuture`）；未装 `ResidentPlugin` 或 ID 非法返 `Closed` / `InvalidId` / `ResidentIdError` | [Resident 教程](../guide/14-residents.md#创建房间和计数器) |
| ResidentService、ResidentPlugin | Resident 运行时插件与本地服务句柄：内置 `ResidentPlugin` 启动后发布 `ResidentService`（可构造 `ResidentRef`，本地错误为 `ResidentError`，集群选主拓扑变动通知为 `PlacementWatch`） | [RESIDENT 第 1 节](../../crates/runtime/docs/RESIDENT.md#1-公开面与边界) |
| Result dispatch、DispatchError | 轻量跨节点 RPC 调用（不落库、不生成 `TaskId`）：给异步函数标 `#[dispatch]`，框架自动选一台工作节点执行并等结果返回；网络或超时等框架级错误为 `DispatchError`（`Unavailable`、`NoExecutor`、`Timeout` 等），业务错误需实现 `From<DispatchError>` | [dispatch 教程](../guide/15-dispatch.md) |
| SessionLedger、SeatBalance、SessionCheckpoint、SettlementEntry、SessionError | 高频纯内存局内子账本：`SessionLedger` 追踪各座位 `SeatBalance`，导出 `SessionCheckpoint` 与净额 `SettlementEntry` 回写主账本（错误 `SessionError`） | [复式账本](../../crates/plugins/docs/LEDGER.md) |
| StateMachinePlugin、StateMachineConfig、StateMachineBackendKind、StateMachineCapability、AppCtxStateMachine、StateMachineHandle、BoundMachine、TypedRecord、StateMachineError | 持久化业务状态机插件：注册 `StateMachinePlugin`（配置 `StateMachineConfig` / `StateMachineBackendKind`、能力 `StateMachineCapability`）后经 `AppCtxStateMachine` 取 `StateMachineHandle` 并绑定为 `BoundMachine`（读取 `TypedRecord`，错误 `StateMachineError`） | [插件 README](../../crates/plugins/docs/STATE-MACHINE.md) |
| StateMachineStore、StoreFuture、StoreError、MachineRecord、TransitionRecord、CreateResult、CommitRequest、CommitResult、HistoryQuery、MemoryStateMachineStore、SqlStateMachineStore、RedisStateMachineStore、PendingTxTransition | 状态机存储适配契约：`StateMachineStore`（`StoreFuture`、`StoreError`）操作 `MachineRecord`、`TransitionRecord`、`CreateResult`、`CommitRequest`、`CommitResult` 与 `HistoryQuery`，内置内存/SQL/Redis 后端及事务协同 `PendingTxTransition` | [插件 README](../../crates/plugins/docs/STATE-MACHINE.md) |
| Flow、FlowDefinition、FlowBuilder、ChildSteps、FlowData、FlowSnapshot、FlowError、RunStatus、StepStatus、StepEffect、StepRecord、Lease、StepCtx、StepDone、StepFailure | 基于状态机的多步骤流程。用 `FlowDefinition`/`FlowBuilder` 声明步骤与副作用，`ChildSteps` 按目标展开子步骤。`StateMachineHandle::flow` 返回绑定存储的 `Flow`，提供 `create`/`run`/`resume`/`cancel`/`status`/`history`。运行与步骤记录见 `FlowData`/`FlowSnapshot`/`StepRecord`，状态与副作用为 `RunStatus`/`StepStatus`/`StepEffect`，租约 `Lease`，步骤上下文与结果 `StepCtx`/`StepDone`/`StepFailure`，错误 `FlowError` | [插件 README](../../crates/plugins/docs/STATE-MACHINE.md#多步骤流程) |
| 载荷编码 | 后台任务、Event、Resident 与 `#[dispatch]` 的参数和返回值统一使用带字段名的 CBOR 二进制编码，新增带 `#[serde(default)]` 的字段仍与低版本节点兼容 | [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容) |

#### 设备识别与客户端交付

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| ClientMetaPlugin、ClientMetaConfig、ClientMetaCapability | 按启用的特性解析客户端设备与 IP 信息 | [客户端识别](../../crates/plugins/docs/DEVICE.md) |
| DEFAULT_DEBUG_STACK_LIMIT_BYTES、apply_cache_and_vary_headers_with_default | `web_ssr` Debug 栈自适应与匿名缓存辅助：`DEFAULT_DEBUG_STACK_LIMIT_BYTES` 为 debug 构建默认 1.5 MiB JS 栈上限；`apply_cache_and_vary_headers_with_default` 为匿名 SSR 响应按配置补默认 `Cache-Control` | [嵌入式 Web SSR](../../crates/plugins/docs/WEB-SSR.md) |
| DeliveryError、DeliverySigningKey、BundleFormat、BundleRelease、NewBundleRelease、RuntimeRelease、NewRuntimeRelease、PackRelease、NewPackRelease | 声明通用热更新包、原生底座、按需资源/子应用分包与 Ed25519 签名密钥 | [通用交付插件](../../crates/plugins/docs/DELIVERY.md) |
| DeliveryPlugin、DeliveryConfig、DeliveryCapability、DeliveryHandle、AppCtxDelivery | 通用交付与吊销控制面插件及服务句柄 | [通用交付插件](../../crates/plugins/docs/DELIVERY.md) |
| DeliveryStore、DeliveryStoreFuture、MemoryDeliveryStore、SqlDeliveryStore、DeliveryTables、DeliveryTablesError | 保存通用发布包、底座版本、按需分包、二进制资产与吊销清单，管理表名和存储错误 | [通用交付插件](../../crates/plugins/docs/DELIVERY.md) |
| DeviceConfig、DeviceUpdateConfig、AppCtxDevice、DeviceDetector、ClientHints、DeviceInfo、DeviceKind、BrandVersion、DeviceError | 设备检测规则、请求提示、识别结果及规则加载、摘要校验和更新错误 | [设备](../../crates/plugins/docs/DEVICE.md) |
| DeviceTrafficClass、classify_traffic、classify_traffic_headers | 区分爬虫、预览、预取和普通访问 | [流量类别](../../crates/plugins/docs/DEVICE.md) |
| EdgeGeoOrigin、parse_edge_geo_headers、resolve_ip_info_with_edge_headers | 读取受信任的边缘代理头，必要时回退到 IP 数据库 | [边缘地理信息](../../crates/plugins/docs/IP.md) |
| IpConfig、IpUpdateConfig、IpInfo、IpDatabase、AppCtxIp、RequireCountry | IP 地址归属地数据、数据库更新和国家条件 | [IP 查询](../../crates/plugins/docs/IP.md) |
| IpError、RequireCountryService | 按 IP 归属地限制国家（`client-meta-ip`）：路由层由 `RequireCountryService` 拦截，MMDB 查询或国家限制失败返回 `IpError` | [IP 插件](../../crates/plugins/docs/IP.md) |
| KxedSsrRequest、KxedSsrResult、KxedSsrContext、KxedSsrHydrateContext、KxedSsrServerOnly、KxedSsrViewer | 框架无关的嵌入式 Web SSR 请求、响应、上下文与前端脱水契约结构 | [嵌入式 Web SSR](../../crates/plugins/docs/WEB-SSR.md) |
| NshError、NshSigningKey、NshPlatform、NshPackageRecord、NewNshPackage、NshAppRelease、NewNshAppRelease | 声明应用版本、签名密钥和平台构建产物 | [Native Shell 插件](../../crates/plugins/docs/NSH.md) |
| NshPlatformAsset、NshPatchAsset、NshRevocationList、NshManifest、NshManifestPackage、NshManifestNotesEntry、NshSignedManifest | 描述分发资源、撤销清单和签名 | [Native Shell 插件](../../crates/plugins/docs/NSH.md) |
| NshPlugin、NshConfig、NshWebConfig、NshCapability、NshHandle、AppCtxNsh | 注册 Native Shell 插件并取得服务句柄 | [Native Shell 插件](../../crates/plugins/docs/NSH.md) |
| NshSsr、NshPage | `nsh-ssr` 为每个页面请求执行 TSX。`NshSsr` 绑定双端产物、站点源与加载器，`NshPage` 携带公开的首屏数据、页面默认值和参考视口。 | [Native Shell 插件](../../crates/plugins/docs/NSH.md) |
| NshStore、NshStoreFuture、MemoryNshStore、SqlNshStore、NshTables、NshTablesError | 保存版本与平台信息，管理表名和存储错误 | [Native Shell 插件](../../crates/plugins/docs/NSH.md) |
| RuleSnapshot、RuleReloadSummary、DeviceRuleSpec、OsRuleSpec、BrowserRuleSpec、BrandGroupSpec、BrandModelSpec、AppRuleSpec、BotRuleSpec | 设备识别外部规则快照结构：`RuleSnapshot` 收录设备/系统/浏览器/品牌/App/Bot 规则（`DeviceRuleSpec`、`OsRuleSpec`、`BrowserRuleSpec`、`BrandGroupSpec`、`BrandModelSpec`、`AppRuleSpec`、`BotRuleSpec`），热重载后返回 `RuleReloadSummary` | [device README](../../crates/plugins/docs/DEVICE.md) |
| RuntimePlatformAsset、RuntimePatchAsset、PackManifest、SignedPackManifest、RevocationList、DeliveryManifest、DeliveryManifestBundle、DeliveryManifestPack、DeliveryManifestNotesEntry、SignedDeliveryManifest、TauriUpdaterManifest、TauriUpdaterPlatform、SparkleAppcastOptions、DeliveryRollout、rollout_bucket | 描述通用交付清单，可转成 Tauri Updater 与 Sparkle `appcast-mac.xml` 格式。`DeliveryRollout` / `rollout_bucket` 按百分比灰度。按需分包清单带签名，吊销列表版本单调递增，防止重放 | [通用交付插件](../../crates/plugins/docs/DELIVERY.md) |
| SsrCookiePolicy、SsrSetCookie、SsrContributor、SsrContributeCtx、SsrContribution、SsrDocumentHook、SsrDocumentHookCtx、SsrDocumentHookSlot、SsrHookOutput | 控制 SSR Cookie 读写策略、插件上下文贡献者与五槽位文档 HTML 注入钩子 | [嵌入式 Web SSR](../../crates/plugins/docs/WEB-SSR.md) |
| WebSsrPlugin、WebSsrConfig、WebSsrCapability、WebSsrError、VerifiedBuild、SmokeCheckReport、SmokeOptions | 嵌入式 QuickJS-NG + 白名单 Web 标准库 SSR 插件、配置、启动校验、离线冒烟自检报告与自检请求覆盖项 | [嵌入式 Web SSR](../../crates/plugins/docs/WEB-SSR.md) |
| SiteMountPlugin、SiteMountConfig、SiteMountCapability、SiteMountRegistry、SiteMountArtifact、SiteMountHtmlHook、SiteMountHtmlRequest、SiteMountError、AppCtxSiteMount | 按主机名把对象存储中的站点产物挂到 HTTP 兜底路由：运行期切换前缀与版本，按 `release.json` 校验并缓存，支持目录首页、404 页、HEAD、Range、ETag 与 HTML 占位钩子 | [站点挂载](../../crates/plugins/docs/SITE-MOUNT.md) |
| CloudFrontKvsClient、KvsDescription、KvsPage | CloudFront KeyValueStore 数据面客户端：按 KVS ARN 读写删键，SigV4A 签名 | [CloudFront 多租户](../../crates/plugins/docs/CLOUDFRONT.md) |
| AwsSigV4aSigner | SigV4A 多区域签名器：由访问密钥派生 ECDSA P-256 私钥，区域集写入 `x-amz-region-set` | [CloudFront 多租户](../../crates/plugins/docs/CLOUDFRONT.md) |
| CloudFrontClient、TenantFilter、TenantPage、DnsConfigurationCheck、TenantSpec、TenantUpdate、Tenant、TenantDomain、CloudFrontETag、ManagedCertificateRequest、ManagedCertificateDetails、ValidationToken、ValidationTokenHost、ConnectionGroup、Invalidation、CloudFrontError、CloudFrontErrorKind | CloudFront 多租户分配的租户客户端：租户增删改、参数切换、托管证书、连接组与清缓存 | [CloudFront 多租户](../../crates/plugins/docs/CLOUDFRONT.md) |
| AwsSigner、AwsCredentials、AwsSigV4Request、AwsSigV4Scope、AwsSigV4Body、AwsSigV4Options、AwsSigV4Headers、AwsSigV4Error、sign | 通用 AWS SigV4 签名器：对任意 AWS 服务计算签名头 | [DNS 记录与 AWS 签名](../../crates/plugins/docs/DNS.md) |
| DnsRecordClient、DnsRecordSpec、DnsRecordData、DnsRecordKey、DnsRecordType、DnsTtl、DnsAlias、DnsOwner、DnsConflictPolicy、DnsWriteOutcome、DnsDeleteOutcome、DnsError、CloudflareConfig、Route53Config、AliDnsConfig、acs3_sign、Acs3Request、Acs3Signature | DNS 记录写入：按 owner 标记只改自家记录，同名冲突返回 `dns_conflict`，支持 Cloudflare、Route53 与阿里云 | [DNS 记录与核验](../../crates/plugins/docs/DNS.md) |
| DnsVerifier、DnsVerifyOptions、DnsVerifyTarget、DnsVerifyReport、DnsHop、DnsHopResult、DnsVerdict | 对方 DNS 核验：从给定上游逐跳解析 CNAME 链，防环与跳数上限，返回链路与结论 | [DNS 记录与核验](../../crates/plugins/docs/DNS.md) |
| SsrRenderer、SsrRenderConfig、SsrTemplate | QuickJS 渲染库：共享 Worker 池的渲染器与限额配置，以及编译一次可反复渲染的模板句柄 | [嵌入式 Web SSR](../../crates/plugins/docs/WEB-SSR.md) |

#### 邮件与通知

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| FcmChannel、FcmConfig、FcmCredentialResolver、FcmCredentialFuture、FcmMessage、FcmTarget、FcmError | Google Service Account RS256 OAuth2 令牌池与 FCM HTTP v1 通道（`notify-fcm`）：`FcmChannel` 投递 `FcmMessage`（`FcmTarget` 含 token/topic/condition），支持同步发送、动态凭据与 401 重刷 | [Notify README](../../crates/plugins/docs/NOTIFY.md) |
| InboundMail、InboundAttachment、InboundInlineAsset、InboundMailLimits | `mail-imap` 与 `mail-pop3` 共用的入站邮件模型。RFC 5322 报文解析为 `InboundMail`，含正文、普通附件 `InboundAttachment` 与内联资源 `InboundInlineAsset`，大小受 `InboundMailLimits` 限制，防邮件炸弹。开启 `object-store` 时附件可直接存入对象存储 | [mail README](../../crates/plugins/docs/MAIL.md) |
| MailFake、RecordedMail、RecordedAttachment、SmtpChannel、SmtpChannelMessage、SmtpChannelAttachment | 邮件测试替身与通知邮件通道：`MailFake` 在测试中拦截发信并记录 `RecordedMail` 与 `RecordedAttachment`；`SmtpChannel` 将 `NotifyPlugin` 接入 SMTP 通道，发送 `SmtpChannelMessage` 与 `SmtpChannelAttachment` | [mail README](../../crates/plugins/docs/MAIL.md)、[notify README](../../crates/plugins/docs/NOTIFY.md) |
| MailPlugin、MailConfig、MailAccountConfig、MailAuth、MailAuthMechanism、MailTlsMode、MailCapability、AppCtxMail、Mailer、MailAddress、MailMessage、MailAttachment、MailAttachmentData、MailReceipt、MailError | SMTP 发信插件。注册 `MailPlugin`（`MailConfig`、`MailAuthMechanism`、`MailTlsMode`、`MailCapability`）后经 `AppCtxMail` 取 `Mailer`，多账号可用 `MailAccountConfig` 与 `MailAuth`（Password/XOAUTH2）动态建连。用 `MailAddress`、`MailMessage`、`MailAttachment`（`MailAttachmentData`）写信，发出后得 `MailReceipt`，错误为 `MailError` | [mail README](../../crates/plugins/docs/MAIL.md) |
| NotifyChannel、ChannelDelivery、ChannelOutcome、HttpChannel | 接入自定义通知渠道：实现 `NotifyChannel` 处理 `ChannelDelivery` 并返回 `ChannelOutcome`（`Delivered`、`Dropped`、`RetryAfter` 或不可重试直接进死信的 `Uncertain`）；普通 Webhook 可直接用内置 `HttpChannel`（配合 `Channels` 与 `Notification`） | [应用通道](../../crates/plugins/docs/NOTIFY.md#应用通道) |
| SmsProvider、SmsSendFuture、SmsChannel、SmsMessage、SmsOutcome、SmsReceipt、SmsError | 不绑定厂商的短信接口（`notify`）。同步发 OTP 时直接调 `SmsProvider`，返回三种结果之一的 `SmsOutcome`（含 `SmsReceipt`），错误为 `SmsError`。异步通知经 `SmsChannel` 从 Outbox 投递，`Uncertain` 不重试 | [Notify README](../../crates/plugins/docs/NOTIFY.md) |
| SmsReceiptResolver、SmsCapabilities、SmsDeliveryStatus、SmsReportOutcome、SmsDeliveryReport、SmsDeliveryReceipt、SmsReportFuture | 短信回执查询与推送解析可选契约（`notify`）：以 `SmsCapabilities` 声明能力，经 `SmsReceiptResolver` 主动查单返 `SmsDeliveryReport`（`SmsReportOutcome`/`SmsDeliveryStatus`/`SmsReportFuture`）或解析 `SmsDeliveryReceipt` | [Notify README](../../crates/plugins/docs/NOTIFY.md) |
| SmsRouter、SmsAttemptTrace、SmsDispatchResult | 在多个短信通道间选路和切换（`notify`）。按 `(region, scene)` 四级选路，主通道 `Rejected` 自动切到备用通道，遇 `Uncertain` 立即停止，不再换通道；过程记入 `SmsAttemptTrace` 与 `SmsDispatchResult`。它实现了 `SmsProvider`，可直接交给 `SmsChannel` | [Notify README](../../crates/plugins/docs/NOTIFY.md) |
| WebPushChannel、WebPushConfig、WebPushCredentialResolver、WebPushCredentialFuture、WebPushSubscription、WebPushMessage、WebPushNotification、WebPushNotificationAction、DeclarativeWebPushNotification、WebPushUrgency、WebPushError | RFC 8292 VAPID ES256 与 RFC 8291 `aes128gcm` Web Push 通道（`notify-webpush`）：`WebPushChannel` 投递 `WebPushMessage`（含展示载荷与 Declarative 8030），支持同步发送、动态凭据解析与 410/404 退订回调 | [Notify README](../../crates/plugins/docs/NOTIFY.md) |

#### 国际化与通用工具

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| Accepts、not_acceptable | HTTP `Accept` 请求头内容协商提取器：handler 参数写 `Accepts` 并调 `negotiate(&["application/json", "text/csv"])` 选出匹配格式，均不匹配时自动回 406 `not_acceptable` | [多语言、模板与 SSE 教程](../guide/21-i18n-templates.md) |
| BusinessDay、floor_bucket_secs、KeyedDiff、LruCache、BackoffPolicy、JitterMode、TokenBucket、TokenBucketOutcome、Retryable、CidrSet | `kxed-utils` 提供按时区划分业务日、计算时间桶起点、键值差异、缓存、退避、令牌桶和网段匹配。用 `redact::mask_header_value` 或 `redact::mask_header_map` 隐藏请求头中的敏感值和内嵌 URL 凭据 | [通用工具](../../crates/utils/README.md) |
| Catalog、Locale、I18n、I18nIntegrityReport | `Locale` 是语言标签（带文字方向 `TextDirection`），`Catalog` 存翻译词条（由 `CatalogBuilder` 构建，与动态覆盖层 `OverlayCatalog` 都实现 `CatalogLookup`，`export_prefix` 按前缀导出静态前端词库）。`ctx.i18n()?` 返回 `I18n`，翻译可带参数 `MessageArg`，也格式化数字、货币和日期（`DateLength`；协商入参 `LocaleInputs`，报错 `I18nError`）。`./app i18n check` 用 `check_catalog_integrity` 检查词库，输出 `I18nIntegrityReport`（含 `SyntaxIssue`、`LocaleKeyIssue`、`PlaceholderMismatch`） | [i18n README](../../crates/plugins/docs/I18N.md#写法) |
| DynamicTranslations、I18nDbConfig、TranslationEntry、TranslationUpdated | 数据库动态多语言覆盖能力（`i18n-db` feature）：通过 `DynamicTranslations` 读写 `kxed_translations` 中的 `TranslationEntry`，经 `TranslationUpdated` 全节点广播与 `I18nDbConfig` 定时轮询热更新 `OverlayCatalog` | [i18n README](../../crates/plugins/docs/I18N.md) |
| read_messages、write_messages、MessageEntry | 逐条读写 FTL：`read_messages` 按顺序给出每条消息的键、正文和变量（`MessageEntry`），`write_messages` 核对后写回一份 FTL，供翻译流程使用 | [逐条读写 FTL](../../crates/i18n/README.md#逐条读写-ftl) |
| NumberOptions、PluralKind | `I18n::format_number_with` 的小数位与分组选项，以及 `I18n::plural_category` 的数量或序数用途 | [数字、金额与日期](../../crates/i18n/README.md#数字金额与日期) |
| publish_messages、restore_messages、MessageRelease、MessageTarget、MessageReleaseError、check_message_sources、MessageSourceIssue、MessageSourceProblem | 客户端文案发布（`i18n-delivery` feature）：`check_message_sources` 列出键名、变量与空值问题（`MessageSourceIssue`），通过后经 Delivery 签名分包下发，`restore_messages` 以更高构建号重发旧内容，`@kxed/fluent` 读取 | [发布客户端文案](../../crates/plugins/docs/I18N.md#发布客户端文案) |
| EntropySource、OsEntropy、Commitment、Reveal、Seed、DrawError | 可公开验证的公平随机抽取组件（`draw` feature）：通过可插拔熵源 `EntropySource`（默认 `OsEntropy`）提供无偏洗牌与抽取；开局前公开哈希承诺 `Commitment`，结束后公布随机种子 `Seed` 与揭示值 `Reveal` 供任何人验算结果未被篡改（异常返 `DrawError`） | [随机抽取](DRAW.md) |
| Features、FeatureSnapshot、FeatureRollout、FeaturesPage | `SettingsPlugin::with_feature` 通过 `FeatureRollout` 指定默认放量策略。应用用 `Features` 或 `FeatureSnapshot` 查询开关，失败返回 `FeaturesError`；路由挂 `RequireFeature`（`RequireFeatureService`）后只在开关开启时放行。`FeaturesPage` 支持全局和指定范围的设置，默认按 `Features::Action::"ManageFeatures"` 授权 | [功能开关与灰度放量](../../crates/plugins/docs/FEATURES.md) |
| I18nPlugin、RequestLanguage、LocaleCookie、AppCtxI18n、SiteI18n、SiteI18nConfig、LanguageSetup | 为每个请求协商语言的插件。`I18nPlugin` 的词库可来自磁盘目录（`with_dir`）、代码里的 FTL（`with_locales`/`with_bundle`/`with_bundles`）或站点专属词库（`with_site_dir`/`with_site_catalog`、`[i18n.sites.*]`）。`RequestLanguage` 与 `SiteI18n` 先查站点词库，再回退全局；`LocaleCookie` 为语言切换响应头 | [多语言、模板与 SSE 教程](../guide/21-i18n-templates.md) |
| kxed-utils、EncodingError、CompressionError、Sha256Hasher、TimeError、IdError、CidrError | Layer 0 通用纯算法与工具包（`kxed::utils`）的错误与哈希类型，涵盖编码解码、有界流式解压（`gunzip_bounded` / `inflate_bounded`）、流式 SHA-256（`utils-crypto`）、时间解析分桶、ID 生成与 CIDR 解析 | [kxed-utils README](../../crates/utils/README.md) |
| AtomicFile、Durability、PendingRename | 单文件替换。异步写入器在提交时选择刷新或同步，同步编码器可接收临时文件句柄，写完后用凭证提交 | [文件写入](../../crates/utils/README.md#原子替换单个文件) |
| kxed::utils::col、kxed::utils::fs、kxed::utils::net、kxed::utils::text、kxed::utils::codec | Layer 0 的通用工具。`col` 变换切片与集合、深度合并 JSON 和按路径读取；`fs` 的 `atomic_write` 先写同目录临时文件，`sync_all` 后 `rename`，写入是原子的。`net` 判定 CIDR、回环与公网地址以防 SSRF，识别 IPv6 内嵌段（IPv4-mapped/NAT64/SIIT/6to4/Teredo/ISATAP）。`text` 处理大小写、切片、HTML/XML 转义（无特殊字符时零分配）与文件名清洗；`codec` 提供常量时间字节比对（`is_constant_time_eq`）、严格百分号解码与 `form-urlencoded` 解析 | [kxed-utils README](../../crates/utils/README.md) |
| Money、Currency、MoneyError | 金额类型（`kxed::money` / `kxed::utils::money`，默认可用），不用 `f64`，以最小货币单位 `i64` 存储，大额汇总用 `i128`。内置活跃 ISO 4217 币种（0/2/3 位小数与符号/前后缀）与 `USDT`/`USDC`，`Currency::custom` 可加 `[A-Z0-9]{2,8}` 币种码，没有专属符号时显示为 `<code> <amount>`，非法码返 `InvalidCurrencyCode`。同币种才能运算且检查溢出，跨币种返 `CurrencyMismatch`；Fly 配套 `MoneyColumn`、`MoneyEntry` 与 `MoneyInput` | [kxed-utils README](../../crates/utils/README.md) |
| RouteLocaleRule、extract_path_locale、build_locale_prefix_redirect | 按路由前缀设置多语言规则（`i18n`）。`RouteLocaleRule` 取最长匹配前缀，可单独指定 `SiteLocalePolicy`、协商模式、Cookie 名与是否提取 `/{locale}`。`extract_path_locale` 从路径取语言，`build_locale_prefix_redirect` 构造 302 跳转 | [i18n README](../../crates/plugins/docs/I18N.md) |
| SettingsField、SettingsFieldKind、SettingsPage | `#[derive(SettingsGroup)]` 生成字段元数据 `SettingsField` 和控件类型 `SettingsFieldKind`。`SettingsPage<T>` 在 Fly 面板中提供配置表单，默认按 `Settings::Action::"ManageSettings"` 授权 | [Fly 设置页](../../crates/plugins/docs/SETTINGS.md#fly-设置页) |
| SettingsPlugin、SettingsGroup、AppCtxSettings | 运营可在后台动态修改并实时生效的业务配置：结构体加 `#[derive(SettingsGroup)]`（未修改时取 `Default`），挂载 `SettingsPlugin`（配置 `SettingsConfig`，报错 `SettingsError`）后用 `ctx.settings::<T>().await?`（`AppCtxSettings`）读取并带乐观锁保存 | [settings README](../../crates/plugins/docs/SETTINGS.md) |
| SnowflakeId、SnowflakeGenerator、SnowflakeConfig、IdObfuscator、IdAlphabet、RadixCodec、SqidOptions、SqidCodec、ShortCodeOptions、ShortCodeGenerator、PrefixedId、PrefixedIdCodec、IdFormat、serde_string、serde_opt_string | 按时间排序的 64 位 ID 与 URL 编码（`kxed::id` / `kxed::utils::id`）。`SnowflakeId` 用 63 位，无锁 CAS 生成，防时钟回拨，支持按时间区间扫描；`IdObfuscator` 用 6 轮 Feistel 打乱，去掉相同前缀。编码有 `RadixCodec`（Base36/62/58 与 Crockford Base32）、`SqidCodec`、规则短码 `ShortCodeGenerator`、`PrefixedId` 与 `serde_*` 模块 | [kxed-utils README](../../crates/utils/README.md) |
| TemplatesPlugin、Templates、SiteTemplatesConfig、Rendered、render_template、render_template_block、EmbeddedTemplates、TemplateFormErrors | 服务端模板 SSR 插件：支持全局与 `[templates.sites.*]` / `with_site_*` 多站点模板命名空间、单二进制嵌入、自动 `kxed` 上下文与局部块刷新，配合 `TemplateFormErrors` 回显校验错误 | [模板手册](../../crates/plugins/docs/TEMPLATES.md) |
| TemplatesPlugin::with_error_pages | 自定义浏览器 4xx/5xx HTML 错误页：写 `TemplatesPlugin::new().with_error_pages("errors")` 渲染 `errors/<status>.html`，多站点按 `SitePolicy` -> 站点配置 -> 全局目录逐级回退（API 仍返 JSON） | [错误页说明](../../crates/plugins/docs/TEMPLATES.md#错误页) |
| UrlBuilder、UrlError、default_port_for_scheme | 按 RFC 3986 解析、规范化和链式构建 URL（`kxed::url` / `kxed::utils::url`，默认可用），无额外依赖，不用 `unsafe`。支持 `http`/`https`/`ws`/`wss`/`ftp`/`ftps`/`sftp`/`ssh`/`redis`/`rediss`/`postgres`/`mysql`/`file`、自定义 scheme、相对路径、`//host/path`、IPv6 与 `{scheme}`/`{host}` 模板。`Debug`/`to_redacted_string` 隐藏密码，默认端口省略，百分号按 RFC 3986 编解码，同源判定用 `origin`/`is_same_origin_as`。解析时遇到 CRLF 等控制字符就报错 | [kxed-utils README](../../crates/utils/README.md) |

#### 测试与错误处理

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| TestConfigExt | 测试配置预设。根据已登记的插件关闭领域事件后台投递，可同时关闭 Mesh | [测试配置](TESTING.md#选择测试配置) |
| acting_as | 集成测试模拟登录：`TestApp::acting_as(principal).await` 直接签发真实凭证并返回带登录态的 `TestClient`，免去每次测试手写登录请求 | [集成测试](TESTING.md#以用户身份发请求) |
| AppErr | 全框架统一的业务与 HTTP 错误类型：携带状态码、机器错误码 `AppErrCode`、字段校验详情（见 `Valid`）与 500 源码位置 `AppErrOrigin`，自动实现 `IntoResponse` 与 `CallFailure` 重试分类 | [SPEC 的 AppErr 与错误响应](SPEC.md#apperr-与错误响应) |
| CallFailure | 所有出站与跨模块错误共用的重试判定 trait：提供 `class()`、`may_have_executed()` 与 `code()`，统一回答「能不能安全重试」（详见下方 [失败分类](#失败分类)） | [SPEC 第 12.1 节](SPEC.md#121-跨能力调用一览) |
| CallRetry | 按错误分类自动重试调用的辅助器：`CallRetry::new(n)`（幂等操作加 `.idempotent()`）自动重跑可重试错误，`run_counted` 返回带实际尝试次数的 `Retried` | [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) |
| CommandOutcome | 集成测试里运行 CLI 子命令的返回结果：`App::call` 在内存里跑完命令后返回包含退出码、stdout 与 stderr 全文的 `CommandOutcome` | [集成测试](TESTING.md) |
| DrainReport | 测试辅助方法 `TestApp::drain_tasks` 的执行统计结果，汇总本轮后台任务成功、失败与进入死信的条数 | [集成测试](TESTING.md#执行-task) |
| ErrorBody、FailureBody、ViolationBody | 跨协议统一序列化错误响应体：包含错误码、提示文本、字段违规明细 `ViolationBody` 与重试分类 `FailureBody`，可与 `AppErr` 无损互转并自动生成 OpenAPI Schema | [SPEC 的 AppErr 与错误响应](SPEC.md#apperr-与错误响应) |
| ErrorCode、RegisteredErrorCode、error_code! | 用 `error_code!` 宏集中定义业务错误码常量（`ErrorCode`），编译期自动注册为 `RegisteredErrorCode` 并导出到接口文档，防止重名冲突 | [SPEC 的 AppErr 与错误响应](SPEC.md#apperr-与错误响应) |
| ErrorReporter、ErrorEvent | 生产异常统一上报接口：`App::report_errors` 注册自定义 `ErrorReporter`（配置错返 `ReportingError`），自动接收 5xx、panic、死信任务等脱敏后的 `ErrorEvent`（对接 Sentry 等告警平台） | [错误上报](ERROR-REPORTING.md) |
| HttpFake、FakeResponse、RecordedRequest | 在测试中模拟第三方响应并核对请求 | [调用第三方 HTTP API](../guide/22-openapi-http-client.md#调用第三方-http-api) |
| Indeterminate | 错误分类之一，代表「请求已发出，不确定对端是否已经执行」（如网络超时 504、未标分类的 500），仅在操作本身幂等时才允许自动重试 | [失败分类](#失败分类) |
| NotExecuted | 将本次调用按未执行处理。队列已满是常见情形。只看到 HTTP 503 时，还要用机器码确认业务结果 | [失败分类](#失败分类) · [写请求排错](ERRORS.md#写请求收到-503-或-504) |
| Settled | 错误分类之一，代表「结果已最终确定，原样重试也只会得到相同错误」（如 400 参数错误、403 无权限、422 校验失败），任何自动重试机制遇到它都会立即停止 | [失败分类](#失败分类) |
| Submission | 集成测试里断言后台任务是否被正确提交的记录项：调 `TestApp::submissions::<T>()` 可取出本进程收到的全部 `Submission`（含任务入参及提交选项；静态队列名在 `TaskSpec::QUEUE`） | [Task 提交断言](TESTING.md#task-提交断言) |
| TestApp | 进程内集成测试服务器：在本地随机端口启动完整应用（解引用至 `Running`，`app()` 取 `&AppCtx`），内置客户端与 Task / Event / WebSocket 推送结果断言 | [TestApp 方法](HTTP.md#testapp-方法) |
| TestClock | 测试时钟：`TestApp::clock()` 返回 `TestClock`，调用 `freeze()`、`travel(duration)` 即可快进时间测试 Token 过期、签名失效与限流窗口，无需真实 `sleep` 等待 | [控制时间](TESTING.md#控制时间) |
| TestCluster、TestClusterBuilder | 多进程集群自动化测试夹具：用 `TestClusterBuilder` 拉起多个真实子进程组建 `TestCluster`，测试结束或 panic 时自动清理全部子进程，不留僵尸进程 | [并行与多进程测试](TESTING.md#并行与多进程) |
| TestResponse、TestClient、TestRequest | 集成测试 HTTP 请求与链式断言工具：`TestApp` 或带身份的 `TestClient` 发出 `TestRequest`，`.await` 后得到 `TestResponse` 并直接调 `.assert_status(200).assert_json(..)` | [HTTP 请求与断言](TESTING.md#http-请求与断言) |
| TestTcp、TestUdp、TestWs、TestWsError | 集成测试的业务 TCP、UDP 与 WebSocket 客户端：由 `TestApp` 直接创建已建连的 `TestTcp`、`TestUdp` 与 `TestWs`（异常为 `TestWsError`），默认带 5 秒收包超时保护防测试卡死 | [WebSocket 测试](TESTING.md#websocket) |

#### 失败分类

业务状态优先于默认分类。收到 `503 ledger_commit_indeterminate` 时先查原单。数据库事务在闭包执行中超时，还要核对回滚结果和外部副作用。见[写请求排错](ERRORS.md#写请求收到-503-或-504)。

跨节点调用、后台任务和出站请求可用 `CallFailure::class()` 判断重试条件。用 `?` 传播错误时，检查转换过程是否保留了原分类。`ResidentCallError` 的 `Business` 和 `Activate` 会沿用内部错误的分类。遇到 `TaskFailure`、`TaskOutputError` 时还要核对具体错误码。

| 方法或机制 | 解决什么问题 | 判定规则 |
| --- | --- | --- |
| `class()` | 返回 `FailureClass` | `NotExecuted` 允许重试，`Indeterminate` 只允许重试幂等操作，`Settled` 不自动重试。`AppErr` 缺少显式分类时，503 映射到 `NotExecuted`，其他 5xx 映射到 `Indeterminate`，其余状态映射到 `Settled` |
| `may_have_executed()` | 判断本次调用是否可能已产生副作用 | trait 默认只对 `Indeterminate` 返回 `true`。例如普通 409 `AppErr` 属于 `Settled`，返回 `false`。`#[derive(CallFailure)]` 对 `Settled` 变体默认返回 `true`，可用 `executed = false` 明确标记未执行 |
| `code()` | 供前端或调用方按错误码写分支逻辑 | 返回稳定的机器错误码字符串（写入 JSON 响应的 `error` 字段） |
| `after_side_effect()` | 外部扣款/发信已成功但后续步骤报错时，阻止上游盲目重发 | 在 `Result` 上调 `.after_side_effect()?`（来自 `AfterSideEffect` trait，产出 `SideEffectFailure` 并自动转回 `AppErr`），会把 `NotExecuted` 改写为 500 `Indeterminate` 并剥除 `Retry-After` |
| 自动重试判定 | Task、`CallRetry` 与持久事件何时重跑 | `class().can_retry(idempotent)` 表示重试资格。`CallRetry::new(n).idempotent()`、`RetryPolicy::idempotent`、`#[task(retry = "at_least_once")]` 和持久订阅都要求调用方处理重复执行，实际重试还有次数和时间限制 |

重试代码写法见 [后台任务的重试与错误分类](../guide/10-tasks.md#重试与错误分类)，完整状态码映射表见 [SPEC 第 12.1 节](SPEC.md#121-跨能力调用一览)。

### Livecell、SDUI 与 Fly

- [组件与页面更新](#组件与页面更新) · [视图与渲染](#视图与渲染) · [布局和导航](#布局和导航) · [表单和字段](#表单和字段)
- [表格和资源操作](#表格和资源操作) · [后台面板和运维](#后台面板和运维) · [账户和租户](#账户和租户)

#### 组件与页面更新

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| Alpine CSP 子集 | 前端交互表达式的安全语法子集：兼容严格 CSP（禁用 `unsafe-eval`），仅允许单条属性读写、函数调用与简单运算，不支持箭头函数与多语句脚本 | [Alpine CSP 子集](../../crates/livecell/docs/LIVECELL.md#alpine-csp-子集) |
| append_html | 长耗时事件处理中途向页面实时追加日志或流式内容：`EventCtx::append_html(target, html)` 通过 WebSocket 提前下发 `Effect::Append`，无需等整个按钮事件结束即可边跑边显示 | [事件中途追加片段](../../crates/livecell/docs/LIVECELL.md#事件中途追加片段) |
| Assets、Script、Style | 页面按需加载的 JS 与 CSS 清单。`Assets` 收集组件依赖的 `Script`（顺序 `ScriptOrder`）与 `Style`，来源为 `AssetSource`，传输描述为 `AssetDescriptor` / `AssetDescriptorSource`，编译期宏生成 `CompiledAsset` / `CompiledRemote`。本地目录覆盖结果为 `AssetOverrideReport`，导出结果为 `AssetPublishReport`，目录错误为 `AssetDirError` | [资产交付](../../crates/livecell/docs/LIVECELL.md#资产交付) |
| cacheable_page、mount_cacheable | 可被 CDN 缓存的匿名公开首屏：用 `LivecellPlugin::cacheable_page` 声明只读页面，首次 GET 不建会话（标记 `DETACHED_PAGE`，违规用私有状态返 `MountError::CacheViolation` / `NotCacheable`），等访客真正点击交互按钮时才动态建连 | [可缓存的匿名首屏](../../crates/livecell/docs/LIVECELL.md#可缓存的匿名首屏) |
| LiveBrowser | 基于真实无头 Chrome 的端到端 UI 测试工具：`LiveBrowser::launch` 打开网页后直接按按钮文字 `click`、按输入框标签 `fill` 并用 `assert_see` 断言页面可见文案，免写脆弱的 CSS 选择器 | [浏览器测试驱动](../../crates/livecell/docs/LIVECELL.md#浏览器测试驱动) |
| Livecell、runtime_error_of | 在普通 HTTP 接口或后台任务里向前端页面主动推送弹窗和刷新信号的句柄：调 `ctx.livecell()?` 获取 `Livecell`（直接操作底层运行时返回的 `RuntimeError` 可用 `runtime_error_of` 转为 `AppErr`） | [事件之外通知用户](../../crates/livecell/docs/LIVECELL.md#事件之外通知用户) |
| LivecellAppCtx、AppCtxLivecell | 页面与后端互相调用的两个入口：后端用 `AppCtxLivecell`（`ctx.livecell()?`）推页面；Livecell 页面组件持有 `LivecellAppCtx`，点击按钮时调 `.call(\|app\| ..)` 提交后台任务或调 Resident（错误经 `PageCallError` 自动转为 `LiveError` 或 `ResourceError`） | [页面动作调用 kxed 能力](../../crates/livecell/docs/LIVECELL.md#页面动作调用-kxed-能力) |
| LivecellLimits | Livecell 运行时的容量与超时保护参数结构体（控制单机最大页面数、单会话页面数、消息大小、上传上限及 `resume_idle_timeout` 等），通过 `LivecellRuntime` 或 `LivecellPlugin::with_limits` 配置 | [LIVECELL 第 7 节](../../crates/livecell/docs/LIVECELL.md#7-页面和状态生命周期) |
| LiveError | Livecell 组件方法的返回错误类型（结果别名 `LiveResult<T>`，底层错误转换 trait `LiveResultExt`）：按 `LiveErrorKind`（`Invalid`、`Forbidden`、`NotFound`、`Conflict`、`Unconfirmed`、`Unavailable`、`Internal`）映射状态码，并携带表单字段错误 `FieldErrors` | [LIVECELL 组件错误](../../crates/livecell/docs/LIVECELL.md#组件错误) |
| LiveNotice、NotificationRecord、NotificationRenderer | 页面右上角实时轻提示消息：`LiveNotice` 投递到用户当前会话后存为 `NotificationRecord`，由 `NotificationRenderer` 渲染为弹窗通知 | [事件之外通知用户](../../crates/livecell/docs/LIVECELL.md#事件之外通知用户) |
| LiveTest | 不启动浏览器的组件单元测试工具：`runtime.test(path, viewer).await` 在内存中挂载页面、模拟填写表单与点击按钮并断言渲染出的 HTML 文本与跳转 | [组件测试驱动](../../crates/livecell/docs/LIVECELL.md#组件测试驱动) |
| morph | Livecell 前端收到服务端新 HTML 后，只对比修改变化了的 DOM 节点、保留输入框光标与滚动位置的局部热更新机制 | [LIVECELL](../../crates/livecell/docs/LIVECELL.md) |
| MountCtx、RenderCtx、QueryCtx、EventCtx | Livecell 组件在不同生命周期阶段接收的上下文：首屏加载收 `MountCtx`，纯同步渲染收 `RenderCtx`（含 `RenderOperation`），只读查询收 `QueryCtx`，用户交互事件收 `EventCtx`（四者与 `ClosureCtx` 均实现多语言 `PageLanguage`） | [LIVECELL 第 7 节](../../crates/livecell/docs/LIVECELL.md#7-页面和状态生命周期) |
| MountCtx::load_async | 首屏先显示、慢数据在后台补上的方法：在 `mount`（仅 `MountReason::Initial` 与 `Navigate`）里调 `load_async` 注册慢查询，页面先渲染骨架屏，查询完成后以 `TopicMessage` 回调 `info` 自动局部刷新 | [mount 期异步加载](../../crates/livecell/docs/LIVECELL.md#mount-期异步加载) |
| MountReason | 区分页面 `mount` 触发原因的枚举：首次打开 `Initial`、站内无刷新跳转 `Navigate` 或节点故障迁移恢复 `Remount`（仅在 `Initial` 里执行记访问日志等一次性副作用） | [LIVECELL 第 7 节](../../crates/livecell/docs/LIVECELL.md#7-页面和状态生命周期) |
| NoticeCopy | 浏览器端断线重连、未保存离开确认等内置系统提示的多语言文案包，随页面语言切换自动更新 | [内置提示的文案](../../crates/livecell/docs/LIVECELL.md#内置提示的文案) |
| page root、page region | Livecell 页面 DOM 的两层容器：`page root` 是持有连接凭证的外层 `<main>`，站内导航期间保持不变；`page region` 是内部 `id="lc-{page}"` 的业务内容区，局部刷新替换它 | [LIVECELL 第 6 节](../../crates/livecell/docs/LIVECELL.md#6-render-和-morph) |
| PageLanguage、Language | Livecell 与 SDUI 组件读取当前页面协商语言与翻译词条的接口（组件上下文实现 `PageLanguage`，独立值类型为 `Language`，HTTP 提取器为 `RequestLanguage`） | [LIVECELL 界面语言](../../crates/livecell/docs/LIVECELL.md#界面语言) |
| ProcedureRunner、Procedures、OwnedProcedures、current_procedures、ProcedureInfo、ProcedureUsage、LiveProcedures | 在 Livecell 页面里直接调用后端 procedure，带当前用户身份。组件内用 `LiveProcedures` 的 `ctx.call(proc, input)` 或 `ctx.procedures()`（`Procedures` / `OwnedProcedures` / `current_procedures()`）。调用由宿主注入的 `ProcedureRunner` 执行（用途 `ProcedureUsage`，描述 `ProcedureInfo`） | [LIVECELL 调用 procedure](../../crates/livecell/docs/LIVECELL.md#调用-procedure) |
| Remount | 承载页面的后台节点重启或发版下线时，浏览器自动携带页面状态快照和用户填了一半的表单数据，在新节点上恢复页面的机制 | [LIVECELL 状态恢复](../../crates/livecell/docs/LIVECELL.md#83-状态恢复) |
| ResourceMutation | Fly Resource 写操作成功后交给宿主写入操作审计日志的载荷，携带实体名、操作名、受影响记录 ID 列表与脱敏后的变更数据 | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |
| RouteSkeleton | 点击菜单跳转、响应较慢时显示的页面骨架屏形状。用 `NavigationItem::skeleton` 或 `Link::skeleton` 指定 `List`、`ListSelectable`、`ListMedia`、`ListMediaSelectable`、`ListSearch`、`Form`、`TabbedForm`、`Detail`、`Dashboard`。`Shape` 由 `Table::route_skeleton`、`RouteSkeleton::form` 和 Fly 的 Resource 按真实声明推出，不手写 | [LIVECELL 第 3 节](../../crates/livecell/docs/LIVECELL.md#3-html-与浏览器运行时) |
| stream_insert、stream_delete、StreamAt | 高频大列表（如实时日志流、聊天消息流）的增量插入与删除：调 `EventCtx::stream_insert` / `stream_delete`（下发 `Effect::StreamInsert` / `StreamDelete`，位置由 `StreamAt` 指定）直接在浏览器端按 key 增删单行，服务端内存不随列表增长 | [LIVECELL 列表差量](../../crates/livecell/docs/LIVECELL.md#列表差量) |
| StreamSpec、StreamItem、LiveStream | 让页面组件自动订阅实时数据流的机制：组件在 `streams()` 中返回 `StreamSpec`（对接流式 procedure 或自定义 `LiveStream`；单次事件流用 `EventCtx::start_stream`），每个元素以 `StreamItem` 交给 `on_stream` 实时更新界面。溢出或流报错时不再推送，浏览器重挂整页，组件在 `mount` 里重新取快照 | [LIVECELL 组件的流](../../crates/livecell/docs/LIVECELL.md#组件的流) |
| UploadHandler、UploadCtx | 上传处理器。`UploadHandler::new_with_ctx` 和 `current_upload_ctx()` 可读取服务端提供的路径、资源、记录 ID 与控件元数据。接入节点找不到页面时，上下文可能为空，写入前仍要鉴权 | [读取上传上下文](../../crates/livecell/docs/LIVECELL.md#读取上传上下文) |
| UploadRequest、UploadedFile、ObjectStoreUploads | 处理器读取上传请求 `UploadRequest`，返回文件描述 `UploadedFile`。用 `ObjectStoreUploads::handler()` 保存对象，提交表单时用 `verifier()` 验证令牌 | [上传处理与令牌](../../crates/livecell/docs/LIVECELL.md#读取上传上下文) |
| Viewer、RequestViewer | Livecell 页面内代表当前访问者的可信身份类型 `Viewer`（由服务端给出，前端不能伪造）；在普通 HTTP 接口里需要复用 Fly 服务时，用提取器参数 `RequestViewer` 获取同一身份（与后端 `Identity` 的区别见[平行类型](#平行类型)） | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |
| ViewerProfile | 管理后台右上角展示的当前用户昵称、头像、角色名与所属租户列表（由 `PanelAccess::profile` 提供，仅作界面展示，不作权限判断依据；与 `AccountProfile` 区别见[平行类型](#平行类型)） | [FLY Panel](../../crates/livecell/docs/FLY.md#panel) |
| 内置提示文案 | 前端运行时自带的系统级提示词（如断线、未保存离开提示），由 `Layout::document` 注入页面属性，可在业务翻译文件中写同名 `livecell-*` 键覆盖定制 | [内置提示的文案](../../crates/livecell/docs/LIVECELL.md#内置提示的文案) |
| 界面语言（page locale） | 页面首次打开时在 `i18n.supported` 支持列表中协商选定并绑定的显示语言，整张页面的组件与提示词统一按该语言翻译 | [LIVECELL 界面语言](../../crates/livecell/docs/LIVECELL.md#界面语言) |

#### 视图与渲染

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| Asset、ViewAsset、AssetCollector、HtmlBuffer、PreEscaped、AttrBag、AttrStr、GlobalAttributes、HtmlElement、IntoOptionalAttr、RenderAttrs、RenderAttrValue | `kxed-view` HTML 渲染基础类型。`HtmlBuffer` 拼接 HTML 并转义文本与属性，`PreEscaped` 的内容不转义。`AttrBag`、`AttrStr`、`GlobalAttributes`、`HtmlElement`、`IntoOptionalAttr`、`RenderAttrs`、`RenderAttrValue` 提供类型化属性与元素构建；`Asset`（在 Livecell 侧重导出为 `ViewAsset`）与 `AssetCollector` 在渲染期间收集页面脚本与样式资产 | [LIVECELL 组件](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| BlockArena、BlockSnapshot、DynamicSlot、SlotId、ListKey、KeyedItemSnapshot、TemplateDef、SnapshotRenderOp、DiffScratch、PatchFlags | `kxed-view` 按块保存快照并比对差异：`BlockArena` 复用内存构建静态模板定义 `TemplateDef` 与动态槽位快照 `BlockSnapshot`（槽位索引 `SlotId`、动态值 `DynamicSlot`、键值列表项 `ListKey` / `KeyedItemSnapshot`）；`DiffScratch` 与 `PatchFlags` 驱动差异比对并产出 `SnapshotRenderOp` | [LIVECELL 组件](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| ComponentCache、DepStore、DepTracker、DepEpoch | `kxed-view` 组件级依赖追踪与缓存：`DepStore` 与 `DepEpoch` 记录细粒度读依赖代次，`DepTracker` 在渲染期采样依赖集合，`ComponentCache` 在依赖未变时直接复用子树快照以跳过重复求值 | [LIVECELL 组件](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| Document、HeadTag、Slot、PageChrome、StaticDocumentOptions | 首屏完整 HTML 文档组装结构：`Layout::document` 与 `Layout::static_document`（配置项 `StaticDocumentOptions`）将头部标签 `HeadTag`、正文插槽 `Slot` 与页面标题状态码 `PageChrome`（来自 `LiveComponent` / `MountedPage`）拼装成统一 `Document`（结构非法返 `DocumentError`） | [页面文案与 Document](../../crates/livecell/docs/SDUI.md#页面文案与-document) |
| SchemaComponent、SchemaNode、PreparedField | 写自定义 SDUI 组件与表单控件时用。布局组件实现 `SchemaComponent`（转为 `SchemaNode` / `IntoSchema` / `SchemaSource`，由 `RenderCtx` / `SchemaRender` 渲染）。表单控件实现 `AsField`，产出带 `FieldChrome` / `FieldSlots` 的 `PreparedField` 及前端绑定属性（`LiveBinding`、`Dehydrate`、`TextTransform`、`StateAttributes`、`StateAttrs`、`StateTrigger`） | [自定义 Field 指南](../../crates/livecell/docs/LIVECELL-COMPONENT.md#3-自定义-field) |
| ScopedRuntime、RuntimeId、ReactiveLimits、Signal、Memo、OwnerId、EffectId、LiveCounts、BindingTarget、BindingTree、MountOp、MountBatch | `kxed-view` 细粒度响应式运行时：每个页面在 `ScopedRuntime`（隔离标识 `RuntimeId`、配额上限 `ReactiveLimits`、存活计数 `LiveCounts`）内创建 `Signal`、`Memo`、所有者作用域 `OwnerId` 与副作用 `EffectId`。绑定树由 `BindingTree` / `BindingTarget` 维护，首次挂载与增量变更汇入 `MountBatch`（含 `MountOp`） | [LIVECELL 组件](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| View、DynView、BoxView、CompiledView、Lazy、RenderSsr、RenderSsrExt、RenderSink、EvalMode、RenderKey、ScopeHasher、EventRegistry、EventHandler、EventScope、EventPath、EventPathSegment、DispatchOutcome | `kxed-view` 视图契约与事件分发：`View`（及类型擦除封装 `DynView` / `BoxView`、静态编译体 `CompiledView`、惰性包装 `Lazy`）通过 `RenderSsr` / `RenderSsrExt` 向 `RenderSink` 输出首屏 HTML，也按 `EvalMode` 采集快照或求值槽位。`RenderKey` 与 `ScopeHasher` 标识动态子树作用域。DOM 事件按路径定位和分发，涉及 `EventRegistry`、`EventHandler`、`EventScope`、`EventPath`、`EventPathSegment` 与 `DispatchOutcome` | [LIVECELL 组件](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| view!、RenderSink、PreEscaped | `view!` 把传入的普通字符串当作文本转义。`RenderSink` 接收渲染结果并收集组件资产。`PreEscaped` 会跳过转义，只能接收已确认安全的 HTML | [组件开发](../../crates/livecell/docs/LIVECELL-COMPONENT.md) · [视图](../../crates/view/README.md) |
| WireTemplateId、WireTemplateDef、HydrateManifest、PatchOp、KeyedPatchOp、JsonPatchFrame、BinaryPatchFrame | `kxed-view` 线协议补丁与水合结构：`WireTemplateId` 与 `WireTemplateDef` 描述下发给浏览器的静态模板骨架，`HydrateManifest` 随首屏注入激活信息；增量更新编码为 `PatchOp` / `KeyedPatchOp` 并封装进 `JsonPatchFrame` 或紧凑 `BinaryPatchFrame` | [LIVECELL 组件](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |

#### 布局和导航

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| Alert、Progress、Skeleton、Spin | 加载态与状态反馈组件：横幅提示 `Alert`（`AlertKind`），空数据占位 `EmptyState`，加载转圈 `Spin` 与遮罩 `LoadingOverlay`，骨架屏 `Skeleton` / `SkeletonBlock`，条形进度 `Progress`（`ProgressKind`、`ProgressStatus`），环形/半圆进度 `RingProgress`（`RingSection`）与 `SemiCircleProgress`（`SemiCircleLabelPosition`、`SemiCircleOrientation`），结果状态 `ResultStatus` | [SDUI 反馈组件](../../crates/livecell/docs/SDUI.md#反馈) |
| Badge、Tag、Avatar、Timeline | 数据展示小部件：徽标 `Badge`（`BadgeVariant`）、标签 `Tag`、行内代码 `Code`、角标 `Indicator`（`IndicatorPosition`）、分割线 `Divider`（`DividerLabelPosition`、`DividerOrientation`）、头像 `Avatar` / `AvatarGroup`、图片 `Image`（`ImageFit`）、关键词高亮 `Highlight`、快捷键 `Kbd`、长文折叠 `Spoiler`、卡片 `Card` / `CardSection`、时间轴 `Timeline` / `TimelineItem`（`TimelineMode`、`TimelineSide`）、`JsonView` 与数字格式化 `NumberFormatter` | [SDUI 数据展示组件](../../crates/livecell/docs/SDUI.md#数据展示组件) |
| Builtin、BuiltinMessage | 编译进二进制的内置多语言词条包：`Builtin` 存放静态 FTL 翻译字典（`BuiltinMessage` 引用单条词条），通过 `LivecellPlugin::with_messages` 挂载 | [SDUI 界面语言](../../crates/livecell/docs/SDUI.md#界面语言) |
| ChartWidget、Stat、GaugeChart、Widgets、JsIsland | 看板图表与前端孤岛组件：`Widgets` 排版实现 `Widget`（`WidgetChrome`、`WidgetStatus`）的卡片；含基于 ECharts（`ECHARTS_VERSION`、`ChartRenderer`、`ChartTheme`）的 `ChartWidget`（`ChartKind`、`ChartSeries`、`ChartNumberFormat`、`SliceLabels`、`SankeyNode`、`SankeyLink`、`BoxplotGroup`、`ScatterPoint`、`ScatterSeries`）与 `GaugeChart`（`GaugeIndicator`、`GaugeSweep`）、含迷你图（`Bounds`、`Plot`）的 `Stat` / `StatWidget`（`StatNumber`、`StatTrend`）以及桥接组件 `JsIsland` | [只读详情与仪表盘](../../crates/livecell/docs/SDUI.md#只读详情与仪表盘) |
| Color、Variant、Icon、IntoIcon、IconPosition、ThemeMode、ElementKind、ChoiceControlKind | 界面主题与视觉样式枚举：语义主色 `Color`、按钮边框填充形态 `Variant`（`Default`、`Filled`、`Light`、`Outline`、`Subtle`、`Transparent`、`White`）、内置强类型图标 `Icon` 及其转换契约 `IntoIcon`、图标左右位置 `IconPosition`、亮暗色模式 `ThemeMode`、样式槽位 `ElementKind` 与单选多选形态 `ChoiceControlKind` | [SDUI 设计系统](../../crates/livecell/docs/SDUI-DESIGN.md) |
| GlobalSearch、GlobalSearchSource | 管理后台顶栏的跨模块全局搜索框：`GlobalSearch`（持有 `GlobalSearchState`、`SearchEvent`、`SearchStatus`）将 `SearchQuery` 并发发给实现 `GlobalSearchSource`（或闭包包装器 `SearchLoader`）的数据源，汇总展示分组 `SearchResult`（失败返 `GlobalSearchError`） | [SDUI 布局与导航](../../crates/livecell/docs/SDUI.md#布局与导航) |
| HeatmapOverlay | 基于原生 Canvas 2D 的页面热力图叠加层卡片：支持点击径向热力与滚动触达双模式（`HeatmapOverlayMode`、`HeatmapPalette`）、热点坐标与触达段（`HeatmapPoint`、`ReachSegment`）以及受控沙箱底图（`HeatmapBackdrop`），随容器宽度等比缩放 | [高级分析图谱与热力图叠加层](../../crates/livecell/docs/SDUI.md#高级分析图谱热力图叠加层与客户端岛屿jsisland) |
| Infolist、TextEntry | 记录详情页的只读字段列表组件：`Infolist`（支持分栏 `Split` 与排布 `DescriptionsLayout`）渲染实现 `InfolistEntry` 的条目（外壳 `Entry` 含 `EntryAlign`、`EntryWeight`、`EntryDefault`，解析态 `PreparedEntry`）；内置 `TextEntry`、`NumberEntry`、`MoneyEntry`、`DateEntry`、`BooleanEntry`、`CodeEntry`、`ColorEntry`、`IconEntry`、`ImageEntry`、`UrlEntry`、`ListEntry`、`KeyValuesEntry`、`RepeatableEntry`、`JsonEntry` | [只读详情与仪表盘](../../crates/livecell/docs/SDUI.md#只读详情与仪表盘) |
| Label、IntoLabel | Fly 侧边栏菜单项的名称与图标封装：参数写 `impl IntoLabel` 既可传固定字符串，也可传 `Label::new(\|lang: &Language\| ..)` 按当前页面语言动态翻译菜单名（区别于每次重绘求值的 `ClosureCtx`） | [FLY Panel](../../crates/livecell/docs/FLY.md#panel) |
| List、ListState、ListPaging | 简洁卡片/条目列表组件：`List` 渲染 `ListState` 中的数据，支持传统页码或「加载更多」两种翻页模式 `ListPaging`（`Pages` / `LoadMore`，文案配置为 `ListTexts`） | [SDUI 表格](../../crates/livecell/docs/SDUI.md#表格) |
| Navigation、NavigationItem、PanelLayout | 后台管理系统的整体外壳与导航菜单：`PanelLayout`（支持菜单布局 `NavigationMode` / `Layout`、宽度 `ContentWidth`、Logo `Brand`、暗色开关 `ThemeSwitch`、二级菜单 `SubNavigation`、面包屑 `Breadcrumb` / `BreadcrumbItem`）根据 `Navigation`（`NavigationGroup`、`NavigationItem`、`NavigationBadge`、`NavigationActive`）并经 `NavigationAccess`（`NavigationAccessFn` / `AllowAllNavigation`）过滤权限后渲染出 `ResolvedNavigation`（`ResolvedGroup` / `ResolvedItem`） | [SDUI 布局与导航](../../crates/livecell/docs/SDUI.md#布局与导航) |
| NotificationDuration、NotificationPosition、NotificationTheme | 页面轻提示 `Notification` 的停留时长（含不自动关闭的 `Persistent`）、显示位置（默认右上角）与最大同屏显示条数配置 | [SDUI 反馈](../../crates/livecell/docs/SDUI.md#反馈) |
| OfflineNotice | 网络断开超过 1 秒时在页面底部出现、重连后自动消失的「连接已断开，正在重连」提示条（Fly 面板已默认内置） | [SDUI 反馈](../../crates/livecell/docs/SDUI.md#反馈) |
| PhonePreview | 带手机外框的页面预览组件，支持自定义空状态文案与延迟加载预览内容，常搭配 `Grid::sidebar` 固定宽侧栏排布 | [SDUI 数据展示组件](../../crates/livecell/docs/SDUI.md#数据展示组件) |
| QrCode、render_qr_svg | 纯 Rust 本地二维码展示组件与 SVG 渲染函数：`QrCode::make` 接收文本或 URI（如 `otpauth://`、`tg://`）在服务端生成白底黑码 `<svg>`，`QrCode::from_svg` 包裹调用方预渲染的片段，底层由 `render_qr_svg` 编码（Version 1..=14，上限 458 字节，零外部图片请求） | [SDUI 数据展示组件](../../crates/livecell/docs/SDUI.md#数据展示组件) |
| Size、TableDensity（尺寸与密度） | 组件尺寸与表格行高枚举：`Size` 提供 `Xs`、`Sm`、`Md`、`Lg`、`Xl` 五档控件大小，每档另有 `Compact` 与 `Input` 前缀的变体（弹窗宽度另用 `OverlaySize`）；`TableDensity` 是表格行高的 `Large`、`Middle`、`Small` 三档（缺省 `Middle`，同步写入 URL 与 `data-density`） | [SDUI 尺寸体系](../../crates/livecell/docs/SDUI-DESIGN.md#尺寸体系) |
| Surface（容器外观） | 控制卡片、分组框与折叠面板边框背景的枚举：`Auto`（最外层带卡片框，嵌套在内层时去掉边框）、`Card`、`Plain`、`Filled`、`Separated`（只用于折叠面板的分块外观） | [SDUI 容器外观](../../crates/livecell/docs/SDUI.md#容器外观) |
| Tree、TreeNode、TreeState | 支持懒加载、勾选联动与拖拽排序的树形组件：`Tree` 渲染 `TreeState` 中的 `TreeNode`（懒加载用 `TreeLoader` / `TreeError`），处理展开点击 `TreeEvent`、拖拽移动 `TreeMove`（`DropPosition`：`Before`/`After`/`Inside`）与父子勾选 `TreeCheckState`（`ShowChecked`：`All`/`Parent`/`Child`） | [树与 TreeSelect](../../crates/livecell/docs/SDUI.md#树与-treeselect) |
| ViewState、StatusView、ResultView | 页面区域多状态统一渲染器：根据 `ViewState`（`Ready`、`Loading`、`Empty`、`Error`、`Forbidden`、`NotFound`），由 `StatusView` 自动切换正常内容、加载中、空状态或带操作引导页 `ResultView` | [SDUI 反馈](../../crates/livecell/docs/SDUI.md#反馈) |

#### 表单和字段

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AccountForm、AccountPage、SimplePage | 登录页与两步验证页专用的原生 HTTP POST 表单组件：`AccountPage` 组合 `AccountForm` 与 `AccountInput`（密码不进入 Livecell 页面状态快照），包裹在窄卡片外壳 `SimplePage` 中提交 | [SDUI 认证表单](../../crates/livecell/docs/SDUI.md#认证表单) |
| Affix、Popover、Tooltip、Menu、Anchor | 悬浮层、抽屉、弹窗与页内锚点组件：气泡提示 `Tooltip`、`Popover`、`HoverCard`、`Popconfirm`（方向 `OverlayPlacement`），弹窗 `Modal` 与抽屉 `Drawer`（方向 `DrawerPlacement`、开关 `DrawerToggle`），吸顶固定 `Affix`（`AffixPosition`），下拉菜单 `Menu` / `MenuItem`（`MenuPlacement`），目录锚点 `Anchor` / `AnchorLink`（`AnchorDirection`、`AnchorVariant`） | [SDUI 浮层](../../crates/livecell/docs/SDUI.md#浮层) |
| Autocomplete、Cascader、TreeSelect、Transfer、TagsInput、Mentions | 进阶输入选择器组件：自动补全 `Autocomplete`（`AutocompleteOption`）、多级联动 `Cascader`（`CascaderOption`）、下拉树 `TreeSelect`、双栏穿梭框 `Transfer`（`TransferItem`）、多标签输入 `TagsInput` 与 `@` 提及框 `Mentions`（`MentionOption`、`MentionQuery`） | [SDUI 选择器字段](../../crates/livecell/docs/SDUI.md#选择器字段) |
| Builder、Repeater、KeyValue、FileUpload、ImageUpload | `Builder` 按类型拼装内容块（`BuilderBlock` / `BuilderType`），`Repeater` 增删子表单（`RepeaterItem` / `RepeaterColumn`）。`KeyValue` 编辑键值对或币种金额（`KeyValueEntry`），可用 `key_options`、`value_money`、`json_object`、`currency_money` 读写 JSON object 并校验定点数。`FileUpload`、`ImageUpload` 上传文件和图片（布局 `FilePanelLayout`、白名单入参 `IntoAccept`），前后端都校验，可走 Multipart 或直传对象存储 | [SDUI Schema 与求值](../../crates/livecell/docs/SDUI.md#schema-与求值) |
| Closure、IntoClosure、ClosureCtx | 让组件属性既能传固定常量也能传动态闭包的统一抽象：方法参数写 `impl IntoClosure<T>`（内部包为 `Closure<T>`），每次页面重绘时传入 `ClosureCtx` 动态计算最新文案或显隐状态 | [SDUI Schema 与求值](../../crates/livecell/docs/SDUI.md#schema-与求值) |
| CodeEditor、MarkdownEditor、RichText | 三种富文本与代码编辑器字段：带语法高亮的 `CodeEditor`（语言 `CodeSyntax`）、带工具栏 `MarkdownButton` 与实时预览的 `MarkdownEditor`，以及取值为 HTML 字符串的富文本编辑器 `RichText`（工具栏 `RichTextTool`，预设 `RichTextPreset`，应用级默认 `RichTextDefaults`，Jodit 版本 `RichTextEdition`；外部图片转存的入参是 `ImportRequest`，长正文的分片是 `UpdatePart`） | [SDUI 编辑器字段](../../crates/livecell/docs/SDUI.md#编辑器字段) |
| Condition（本地联动条件） | 在浏览器里直接控制表单字段显隐的规则，不请求服务端：如 `Condition::field("type").eq("company")` 挂到 `visible_when`，同时控制前端实时显隐与后端提交校验范围 | [本地联动](../../crates/livecell/docs/SDUI.md#本地联动-visible_when) |
| DatePicker、RangePicker、TimePicker | 日期与时间字段有 `DatePicker`、`DateTimePicker`、`TimePicker`，以及产出 `DateRange` 的起止区间选择器 `RangePicker`。日历可切到服务端月历及 `CalendarLevel` 的 `Month` / `Year` 视图。`DatePicker` 的 `Day` 级与 `DateTimePicker` 可按 `ViewerTimezone` 或指定的 IANA 时区显示，提交时转成 UTC | [SDUI 日期字段](../../crates/livecell/docs/SDUI.md#日期字段) |
| Fieldset、Grid、Tabs、LocalizedTabs、Wizard | 页面排版与分步容器：分组框 `Fieldset` / `Section`、同行排列 `Group` / `FusedGroup`、多列栅格 `Grid`（`GridColumns`、`ColumnSpan`）、选项卡 `Tabs` / `Tab`（`TabPlacement`、`TabsType`）、多语言字段页签组 `LocalizedTabs`（`LocalizedLocale`，按 `<field>.<locale>` 与 JSON 对象自动拆装/回显）、手风琴 `Collapse` / `CollapsePanel`（`CollapseChange`）、分步表单向导 `Wizard` / `Step`（`StepStatus`、`StepsVariant`、`WizardPosition`）与流程进度条 `FlowSteps` / `FlowStep` | [折叠、页签与步骤](../../crates/livecell/docs/SDUI.md#折叠页签与步骤) |
| FormState、ResourcePage | 表单页状态管理与标准页头外壳：`FormState` 合并服务端初始值与用户在浏览器填写的未提交改动；`ResourcePage` 提供统一的页面大标题与面包屑外框 | [SDUI 校验与提交面](../../crates/livecell/docs/SDUI.md#校验与提交面) |
| Schema、Field、Action | SDUI 拼装界面的三个基础类型：`Schema` 排列布局与组件树（按 `ClosureCtx` 渲染），`Field` 声明带校验规则的表单输入项，`Action` 声明带确认弹窗的服务端交互按钮 | [SDUI Schema 与求值](../../crates/livecell/docs/SDUI.md#schema-与求值) |
| SecretInput | 密码与密钥输入框，默认标为敏感，明文和密文都不写进 HTML `value`。可设 `.required()`、`.placeholder(..)`、`.revealable()`、`.has_existing()` / `.has_existing_if(..)` 与 `SecretInput::existing_sentinel()`，编辑时显示 `••••••••（已配置，留空保持不变）`。留空或未修改时 `dehydrate` 返回 `Value::Null`，用 `FormData::opt_secret` 取值后交给 `kxed::crypto::encrypt_secret` | [SDUI 选择器字段](../../crates/livecell/docs/SDUI.md#选择器字段) |
| Select、Checkbox、Radio、TagsInput、FormEffect | 基础单选、多选与表单联动控件：`Select`（`SelectOption`，`options_async` 同时支持顶层与 `Repeater` 行内预加载）、`Checkbox` / `CheckboxList`、`Radio`、`Toggle` / `ToggleButtons`、`SegmentedControl`、`Chip` / `ChipGroup`、`Rating`、`Slider`、`ColorPicker` 与[表单联动 `FormEffect`](../../crates/livecell/docs/SDUI-FORMS.md#用-formeffect-回填和清空字段) | [SDUI 选择器字段](../../crates/livecell/docs/SDUI.md#选择器字段) |
| TextInput、Textarea、NumberInput | 常用文本与数字输入字段：单行文本 `TextInput`、多行文本 `Textarea`、数字框 `NumberInput`、格式掩码框 `MaskInput`、分格验证码框 `PinInput`（`PinInputType`）、隐藏域 `Hidden` 与纯说明占位 `Placeholder` | [PinInput 与 MaskInput](../../crates/livecell/docs/SDUI.md#pininput-与-maskinput) |
| 字段名与字段称呼（Schema::field_names、field_label） | 从表单 `Schema` 提取非敏感字段列表及对应多语言中文标签名的方法，常用于在 CSV 导入报错页展示用户能看懂的列名 | [只读详情与仪表盘](../../crates/livecell/docs/SDUI.md#只读详情与仪表盘) |
| 提交面 | 表单提交时经 `Dehydrator` 提取清洗后真正传给业务 `create` / `update` 方法的数据字典，仅包含当前可见且非只读的白名单字段，前端改不了未开放的字段 | [校验与提交面](../../crates/livecell/docs/SDUI.md#校验与提交面) |
| 派生校验 | 校验规则只写一份：`Validator::from_schema` 直接从表单字段上的 `Rule` 提取校验规则，前端 HTML 约束属性与后端提交拦截自动共用同一份规则，隐藏字段自动免检 | [校验与提交面](../../crates/livecell/docs/SDUI.md#校验与提交面) |
| 输入非法 | Fly 资源操作返回 `ResourceErrorKind::Invalid`（如经 `ResourceError::validate` 构造），表示用户输入不合法需修改重填，不会触发自动重试 | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |

#### 表格和资源操作

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| ActionGroup、ActionBar 与动作预设 | 页面按钮、下拉动作组与表格多选批量栏：基础按钮 `Button` / `Link` 共用外观 `ActionChrome`，内置 `CreateAction`、`EditAction`、`ViewAction`、`ReplicateAction`、`DeleteAction`；`ActionGroup`（配 `ActionGroupAlignment`）收拢多个按钮；表格勾选行后弹出 `ActionBar`（配 `ActionBarPosition`、`ActionBarTexts`） | [SDUI 批量操作条](../../crates/livecell/docs/SDUI.md#批量操作条) |
| ActionSet、ActionPlacement、ActionOutcome、ActionTrigger | 将界面按钮或确认框直接绑定到后端 procedure 的动作集：`Action` 或 `Popconfirm`（统称 `ActionTrigger`）按位置 `ActionPlacement`（行、批量、整页）组建 `ActionSet`，自动校验权限并在点击后返回 `ActionOutcome`（`Ignored`、`Done`、`Failed`、`Reload`） | [绑定 procedure 的动作](../../crates/livecell/docs/SDUI.md#绑定-procedure-的动作) |
| Column、TableColumn | 数据表格的列定义与内置列类型：所有列实现 `TableColumn` 并共享 `Column`（对齐 `ColumnAlign`、左右固定 `ColumnFixed`，解析态 `PreparedColumn`）；内置只读列 `TextColumn`、`NumberColumn`、`MoneyColumn`、`DateColumn`、`BadgeColumn`、`IconColumn`、`ImageColumn`、`ColorColumn`、`ProgressColumn`、`RatingColumn`、`JsonColumn`，以及行内直接编辑列 `TextInputColumn`、`SelectColumn`（`ColumnOption`）、`CheckboxColumn`、`ToggleColumn`（共用 `ColumnEdit`） | [SDUI 表格](../../crates/livecell/docs/SDUI.md#表格) |
| DataScope | Fly 内置 SeaORM 数据服务的租户隔离条件：每次读写调用 `scope_resolver(Viewer)` 返回 `DataScope::tenant(col, id)`（全站共享表显式返回 `DataScope::global()`），自动为查询、更新与新建注入租户限定 | [可选 SeaORM 数据服务](../../crates/livecell/docs/FLY.md#可选-seaorm-数据服务) |
| DeniedSubmit、SubmitRejection、SubmitRejectionKind、SubmitRejectionHook、register_submit_rejection_hook | Fly 提交因越权、表单校验或版本冲突被拦下时，用它记录并触发应用回调。渲染期权限预检不触发，越权仍照常写 `kind = denied` | [越权提交留痕](../../crates/livecell/docs/FLY.md#越权提交留痕) |
| FilterKey、DateRangeKey、NumberRangeKey、BatchKey、FilterKeySet | 前后端共用的 `const` 筛选键：UI 筛选器用 `for_key` 绑定，后端自动展开 `_from`/`_to` 与 `_min`/`_max` 后缀，两边键名不会写岔 | [SDUI 表格](../../crates/livecell/docs/SDUI-TABLES.md#筛选器) |
| FilterStage、FunnelCtx、FunnelOutcome、NarrowIds、QueryFunnel | Fly SeaORM 列表的多步筛选，每步 `FilterStage` 可在多个列表复用。前一步收窄的 ID 经 `FunnelCtx` 传给下一步，`FunnelOutcome::narrow` 自动取交集，结果为空就提前结束。候选超过 `max_ids` 返回 `fly-filter-funnel-too-broad` | [可选 SeaORM 数据服务](../../crates/livecell/docs/FLY.md#可选-seaorm-数据服务) |
| FormData | 按类型读取 Fly 表单提交的数据（`FormData::new(&Value)` / `from_map`）。提供 `required_str`、`opt_trimmed`、`opt_secret`、`i64_lenient`、`opt_i64_lenient`、`u64_lenient`、`opt_u64_lenient`、`bool_or`、`opt_bool`、`string_list`，兼容表单字符串与 JSON 原生类型。校验失败返回带字段名与多语言文案的 `ResourceError`（也可通过 `ResourceError::validation(field, msg)` 构造自定义字段错误） | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |
| ListPage、CreatePage、EditPage、ViewPage | Fly 根据一份 `ResourceContract` 自动生成的列表、新建、编辑、详情四张标准 CRUD 页面（行点击跳转 `RecordTarget` 分 `Edit`、`View`、`None`；新建保存后跳转 `AfterCreate` 分 `Index`、`Edit`、`View`；编辑保存后 `AfterUpdate` 分 `Stay`、`View`） | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |
| Pagination、PaginationState | 表格底部的页码翻页条组件：`Pagination` 根据 `PaginationState` 渲染页码项 `PageItem` 并处理翻页事件 `PaginationEvent`（文案为 `PaginationTexts`） | [SDUI 分页](../../crates/livecell/docs/SDUI.md#分页) |
| Panel::relation | 将主从表的子表 CRUD 页面（`RelationPages`，如「订单详情 -> 订单明细管理」）挂载进主后台面板，自动共享侧边栏与父级面包屑导航 | [关联 CRUD 页面](../../crates/livecell/docs/FLY.md#关联-crud-页面) |
| ProcedureRecords、ProcedureRecordsExt、list_input、record_page、record_failure | 将列表查询 procedure 直接作为 SDUI 表格数据源的桥接工具：调 `ctx.records(list)?`（`ProcedureRecordsExt`）得到 `ProcedureRecords`，内部通过 `list_input`、`record_page`、`record_failure` 自动完成 `TableQuery`、`ListInput`、`Collection` 与 `RecordPage` 互转 | [列表 procedure 作数据源](../../crates/livecell/docs/SDUI.md#列表-procedure-作为表格数据源) |
| Resource、ResourceContract | 实现 `ResourceContract` 就得到一张业务表的增删改查后台，声明表格列、表单字段与 `ResourceAccess`（路由表为 `ResourceRoutes`）。权限按 `ResourceOperation` 细分，`authorize_batch` 整页一次鉴权，导出和翻页不产生 N+1 查询。还可加行级/批量动作 `ResourceAction`（`ActionScope`、`ActionTarget`）与父子表关联页 `RelationPages` | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |
| ResourceError、RecordError | Fly CRUD 操作错误（`ResourceError` / `ResourceErrorKind`、`ResourceError::validation`、`ResourceError::from_db`）与 SDUI 表格取数错误 `RecordError`，两者可互转；`SeaOrmStore` 另提供 `with_custom_filter`、`with_page_enricher`、`paginate_query_async`、`escape_like` 与 `like_prefix_pattern` | [可选 SeaORM 数据服务](../../crates/livecell/docs/FLY.md#可选-seaorm-数据服务) |
| ResourceFeedbackStore | 保存页面级 `Alert` 操作结果，按操作者会话与本次操作隔离，通过 `ResourceContract::feedback()` 接入。可在 `create`、`update`、`delete`、`restore`、`run_action`、`mount_form`、`on_form_change` 里写入。站内跳转或整页重载后仍显示在目标页顶部，直到关闭（`ACTION_DISMISS_FEEDBACK`）或下一次写操作 | [页面级操作结果提示](../../crates/livecell/docs/FLY.md#页面级操作结果提示) |
| ResourceProcedures | 把 Fly CRUD 资源的增删改查交给后端 procedure：`ResourceContract::procedures()` 返回 `ResourceProcedures` 后，页面数据和权限自动调用对应的 procedure | [数据方法交给 procedure](../../crates/livecell/docs/FLY.md#数据方法交给-procedure) |
| SecretRevealStore、OneTimeSecret、SecretReveal | Fly 按当前登录和本次操作一次性展示密钥。`SecretRevealStore` 暂存尚未取出的内容，`OneTimeSecret` 保存明文和文案，`SecretReveal` 显示警告、复制和关闭按钮 | [一次性展示密钥](../../crates/livecell/docs/FLY.md#一次性展示密钥) |
| TableFilter、FilterBar、AdvancedSearch、AdvancedSearchPanel、SelectFilter、TextFilter、DateFilter、BatchTextFilter、NumberRangeFilter、LightFilter | 表格顶部筛选器与业务高级搜索表单：内置 `SelectFilter`（含异步与[级联选项](../../crates/livecell/docs/SDUI-TABLES.md#按站点刷新渠道选项)）、`TextFilter`、`DateFilter`、`DateRangeFilter`、`NumberRangeFilter`、`BatchTextFilter`（经 `<表>_fref` 传递）、`TernaryFilter`、`CompositeFilter`、`CustomFilter`、`AdvancedSearch`（分组与页签）及独立载体 `AdvancedSearchPanel` | [SDUI 表格](../../crates/livecell/docs/SDUI-TABLES.md#筛选器) |
| TableState、TableQuery、RecordSource | `TableState` 保存表格的加载态 `LoadStatus` 与查询条件 `TableQuery`（含 `TableSort` / `SortDirection`、`TableGroup`、`TablePagination`，开关为 `TableCapabilities`），条件同步到 URL（`TableUrl`）。数据由 `RecordSource`（`SharedRecordSource` / `RecordLoader` / `MemoryRecords`）提供，每页为带 `PageCursors`、`RecordGroup`、`RecordLink` 的 `RecordPage`。用户操作以 `TableEvent`、`TableEdit`、`TableReorder` 传入 | [SDUI 表格](../../crates/livecell/docs/SDUI.md#表格) |
| 列表空态文案（ResourceContract::empty_heading） | 自定义某张业务表还没有任何数据时 `EmptyState` 显示的友好标题与引导说明（如死信页定制为「暂无死信记录」） | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |
| 回收站（list_deleted、restore、ResourceOperation::Restore） | Fly 列表页内置的软删除回收站视图：在 `ResourceAccess` 中放行 `ResourceOperation::Restore`（`SeaOrmStore` 已内置实现 `list_deleted` 与 `restore`），列表页即自动出现「回收站」切换与单条/批量恢复按钮 | [FLY 回收站](../../crates/livecell/docs/FLY.md#回收站) |
| 导入页外壳 head（TransferRoute::with_head、Layout::head_tags、HeadTag::to_html） | 让独立 HTTP 上传的 CSV 导入页同样加载前端交互脚本的辅助方法：通过 `Layout::head_tags`、`TransferRoute::with_head` 与 `HeadTag::to_html` 保持顶栏菜单与暗色切换可用 | [FLY 导出与导入](../../crates/livecell/docs/FLY.md#导出与导入) |
| 导出与导入（ExportAction、ImportAction、TransferFormats） | Fly 列表页可插拔导出与批量导入：`ExportAction` / `ImportAction` 经 `TransferFormats`（内置 `CsvExportFormat`、`CsvImportFormat`，支持扩展 `ExportFormat`、`ImportFormat`、`ExportColumn`、`ExportSession`、`TemplateColumn`、`ImportErrorRow`、`TransferDownload`，解析错 `SheetError`）流式导出、下发模板与错误回执 | [FLY 导出与导入](../../crates/livecell/docs/FLY.md#导出与导入) |
| 行链接（ResourceContract::row_links） | 在 Fly 表格每一行右侧操作列追加的自定义跳转链接 `Link`（如「查看关联账单」），超出 3 个按钮时自动收折进 `More` 下拉菜单 | [FLY Resource 与页面](../../crates/livecell/docs/FLY.md#resource-与页面) |

#### 后台面板和运维

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| AppLink、AppSwitcherMode、Panel::with_apps、Panel::app_switcher_mode | Fly 侧栏顶部的应用切换器，配合 `FlySsoConfig` 在多个 Fly 后台之间整页跳转。应用可按一级分类和默认折叠的二级目录排列，可在浏览器里即时搜索，显示模式有 `Auto`/`Menu`/`Panel`/`Launcher` 四种。未配置时页面 DOM 不变 | [侧栏多应用切换器](../../crates/livecell/docs/FLY.md#侧栏多应用切换器) |
| AuditLogSource、AuditLogResource、AuditLogPresenter、AuditLogExtraColumn、AuditExtraColumnKind、register_audit_log_presenter、SeaOrmAuditLog | Fly 只读审计页查 `kxed_audit_log`，支持 `request_id` 等筛选；展示器可按 `(entity, action)` 配文案、批量解析操作者与主体并从 `changes` 抽列 | [操作审计日志页](../../crates/livecell/docs/FLY.md#操作审计日志页) |
| FlyForm、FlyFormRender、FlyFormOutcome、FlyFormSubmitRejection、DraftVersion | 不依赖 `ResourceContract` 的有状态表单，可放在页面顶层，也可用 `scoped` 隔离多份。支持乐观锁、页面重挂后恢复版本与离开确认。字段方面支持 `Select::options_async`、变化回调和上传上下文 | [自定义页面](../../crates/livecell/docs/FLY.md#自定义页面) |
| FlyTable、PageTabs、PageTabItem、PageActions、PageActionOutcome、PendingPageAction、ValidatedPageAction | Fly 自定义页面里可组合的组件：`PageTabs` 切换页签并同步到 URL，`PageActions` 处理页头与工具区动作（含 Popconfirm 与 Modal 校验），`FlyTable` 是独立数据表 | [自定义页面](../../crates/livecell/docs/FLY.md#自定义页面) |
| PageContract、FlyPage、PageBody、PageGrid、PageState、Panel::fly_page、Cluster::fly_page | 写 Fly 自定义页面时实现 `PageContract`。`FlyPage` 负责实时鉴权、403/503 错误页与页头动作。`PageBody` 排正文，`PageGrid` 是 12 列栅格，`PageState` 合并状态 | [自定义页面](../../crates/livecell/docs/FLY.md#自定义页面) |
| FrontendPage、FrontendAssets、FrontendCsp、Panel::frontend_page、Cluster::frontend_page | 把前端工程构建的页面挂进 Fly 后台：外壳与权限同 `PageContract`，正文是同源 iframe，`{页面}/__frontend/` 下提供静态文件、后台主题、上下文与带 CSRF 的 Procedure 调用桥。`is_full_screen()` 返回 `true` 时正文铺满视口 | [自定义前端页面](../../crates/livecell/docs/FLY.md#自定义前端页面) |
| Panel | Fly 管理后台的顶层工作台容器：在一个 URL 前缀（如 `"/admin"`）下统一挂载 CRUD 资源页、仪表盘、侧边栏导航，并在每次交互前经 `PanelAccess` 校验访问权限（翻译词条经 `LivecellPlugin::with_messages` 挂载） | [FLY Panel](../../crates/livecell/docs/FLY.md#panel) |
| Panel::authorized_page、SettingsPage::allows | 按当前登录人权限动态隐藏无权访问的侧边栏菜单项（如 `SettingsPage::allows` 让系统设置菜单仅对平台运维人员可见） | [FLY Panel](../../crates/livecell/docs/FLY.md#panel) |
| Panel::dashboard、DashboardContract、DashboardWidget | Fly 仪表盘页，各卡片并发取数。实现 `DashboardContract` 挂载为 `DashboardPage`（区别于纯渲染的 SDUI `Dashboard`），每张卡片实现 `DashboardWidget`，异步返回 `WidgetData` 再画图表。首屏先显示骨架屏，单卡超时只在该卡报错并可重试（依赖 `MountCtx::load_async`） | [FLY 仪表盘](../../crates/livecell/docs/FLY.md#仪表盘) |
| Panel::database_notifications、PanelNotificationSource | 管理后台顶栏的小铃铛通知抽屉：接入 `PanelNotificationSource`（同时启用 `notify` 插件时直接用 `FlyPanels::notifications()`）即可展示未读角标、分页列表 `PanelNotificationPage` / `PanelNotification`（多语言文案 `Text`），并可标为已读 | [FLY 通知中心](../../crates/livecell/docs/FLY.md#通知中心) |
| Panel::with_global_search、ResourceContract::global_search | 开启后台顶栏跨表搜索：各 `ResourceContract` 实现 `global_search` 后，顶栏搜索框会自动按权限过滤并分组展示匹配的业务记录（默认经 `PanelAccess` 核验访问权） | [FLY 全局搜索](../../crates/livecell/docs/FLY.md#全局搜索) |
| QueueAdmin、QueuesResource、DeadLettersResource | `FlyPanels::queue_admin()` 提供队列服务。`QueuesResource` 支持查看、暂停和恢复队列，`DeadLettersResource` 支持查看、重放和清除死信。应用授权器检查运维访问和页面操作权限 | [队列页与死信页](../../crates/livecell/docs/FLY.md#队列页与死信页) |
| RecordAudit、AuditStamp、FlyRecordAudit | Fly 表单保存时记录修改人。`FlyRecordAudit`（实现 `RecordAudit`，支持 `with_actor_type` / `with_actor_type_resolver` / `actor`）把当前 `Viewer` 转为含 `AuditActorId` 的 `AuditStamp`，写入审计列。`FlyAccountPlugin` / `FlyDatabaseAccountPlugin` / `FlyStatelessSpokePlugin` / `FlyAccounts` 的 `with_audit_actor_type` 同时设定这里和越权拒绝审计行的 `actor_type` | [FLY 审计与软删除](../../crates/livecell/docs/FLY.md#审计与软删除) |
| RequestLog、RequestsResource | 启用 `InspectPlugin` 的请求记录后，`RequestsResource` 通过 `RequestLog` 展示近期请求耗时与 SQL 语句形状。应用授权器检查 `Ops::Action::"ManageOps"` | [请求记录页](../../crates/livecell/docs/FLY.md#请求记录页) |

#### 账户和租户

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| --manager-role | `fly member update` 和 `fly member remove` 只在传入此选项时检查最后一名管理员。可重复指定角色。预演和执行都检查，检查与写入不具备跨进程原子性 | [账户运维命令](../../crates/livecell/docs/FLY.md#账户运维命令) |
| AccountAdmin、AccountAdminRef、FlyAdmin | 账户服务实现 `AccountAdmin`，通过 `AccountAdminRef` 提供账户和成员读写操作。`FlyAccounts::admin()` 返回 `FlyAdmin`，`admin_of(&viewer)` 另校验身份和凭据范围并绑定审计操作者。应用负责业务授权 | [账户管理接口与授权](../../crates/livecell/docs/FLY.md#账户管理接口与授权) |
| AppLauncherCard、AppLauncherConfig | Fly 应用启动器页（无侧栏）的卡片与配置。`app_launcher_router` / `render_app_launcher_html` 按实际授权显示应用入口，内置中/英/印三语。严格生产模式下，地址不安全或是回环地址的卡片不可点击 | [FLY 账户与会话](../../crates/livecell/docs/FLY.md#账户与会话) |
| find_member_tenant、find_tenant | `AccountService::find_member_tenant` 检查成员关系。`AccountAdmin::find_tenant` 只按 ID 查询租户，调用方须自行检查权限 | [FLY 账户与会话](../../crates/livecell/docs/FLY.md#账户与会话) |
| find_security_stamp | 读取账号安全戳（改密码或停用账号时自动刷新）：`AccountAdmin` / `FlyAdmin::find_security_stamp` 读取与 `AccountPrincipal::security_stamp` 一致的值，账号改密或封禁后，已有登录态与模拟登录立即失效 | [FLY 模拟登录](../../crates/livecell/docs/FLY.md#模拟登录) |
| LivecellCapability、FlyAccountCapability、FlyIdentityService | 前两个是 `LivecellPlugin` 与 `FlyAccountPlugin` 发布的能力标记。下游插件用 `after_capability` 声明排在其后，用 `require_capability` 声明必须有它。`FlyIdentityService` 是默认账户服务，把 Fly 后台接到统一身份的四张表（`IdentityHandle`） | [Livecell 宿主](../../crates/plugins/docs/LIVECELL-HOST.md) |
| FlyAccountPlugin、FlyAccounts、AccountService | Fly 管理后台的账号认证。`FlyAccountPlugin` 挂载登录与个人中心路由，发布 `FlyAccounts`（实现 `PanelAccess`），账户读写交给 `AccountService`（默认 `FlyIdentityService`）。`with_identity` / `with_identity_realm` 直连统一身份的四张表；`seaorm` / `database` 返回组合插件 `FlyDatabaseAccountPlugin`（`PluginBundle`），用 `App::bundle` 注册 | [FLY 账户与会话](../../crates/livecell/docs/FLY.md#账户与会话) |
| FlyAccountPlugin::with_registration | 开启 Fly 管理后台的公开自助注册页 `{base}/register`（默认关闭，仅允许管理员后台开户；底层调 `FlyAccounts::register` 与 `AccountService::register` 返回 `AccountPrincipal`） | [FLY 自助注册](../../crates/livecell/docs/FLY.md#自助注册) |
| FlyConfig、TimezoneConfig、TimezoneSwitcher::from_config | `[fly]` 配置段设定 `default_timezone` 与 `pinned_timezones`，校验 IANA 名称并把旧别名换成现名。`TimezoneSwitcher::from_config` 据此构造顶栏业务时区切换器，配置缺省或时区非法时想回退默认值，改用 `TimezoneSwitcher::from_config_or_default` 或 `FlyConfig::timezone_switcher_or_default`。`FlyAccountPlugin` 启动后 `Panel` / `FlyPanels` 自动采用这份配置，应用不用自己写切换器 | [配置参考](CONFIGURATION.md#配置键) |
| FlyDevLoginConfig | 本地开发时自动预填 Fly 登录页（`[fly.accounts.dev_login]`，`Debug` 输出 `[REDACTED]`）。它和 `min_password_chars < 12` 都只能在 `KXED_ENV=local` 且 debug 构建下使用，否则 `config check` 和启动都会失败 | [配置参考](CONFIGURATION.md#配置键) |
| FlySsoConfig | Fly 跨应用统一登录态（SSO）配置，写在 `[fly.accounts.sso]` 或用 `with_sso` 传入。各应用共用 `cookie_name`/`cookie_domain`/`session_namespace`/`shared_key`。未登录时跳到 `login_url` 并带 `next`，跳转目标由 `allowed_redirect_hosts` 与可在运行时开关的 `with_strict_origin_check` 校验 | [FLY 跨应用 SSO](../how-to/FLY-SSO.md#跨应用统一登录态sso) |
| FlySsoRevocationConfig、SsoRevocationMode、SsoUnavailablePolicy | 无状态 SSO 的跨应用退出与吊销校验（`[fly.accounts.sso.revocation]`），模式为 `Auto`/`Mesh`/`Off`。子站经 Mesh RPC 向 Hub 查询，结果默认缓存 15s，并发查询合并成一次；Hub 吊销时推送通知，子站立即清掉缓存。Hub 失联时按 `FailClosed`/`FailOpen` 处理 | [FLY 跨应用 SSO](../how-to/FLY-SSO.md#跨应用统一登录态sso) |
| AppAccessPolicyConfig | `app_access_policies` 的入参，按目标应用与角色逐条生成 `Fly::Action::"App.Access"` 放行策略，决定切换器里能看到哪些应用。本应用管理员策略用 `scoped_app_admin_policies` 生成，`assert_no_wildcard_app_access` 在启动或测试时检查有没有放行全部应用的策略 | [侧栏多应用切换器](../../crates/livecell/docs/FLY.md#侧栏多应用切换器) |
| FlySwitcherHub、FlySwitcherSpoke、SwitcherAppEntry、SwitcherAppsRequest、SwitcherAppsSnapshot、SwitcherPublishReport、SwitcherPublishFailure | 在总台和子站间同步应用切换器清单：`FlySwitcherHub` 向各子站并发推送 `SwitcherAppEntry`，返回 `SwitcherPublishReport`（含 `SwitcherPublishFailure`）。`FlySwitcherSpoke` 可主动拉取核对，严格模式下拒绝回环 URL | [FLY 账户与会话](../../crates/livecell/docs/FLY.md#账户与会话) |
| GuardBinding、set_guard、clear_guard | Fly 自定义 `AccountService` 记录所属认证 guard 的辅助器：内嵌 `GuardBinding` 字段处理启动 `set_guard` 与停机 `clear_guard`，跨 guard 误用自动拦截 | [FLY 账户与会话](../../crates/livecell/docs/FLY.md#账户与会话) |
| MemberRoleOptions、with_role_options、with_role_labels | `with_role_options` 通过 `MemberRoleOptions` 限制成员页的可选角色。`with_role_labels` 设置本应用账户菜单里的角色显示名，未配置的显示原值。两者都不授予权限 | [内置成员页与用户管理页](../../crates/livecell/docs/FLY.md#内置成员页与用户管理页) |
| MembersResource、UsersResource、TenantsResource | Fly 的成员页、用户页和租户页分别由应用授权，构造失败返回 `FlyAccountResourceError`。租户页仅在 `Tenancy::Multi` 下开放。`with_initial_role` 未配置或角色名无效时，获授权的用户只能查看租户列表和详情 | [内置成员页与用户管理页](../../crates/livecell/docs/FLY.md#内置成员页与用户管理页) |
| Tenancy | Fly 的租户模式：默认 `Tenancy::Single` 是单组织，界面不出现租户；`Tenancy::Multi` 是多租户。用 `[fly.accounts].tenancy` 或 `.with_tenancy(Tenancy)` 设一次，顶栏、账户页、403 无权页与 `TenantsResource` 都按它显示 | [配置参考](CONFIGURATION.md#配置键) |
| TenantSwitcher | 管理后台顶栏的「切换当前租户」下拉框：读取 `ViewerProfile` 中的所属租户列表并高亮当前租户，点击后可通过 `TenantSubmit` 安全切换会话租户 `Viewer::tenant()` | [FLY Panel](../../crates/livecell/docs/FLY.md#panel) |
| TotpSealer、TotpVault | Fly 账号表加密存储两步验证密钥的组件：`TotpVault`（基于框架 `Crypto` 实现 `TotpSealer`）供自定义 `AccountService` 使用，支持主密钥无损轮换重加密 | [FLY 参考实现](../../crates/livecell/docs/FLY.md#参考实现-flyidentityservice) |
| 个人 API Token 页（ApiTokensPage、AbilityOption、ApiTokenService） | Fly 个人自助签发与吊销 API Token 页面：通过 `Panel::with_api_tokens` 注入 `AbilityOption` 权限目录与 `ApiTokenService` / `SharedApiTokenService`，由 `ApiTokensPage` 渲染令牌摘要 `ApiTokenSummary`、提交 `IssueApiTokenRequest` 并一次性展示 `IssuedApiToken`（错误 `ApiTokenError`） | [FLY 后台](../../crates/livecell/docs/FLY.md) |
| 开通租户（provision_tenant） | `AccountAdmin` 与 `FlyAdmin` 的 `provision_tenant` 在同一事务中创建租户并添加首位成员。调用方显式传入角色，租户管理页使用应用通过 `with_initial_role` 指定的值 | [内置成员页与用户管理页](../../crates/livecell/docs/FLY.md#内置成员页与用户管理页) |
| 用户管理页、账户页 | 两个不同页面的固定叫法：「用户管理页」指获授权人员管理全站用户的 `UsersResource`（`/users`）；「账户页」指当前登录员工修改自己密码和两步验证的个人设置页（`/account`） | [内置成员页与用户管理页](../../crates/livecell/docs/FLY.md#内置成员页与用户管理页) |
| 账户菜单（UserMenu、AccountLinks） | 管理后台右上角的个人头像下拉菜单：由 `UserMenu` 与租户切换器组成，跳转地址来自 `PanelAccess` 的 `AccountLinks`（顶栏可通过 `Panel::topbar_item` 传入 `TopbarCtx` 定制扩展） | [FLY Panel](../../crates/livecell/docs/FLY.md#panel) |

## 部署与运维

| 术语与关联类型 | 用途说明 | 主文档 |
| --- | --- | --- |
| access log、kxed::access | 业务 HTTP 请求访问日志：默认开启，每条请求打印耗时、状态码、`request_id` 与真实 `ClientIp`（日志 target 为 `kxed::access`，探针请求不打印） | [配置参考](CONFIGURATION.md) |
| admission | 请求与任务的准入检查：进入处理队列前先看连接槽和内存余量，超限立即拒绝（返回 503/429），避免排队无限增长耗尽内存 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| app.key、app.previous_keys | 全站加密、签名 URL 与安全 Cookie 的主密钥（至少 64 字节 base64）；多节点集群必须配完全相同的值，更换密钥时把旧密钥放入 `app.previous_keys`，不用停机 | [集群一致键](CONFIGURATION.md#集群一致键) |
| app.name、app.slug | 应用的命名空间前缀，用于 Cookie（Session/i18n/维护模式/`ScopedCookies`）及 Redis/Task 等默认前缀，集群内须一致。优先取 `app.slug`，否则由 `app.name` 派生，同名结果固定，含非 ASCII 字符时拼 8 位 blake3 哈希 | [集群一致键](CONFIGURATION.md#集群一致键) |
| backend | 会话、缓存与限流的存储后端配置（默认 `memory` 单机内存；多节点部署需显式改为 `redis`、`database` 或会话专用的 `cookie` 并开启对应 feature） | [扩容指南](../how-to/SCALING.md#扩容前后对照) |
| bootstrapping | 节点刚启动、尚未完成首次集群放置租约刷新前的短暂预热状态，期间收到的请求会自动稍等视图就绪而不会立刻报错 | [RESIDENT 第 5.3 节](../../crates/runtime/docs/RESIDENT.md#53-租约与-degraded) |
| ProcessRole、ProcessCapabilities、capability preset | 角色先限定入口或后台职责，进程再按公开连接、任务执行与调度三个开关确定能力 | [进程能力](SPEC.md#103-配置派生能力) |
| cluster_consistent、集群一致键 | 多节点集群中每台机器必须配相同值的关键配置项：运行 `config check` 可输出哈希指纹供上线前比对，运行期不一致会触发 `KxedFabricClusterConsistentMismatched` 告警 | [集群一致键](CONFIGURATION.md#集群一致键) |
| config check | 上线前离线检查配置文件与路由冲突的内置命令 `./app config check`：不绑端口不连库，代码里对应 `App::check_config()` 返回的 `ConfigReport`（含跨进程声明清单 `DeclaredName` / `NameKind`：`Dispatch`、`Durable`、`Event`、`Message`、`Resident`、`Task`） | [配置预检](CONFIGURATION.md#配置预检) |
| degraded | 集群在线节点不足多数派或超出 32 节点上限时，选主层暂停分配新 Resident 负责人的安全保护态 | [RESIDENT 第 5.3 节](../../crates/runtime/docs/RESIDENT.md#53-租约与-degraded) |
| doctor | 生产环境连通性自检命令 `./app doctor`：实际连接数据库、Redis 等全部插件并跑一遍所有 `App::health_check`，逐项打印 `PASS` / `FAIL`（附脱敏根因与修复建议，插件阶段失败时同步附带 `config_check` 摘要，有失败退出 69） | [内建命令](../guide/04-commands.md#内建命令) |
| expected_nodes | 配置项 `fabric.placement.expected_nodes`，告知集群一共部署了几台节点，框架据此按 `expected_nodes / 2 + 1` 自动计算防脑裂多数派门槛 | [RESIDENT 第 5.2 节](../../crates/runtime/docs/RESIDENT.md#52-视图一致性-quorum) |
| Fly 页面扩展 | 用 `AccountHook`、`ShellHook` 或 `ResourceHook` 指定插入位置，`HookScope` 限定生效范围，账户页回调接收 `AccountPageCtx`。需要替换整页时，用 `AccountPageKind` 和 `AccountPageOutcome` 控制账户页面，用 `ResourcePageKind` 选择资源页面 | [渲染钩子](../../crates/livecell/docs/LIVECELL.md#渲染钩子) |
| Hello version | 节点间底层通信握手协议版本号（`kxed_runtime::fabric::HELLO_VERSION`）；极少数大版本升级改变了它时，新旧节点无法组网，需停机整批替换而不能逐台滚动 | [回退与升级](../../deploy/RECOVERY.md#回退到上一版-binary) |
| InspectPlugin、InspectConfig、InspectedRequests | 近期请求与 SQL 诊断插件：开启后通过日志 `Layer` 收集最近 `inspect.max_entries` 条请求的 `InspectedRequest`（含去重 SQL `InspectedStatement` 与告警日志 `InspectedLog`）存入环形缓冲 `InspectedRequests`（配置 `InspectConfig`），在运维端口暴露 `/inspect/requests` | [inspect README](../../crates/plugins/docs/INSPECT.md) |
| DebugBarPlugin、DebugBarConfig、DebugBarActivation、DebugAccessCheck、DebugStore、DebugTraceRecord、DebugTraceSummary、DebugPanelPayload | 嵌入式页面调试条插件：按查看者隔离保存环形 trace 缓冲，通过受保护 `/_debug/*` 端点与 Shadow DOM 外链脚本展示各插件自报面板 | [DEBUG-BAR](../../crates/plugins/docs/DEBUG-BAR.md) |
| TraceContributor、TraceRegistry、DebugTraceSession、DebugTraceLimits、DebugTraceSnapshot | 插件注册调试信息，按会话采集受限快照 | [页面调试](../../crates/plugins/docs/DEBUG-BAR.md) |
| TracePanelDescriptor、TracePanelCategory、TracePanelView、TracePanelAsset、TracePanelAssetKind、TraceColumnSpec、TraceColumnFormat | 声明调试面板的分类、视图、静态资源和列 | [调试面板](../../crates/plugins/docs/DEBUG-BAR.md) |
| TraceEntry、TraceSeverity、TraceSummaryCard、TraceWarning、TraceGroupSummary、TraceSection、TracePanelSnapshot | 调试条中的记录、摘要、分组和告警 | [面板数据](../../crates/plugins/docs/DEBUG-BAR.md) |
| TraceSpanRecord、TraceLogRecord、TraceThresholds、DebugBarInjection、DebugBarSummary | 采集日志与调用区间，按阈值汇总并决定页面注入方式 | [调试条](../../crates/plugins/docs/DEBUG-BAR.md) |
| lease | 节点存活与任务占有的自动过期租约：节点假死卡住超过租期后租约自动失效，其他健康节点即可安全接手 Resident 或未完任务 | [RESIDENT 第 5.3 节](../../crates/runtime/docs/RESIDENT.md#53-租约与-degraded) |
| Logging::file、Logging::max_files、LogRotation | 本地日志文件按天自动切分配置：按 `LogRotation::Daily` 每天 UTC 零点生成新日志文件并自动清理超过 `max_files` 天的旧文件（目录不可写报 `LoggingError::File`） | [进程缺省行为](CONFIGURATION.md#进程缺省行为) |
| PanicReport、PanicHookOptions、PanicHookGuard、install_panic_hook、install_tracing_panic_hook | `kxed::logging` 可选的进程级 panic hook，在后台线程解析符号。panic 线程只把栈帧放进有界队列，专用线程解析后按 UTF-8 边界截断，再回调上报。主线程 panic 时同步等待刷盘，默认还会调用原 hook | [SPEC 第 14 节](SPEC.md#panic-hook-的作用域) |
| PrometheusMetricKind、PrometheusMetric、PrometheusSample、PrometheusTextfile、render_prometheus_text | `kxed::logging` 为 Prometheus textfile collector 导出指标：同名指标合并输出 `# HELP` / `# TYPE`，标签自动转义。先写同目录暂存文件，权限默认 `0o644`（可配置），再原子 `rename` 到目标 `.prom` 文件 | [SPEC 第 14 节](SPEC.md#14-可观测性) |
| primed | 监控指标标记，表示当前节点启动后已成功计算出第一份有效集群选主视图（已退出 `bootstrapping` 预热态） | [RESIDENT 第 9 节](../../crates/runtime/docs/RESIDENT.md#9-指标) |
| PSK | 配置项 `fabric.psk`，多节点跨机器组网强制要求的预共享加密密钥（至少 32 字节），同时保护 TCP 数据流与 UDP 心跳包 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md#fabricpsk-提供什么) |
| psk_accept | 配置项 `fabric.psk_accept`，不停机更换集群通信密钥 `fabric.psk` 时临时填写的旧密钥或过渡接收密钥 | [密钥轮换](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换) |
| quorum | 集群选主决议生效所需的最少在线一致节点数（严格多数派，如 3 台需至少 2 台在线、5 台需至少 3 台在线） | [RESIDENT 第 5.2 节](../../crates/runtime/docs/RESIDENT.md#52-视图一致性-quorum) |
| readiness | Kubernetes 与负载均衡器轮询的 `/readyz` 就绪探针状态：综合检查端口就绪、数据库/Redis 健康、自定义 `App::health_check` 以及集群选主是否稳定 | [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| seeds | 配置项 `fabric.seeds`，填入集群内任意几台节点的 gossip 地址即可让新节点发现全网成员并开启多实例安全校验（另支持 `multicast` 与 `storage` 组网，见 `fabric.discovery.mode`） | [多实例集群教程](../guide/16-cluster.md) |
| slow_request_threshold、slow_threshold | 慢 HTTP 请求（`server.http.slow_request_threshold`）与慢后台任务（`tasks.slow_threshold`）的自动告警日志阈值，默认 `0s` 关闭 | [配置参考](CONFIGURATION.md) |
| takeover settled | 节点刚启动时等待旧主节点租约安全过期的门控完成标记（`kxed_placement_takeover_settled = 1`），放行后 `/readyz` 才对外返回 200 接流量 | [RESIDENT 第 5.3 节](../../crates/runtime/docs/RESIDENT.md#53-租约与-degraded) |
| tasks.cron.generation | 紧急回退上一版本二进制时，为了让该版本代码里的 `App::cron` 定时计划重新覆盖数据库里的新版记录而临时填写的时间戳覆盖值 | [更换或取消计划](../guide/11-cron.md#更换或取消计划) |
| TaskSettings、ResidentSettings | 框架内部校验完 `tasks.*` 与 `residents.*` 配置后生成的只读运行期参数对象（配置越界分别返回脱敏的 `TaskSettingsError` / `TaskSettingRule` 与 `ResidentSettingsError` / `ResidentSettingRule` / `ResidentSettingBound`；含重试预算 `ResidentCallRetry`） | [RESIDENT 第 8 节](../../crates/runtime/docs/RESIDENT.md#8-配置) |
| trusted_proxy | 反向代理真实客户端 IP 采信配置（`security.trusted_proxy.policy` 与 `cidrs`），决定是否信任 Nginx / ALB 传来的 `X-Forwarded-For` 以还原 `ClientIp` | [SECURITY](../../SECURITY.md) |
| trusted_hosts | 允许访问业务端口的域名白名单 `security.trusted_hosts`，防止恶意 Host 头注入攻击（拒绝时返回 400 并计入 `SecurityRejectReason::Host`） | [Host 白名单](../../crates/plugins/docs/HTTP-SECURITY.md#host-白名单) |
| 代次（多义） | 不同模块中用于防旧状态乱序覆盖的递增编号统称（区分节点重启代次、Cron 计划重建代次与发版代次，详见下方[多义词](#generation-与代次)） | [更换或取消计划](../guide/11-cron.md#更换或取消计划) |
| 离线命令 | `#[command(offline)]` 表示执行时不启动本应用的插件。`routes` 读取路由声明，`stat --remote` 会查询目标进程的管理端口。普通 `stat` 属于启动档 | [命令进程](SPEC.md#21-命令进程) |
| 启动档命令 | 默认类型的 CLI 运维命令（如 `migrate up`、`task dead list`）：会自动加载配置并连好数据库等插件，但不开启外部端口监听也不抢后台任务，跑完即退 | [SPEC 第 2.1 节](SPEC.md#21-命令进程) |
| 命令进程 | 正在运行启动档 CLI 命令的临时进程实例（内部携带 `CommandProcess` 标记，供各插件识别跳过后台常驻轮询） | [运维命令教程](../guide/04-commands.md#命令进程里各能力的结局) |
| 活实例上限 | 单个 kxed 集群最多支持 32 个活跃实例参与 Resident 选主（超过 32 个时仅选主降级，无状态 HTTP/WS 与共享库后台任务不受影响） | [32 个活进程上限](../how-to/SCALING.md#32-个活进程上限) |
| 接管门控 | 新节点接管某个 Resident 前，先询问原节点是否已释放，或等旧租约过期，避免两个节点同时持有它 | [RESIDENT 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控) |
| 进程内数据的位置 | 各插件汇报自身当前使用的是单机内存还是跨机共享存储的枚举：包含缓存 `CacheLocality` / `CacheScope`、会话 `SessionStoreLocality` / `SessionStoreScope` 与上传 `UploadLocality`（`ProcessLocal` 在集群下默认报错拦截，`Unspecified` 打告警） | [进程内数据的判定](../how-to/SCALING.md#进程内数据的判定) |
| 进程内承认 | 配置项 `fabric.allow_process_local`：在集群、`server.multi_process = true` 或拆分 `web`/`worker` 角色下，明确接受某本地数据面各进程独立保存时写入此列表放行（由 `ProcessLocalUse`、`ProcessLocalSurface`、`ProcessTopology` 校验） | [进程内数据的判定](../how-to/SCALING.md#进程内数据的判定) |
| 认证配置类型 | `AuthConfig`、`AuthGuardConfig`、`GuardPathConfig`、`PasswordConfig`、`StatefulAuthConfig`、`JwtConfig`、`JwtKeyConfig`、`IdentityClaimConfig` | [配置参考](CONFIGURATION.md#配置键) |
| 配置段类型（cache 到 seaorm） | 对应缓存、网络、存储与数据库各配置表段的 Rust 类型：`CacheConfig`、`CacheRedisConfig`、`HttpClientConfig`、`I18nConfig`、`NotifyConfig`、`ObjectStoreConfig`、`S3Config`、`LocalStoreConfig`、`OpenApiConfig`、`RedisConfig`、`RedisReplicaConfig`、`DatabaseConfig`、`NamedConnection` | [配置参考](CONFIGURATION.md#配置键) |
| 配置段类型（search） | 对应全文检索与分析各引擎配置表段的 Rust 类型：`SearchConfig`、`AnalyticsConfig`、`ClickHouseConfig`、`ClusterConfig`、`MeilisearchConfig`、`TypesenseConfig`、`LakeConfig` | [配置参考](CONFIGURATION.md#配置键) |
| 配置段类型（security、session） | 对应安全防护与 Cookie 会话各配置表段的 Rust 类型：`SecurityConfig`、`CorsConfig`、`CsrfConfig`、`HttpsRedirectConfig`、`RateLimitConfig`、`RouteRateLimitConfig`、`SecurityHeadersConfig`、`CspPreset`、`TrustedProxyConfig`、`SessionConfig`、`SessionCookieConfig`、`SessionMemoryConfig`、`SessionAnonymousConfig` | [配置参考](CONFIGURATION.md#配置键) |
| 配置段类型（settings 到 Fly） | 对应动态设置、模板、在线表及前端配置表段的 Rust 类型：`SettingsConfig`、`TemplatesConfig`、`PresenceConfig`、`LivecellConfig`、`AssetConfig`、`ForwardConfig`、`LivecellCookieConfig`、`RecoveryConfig`、`ObjectStoreUploadConfig`、`FlyAccountConfig` | [配置参考](CONFIGURATION.md#配置键) |
| 配置结构体的构造（`with_<字段>`） | 公开字段的 `*Config` 均标有 `#[non_exhaustive]`，代码中手动构造 `SqlTaskStoreConfig`、`RedisTaskStoreConfig`、`StatefulAuthConfig`、`HttpClientConfig`、`S3Config` 时统一用 `Default::default()` 链式调用 `.with_<字段>(..)` | [DESIGN 第 3 节](../concepts/DESIGN.md#3-facade-和-prelude) |
| 配置取值类型（后端、代理与认证） | 配置项枚举值：`CacheBackendKind`、`RateLimitBackendKind`、`RateLimitFailurePolicy`、`SessionBackendKind`、`SearchEngineKind`、`TrustedProxyPolicy`、`AuthPolicy`、`JwtAlgorithm`、`JwtKeyMaterial` | [配置参考](CONFIGURATION.md#配置键) |
| 配置取值类型（session、seaorm、search 与 Livecell） | 其余配置项枚举值：`SessionExpiry`、`SameSiteConfig`、`CookieProtection`、`SlowStatementLevel`、`SqliteJournalMode`、`AutoMigrateMode`、`RefreshSetting`、`TextMatchSetting`、`LivecellSwitchMode` | [配置参考](CONFIGURATION.md#配置键) |
| 运维端口 | 配置项 `server.management.bind` 绑定的内网管理端口，专供采集 `/metrics`、探针 `/healthz` / `/readyz`、节点状态 `/stat`、任务预排空 `GET/POST /drain/tasks` 及插件注册的 `ManagementRoutes`，不能暴露到公网 | [运维端口说明](../../deploy/README.md#运维端口) |
| 指标句柄与快照 | 各插件与核心模块输出的强类型监控计数器及测试断言快照：`AuthMetrics`（`AuthOutcome`、`AuthStoreOrigin`）、`SecurityMetrics`（`SecurityRejectReason`）、`SessionMetrics`（`SessionBackendOperation`），以及只读快照 `EventMetricsSnapshot`、`ResidentMetricsSnapshot`、`PlacementMetricsSnapshot`、`LivecellMetricsSnapshot` | [NAMING 第 7 节](../maintainers/NAMING.md#7-指标告警日志与-span) |
| 执行信封格式（ENVELOPE_FORMAT） | 持久化后台任务写入数据库时的二进制头部版本号（`kxed_runtime::task::storage::ENVELOPE_FORMAT`）；极少数跨大版本升级改动该格式时需先排空旧任务再整批升级 | [回退与升级](../../deploy/RECOVERY.md#回退到上一版-binary) |

## 框架内部机制

| 内部术语与类型 | 机制说明 | 主文档 |
| --- | --- | --- |
| accepting | 节点在 gossip 成员表里广播的「仍在正常服务、可参与 Resident 放置」标记，停机排空全部结束前才置为 `false` | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md#成员面与放置视图) |
| AckBatch | Fabric 底层对 `tell_acked` 消息返回的批量入队确认帧（仅代表已进入对端内存队列，不代表业务函数已执行完） | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| ask、tell | Fabric 节点间通信的两种底层发送方式：`ask` 发请求并等对端回复，`tell` 单向发消息不等结果 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| assembly | 将 `TaskPlugin`、`ResidentPlugin`、`EventPlugin`、`PresencePlugin` 四大核心能力装入 `PluginManager` 的内部组装层（`App::new()` 已自动完成默认组装） | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| ClientMessage、ServerMessage | Livecell 浏览器与服务端交互的内部协议结构：客户端发 `ClientMessage`（`ClientKind`：`Connect`/`Event`/`Query`/`Navigate`/`Drop`，含 `ComponentUpdate`、`ComponentCall`，校验后为 `DecodedMessage`），服务端回带 `Effect` 与 `Dispatch` 的 `ServerMessage` / `EncodedResponse`（错误分 `CommandError`、`ProtocolError` 及触发重挂的 `RemountReason`：`Gone` / `Unavailable`） | [LIVECELL Wire 协议](../../crates/livecell/docs/LIVECELL.md#5-wire-protocol) |
| ClusterRelay、SessionRelay、RelayFrame | Livecell 引擎对接多节点集群网络的内部桥接闭包：`ClusterRelay` 向 `RelayTarget`（`Topic` 或 `All`）广播含 `EffectDelivery` 的 `RelayFrame`；`SessionRelay` 单跳转发会话请求返回 `SessionFuture`（页面订阅消息为 `TopicMessage`） | [跨节点透明代理](../../crates/livecell/docs/LIVECELL.md#82-跨节点透明代理与集群扇出) |
| ComponentBox、ComponentOperation | Livecell 运行时擦除具体组件类型后的装箱容器 `ComponentBox`（对应 `LiveComponent`，返回 `ComponentFuture`）与单次更新/调用指令 `ComponentOperation`（`Update` / `Call`） | [LIVECELL-COMPONENT](../../crates/livecell/docs/LIVECELL-COMPONENT.md#11-数据与生命周期) |
| ConnectOutcome、MountedPage、Remounted | Livecell 首屏挂载与 WebSocket 建连内部返回结构：首屏产出 `MountedPage`（失败 `MountError`），WS 握手产出 `ConnectOutcome`（`Attached` 含 `ConnectedPage` 与 `SessionPush`，或 `Remount`），跨机重挂产出 `Remounted` | [LIVECELL Transport 合同](../../crates/livecell/docs/LIVECELL.md#4-transport-合同) |
| ConnMap、FrameSink、PresenceHandler | Presence 在线表与底层 socket 连接的对接结构：分片表 `ConnMap` 持有各连接的发送端 `FrameSink`（发送 `ClientFrame`，缓存 `EventFrameState`，校验 `FrameValidator` 与内存租约 `FrameRetentionLease`，错误为 `FrameSendError` / `FrameJsonError` / `FrameDeliveryError`），跨节点消息由 `PresenceHandler` 接收 | [kxed-runtime README](../../crates/runtime/docs/PRESENCE-GUIDE.md#成员跟踪) |
| credit | Fabric 每条跨节点 TCP 连接上的滑动窗口发送配额（256 条），配额耗尽时立即返回 `Busy` 实现背压保护 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| CronPlacement、CronOwnership | 纯内存模式下决定定时任务归哪台节点调度的内部接口 `CronPlacement`（单机默认 `LocalCronPlacement`），返回 `CronOwnership`（`Owned`、`Foreign`、`Unavailable`），并通过 `CronHandoffFuture`（`CronHandoffError`）、`CronRound`（`CronRoundFuture`）与 `CronAnnounceFuture` 交接去重状态 | [TASK 第 7 节](../../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability) |
| register_deadline_set_cookie、PathPrefixTable | `kxed-core` 供插件共用的两个内部工具：请求在业务层超时回 504 时，前者仍能下发刚轮换的会话 `Set-Cookie`；后者是按路径段边界匹配最长前缀的路由表 | [SPEC](SPEC.md#request-id-与-handler-期限) |
| Departing | 节点正常停机关闭跨机连接前主动发给对端的告别控制帧，让其他节点立即感知它已下线、无需苦等心跳超时 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| EventOn、EventCodecRegistration | `#[event]` 宏在编译期注册事件编解码器 `EventCodecRegistration`（含 `EventJsonResult`），`#[on]` 宏注册订阅函数 `EventOn`。投递模式 `OnDelivery` 为 `Once`/`EveryProcess`/`Durable`，调用经 `OnCall`/`OnFuture`，结果 `EventOnOutcome` 为 `Handled`/`DecodeRejected`/`Failed`。持久订阅另有 `DurableOnName`、`DeliveryTask`，跨机帧为 `EventFrame` / `EventWireError` | [DESIGN 第 4.2 节](../concepts/DESIGN.md#42-event-和-on) |
| Fabric | 核心传输层，负责节点间通信并维护一致的成员视图（不是插件） | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| generation | 同一 `NodeId` 每次进程重启时递增的实例代次号，用于立即作废重启前残留的旧连接消息 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md#成员面与放置视图) |
| HRW | Rendezvous Hashing（最高随机权重哈希）：节点增减时仅迁移约 `1/N` 的有状态实体，其余实体原地不动 | [RESIDENT 第 5.1 节](../../crates/runtime/docs/RESIDENT.md#51-候选集与-hrw) |
| HttpBodyLimit、HttpHandlerTimeout、ProcessCapabilities、ProcessRole | 宿主注入框架状态的请求体上限标记 `HttpBodyLimit`（供 Livecell 核对上传大小）、handler 时限 `HttpHandlerTimeout`（供 Livecell 核对命令超时）、进程角色枚举 `ProcessRole`（`all`/`web`/`worker`）与进程角色能力位集 `ProcessCapabilities` | [PLUGIN 第 12 节](../../crates/core/docs/PLUGIN.md#12-挂进应用) |
| incarnation | 同一条 Cron 计划被取消后又按相同内容重建时递增的计划代次号，防止迟到的旧取消指令取消新计划 | [TASK 第 5 节](../../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence) |
| LivecellForward、LivecellInbound | Livecell 跨节点透明代理的收发两端：接入节点通过 `LivecellForward` 转发请求，页面所在节点通过 `LivecellInbound`（返回 `InboxFuture`）接收处理 | [跨节点透明代理](../../crates/livecell/docs/LIVECELL.md#82-跨节点透明代理与集群扇出) |
| membership、MembershipBackend、ChitchatMembership、StaticMembership | `MembershipBackend` 提供集群存活成员，产出 `LivePeer` / `LivePeerSnapshot`（配置枚举 `FabricMembershipBackend`，停机控制 `MembershipTermination`）。默认的 `ChitchatMembership` 走加密 UDP gossip，指标为 `GossipMetricsSnapshot`。也可用静态节点表 `StaticMembership`（条目 `StaticPeer`） | [FABRIC 第 2 节](../../crates/runtime/docs/FABRIC.md#2-成员和-mesh) |
| mesh | 集群内所有存活节点两两互联组成的全连接加密 TCP 会话网 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| PeerDiscovery、StaticPeerDiscovery、SeedDiscovery、MulticastDiscovery、StorageDiscovery | Fabric 第 1 层，发现候选节点的地址（配置枚举 `FabricDiscoveryMode`）：内置静态 `StaticPeerDiscovery`、域名 `SeedDiscovery`、组播 `MulticastDiscovery` 与共享存储 `StorageDiscovery`（`StorageDiscoveryClient`），经 `DiscoveryCtx`、`DiscoveryCancel` 与 `PeerSink` 上报候选地址 | [FABRIC 第 2 节](../../crates/runtime/docs/FABRIC.md#2-成员和-mesh) |
| TaskAdmissionGates | 节点在 Fabric 成员表里广播的两个标志位，分别表示是否接收外部根任务和内部子任务 | [FABRIC 第 2 节](../../crates/runtime/docs/FABRIC.md#2-成员和-mesh) |
| NavigationAuthorizer | Livecell 站内跳转、断线重挂与页面交互前重新核验 URL 访问权限的宿主接口：按 `AuthorizeReason`（`Navigate`/`Remount`/`Command`）与 `NavigationAuthorizeRequest` 返回 `NavigationDecision`（`Allow`/`Deny`/`Reload`/`Unavailable`） | [LIVECELL 安全合同](../../crates/livecell/docs/LIVECELL.md#9-安全合同) |
| PageAddressing、LocalAddressing | 生成带所属节点标识的页面 Token 策略 `PageAddressing`（单机无集群时退回纯随机 `LocalAddressing`，异常返 `AddressError`），任意节点收到请求都能从 Token 看出页面在哪个节点上 | [Pinned 归址](../../crates/livecell/docs/LIVECELL.md#81-状态位置与-pinned-归址) |
| Pinned | Livecell 页面的驻留方式：页面固定住在最初创建它的那台节点内存里（不随节点扩缩容迁移，原节点下线时才由浏览器触发 `Remount` 迁移） | [Pinned 归址](../../crates/livecell/docs/LIVECELL.md#81-状态位置与-pinned-归址) |
| record 层 | Fabric TCP 连接完成 Noise 密钥协商后的底层 AES-256-GCM 加密分帧传输层 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md#安全与可观测性) |
| ResidentCall、ResidentRegistration | `#[resident]` 与 `#[handles]` 宏生成的内部消息编解码与注册结构：含 `ResidentCall`、`ResidentReply`、`ResidentMessage`、`ResidentRegistration`、`MessageHandlerRegistration`、`HandlesAttribute`、启动校验错 `ResidentRegistrationError`（`DeclaredResident`）及跨机协议帧 `ResidentCallFrame`、`ResidentCallReply`、`ResidentReleaseFrame`、`ResidentReleaseReply`、`ResidentReleaseOutcome`、`WireError` | [RESIDENT 第 4 节](../../crates/runtime/docs/RESIDENT.md#4-调用语义) |
| Seen window、tombstone | 纯内存 Cron 跨节点交接时用于防重复触发的最近执行记录滑窗与已取消计划墓碑记录 | [TASK 第 5 节](../../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence) |
| session（Fabric） | 两台集群节点之间建立的那一条多路复用加密 TCP 长连接 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md) |
| takeover window | 节点接管 Resident 时向原节点握手确认释放结论的有效期，等于 `max(lease_duration + claim_grace, 1s)` | [RESIDENT 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控) |
| TaskControlAdapter、TaskOwnerTag | `TaskControlAdapter` 跨节点查询内存任务的状态、结果和进度，也负责取消（单机为 `LocalTaskControlAdapter`，集群为 `InstalledTaskControlAdapter`）。操作由 `TaskControlOperation`（`Status`/`Result`/`Cancel`/`Progress`）指定，发给单个节点返回 `TaskControlFuture`，发给多个节点用 `TaskControlFanout`。结果是带 `TaskOwnerTag`（`NodeId`）的 `TaskControlReply` 或 `TaskControlUnreachable`（`NotDelivered`/`Indeterminate`） | [TASK 第 7 节](../../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability) |
| TaskPlugin、Tasks、TaskRegistration | 托管后台任务队列、调度器与执行池的内置 `TaskPlugin`：收集宏提交的 `TaskRegistration` 进入全局表 `Tasks` 并输出死信留存告警 `RetentionWarnings` | [TASK 第 9 节](../../crates/runtime/docs/TASK.md#9-实现) |
| TaskRegisterError、TaskRegistryError | 启动期校验全部后台任务声明发现重名或哈希键冲突时抛出的两个内部注册错误（含注册函数类型 `TaskRegister`） | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |
| TaskRouteAdapter、TaskRoute | 决定后台任务在本机执行还是转发远端节点的内部路由接口 `TaskRouteAdapter`（单机 `LocalTaskAdapter`，集群 `InstalledTaskAdapter`）：返回 `TaskRoute`（`Local`/`Remote`/`Affine`），远端执行经 `RemoteExecuteRequest` / `RemoteExecuteFuture` 返回 `RemoteExecuteReply`、`RemoteRejection` 或 `RemoteExecuteError` | [TASK 第 7 节](../../crates/runtime/docs/TASK.md#7-n1n1fabric-adapter-和-durability) |
| trace context、TraceContext | 随跨节点消息帧自动透传的 25 字节分布式链路追踪上下文 `TraceContext`，让 HTTP 入口、Event、Task 与 Resident 的日志串在同一条 `trace_id` 下 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md#trace-context) |
| UploadCredentials、UploadReservation、UploadTokenKey | Livecell 上传底层票据与内存预留结构：校验 `UploadCredentials`（由 `UploadTokenKey` 签名）并在读请求体前申请有界内存配额 `UploadReservation` | [LIVECELL Transport 合同](../../crates/livecell/docs/LIVECELL.md#4-transport-合同) |
| UserPush、InstalledUserPush、InboxRefreshFuture | 通知插件解耦调用在线推送的内部 SPI：`InstalledUserPush` 实现 `UserPush` 返回 `UserPushFuture`，并在纯站内信落库后通过 `refresh_inbox`（`InboxRefreshFuture`）轻推通知已打开的网页刷新未读角标 | [notify README](../../crates/plugins/docs/NOTIFY.md) |
| WarnWindow | 合并重复的拒绝告警：同一窗口只打印一条汇总 warn 日志并附合并次数，流量激增时日志不会占满磁盘 | [LIVECELL 安全合同](../../crates/livecell/docs/LIVECELL.md#9-安全合同) |
| WireShape、WireSurface | 编译期为跨进程消息计算的字段结构指纹 `WireShape`（按 `WireSurface`：`Task`、`Dispatch`、`Event`、`Resident` 分类），仅在节点握手时作滚动升级兼容诊断参考 | [wire 形状表](../../crates/runtime/docs/FABRIC-TRANSPORT.md#wire-形状表) |
| work_intake | 节点是否继续接收新的远程 Task 与 `#[dispatch]` 调用的开关，收到停机信号瞬间置为 `false` 让对端停止派活 | [FABRIC-TRANSPORT](../../crates/runtime/docs/FABRIC-TRANSPORT.md#成员面与放置视图) |
| 不握手下界 | 默认 4.5 秒（`PLACEMENT_PROBE_TTL + lease_renew_interval + 1s`），当 `takeover window` 不短于它时，稳定视图下的节点接管可免去与旧节点握手 | [RESIDENT 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控) |
| 接管跨度 | `takeover window` 与离开保持期两者的较大值（默认 7.5 秒），旧节点断联无法完成释放握手时，新节点冷激活前最多等这么久，届时旧租约已失效 | [RESIDENT 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控) |
| 静默排除 | 某节点 gossip UDP 心跳仍通但 TCP 放置探针连续 15 秒无响应、且被多数派节点同时确认时，自动将其移出 Resident 选主候选集的保护机制 | [RESIDENT 第 5.2 节](../../crates/runtime/docs/RESIDENT.md#52-视图一致性-quorum) |
| 离开保持期 | 默认 7.5 秒（不握手下界加 `lease_duration`），从确认旧节点下线起算，等满后旧节点持有的本地租约已过期 | [RESIDENT 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控) |
| 视图指纹 | 各节点每轮对当前存活成员表计算的摘要指纹，只有本机与至少 `quorum` 个健康节点的指纹一致且新鲜（3 秒内）时，选主视图才生效 | [RESIDENT 第 5.2 节](../../crates/runtime/docs/RESIDENT.md#52-视图一致性-quorum) |
| TrustedForwardedHost | 经 `SecurityPlugin` 在 `security.trusted_proxy.trust_forwarded_host = true` 且命中可信代理时校验并注入请求扩展的对外权威主机名，统一供 `RequestOrigin`、CSRF 与 WebSocket 同源守卫读取 | [CDN 契约](../../deploy/CDN-REVERSE-PROXY-CONTRACT.md) |
| CommandTransport、PushTransport、PushReplay、SseWriter、SseWriteError | 选择 Livecell 的传输方式：`CommandTransport` 决定用户操作默认走 HTTP POST 还是 WebSocket，`PushTransport` 决定服务端推送走 SSE / WebSocket / WebTransport / None。`PushReplay` 在短暂断线后补发丢失的帧。`SseWriter`（错误 `SseWriteError`）输出带防缓冲头与心跳的 SSE 流，业务接口也能用 | [LIVECELL](../../crates/livecell/docs/LIVECELL.md) |
| RenderHookSlot、RenderHookRegistry、RenderHookRegistration、RenderHookRuntime、RenderHookCtx | 注册渲染钩子，指定插入位置和运行上下文 | [FLY](../../crates/livecell/docs/FLY.md) |
| HookAmbient、HookScope、HookLayoutKind、HookResourcePageKind、HookAccountPageKind、HookPayload、PreRenderedHook | 描述当前页面、布局、作用范围和预渲染内容 | [FLY](../../crates/livecell/docs/FLY.md) |
| DocumentHooks、DocumentHookMeta、DocumentHook、ShellHook、PageHook、ResourceHook、TableHook | 为文档、页面、资源和表格挂接渲染内容 | [FLY](../../crates/livecell/docs/FLY.md) |
| FormHook、DashboardHook、AccountHook、OverlayHook、AsyncAccountHookRegistry、OverrideHookMode | 为表单、账户和弹层注册或覆盖渲染逻辑 | [FLY](../../crates/livecell/docs/FLY.md) |
| SessionDialect、SessionStatement、SessionProbeResult、SessionPreflightReport | SeaORM 会话语句白名单预检类型：按 `SessionDialect` 声明待试跑的 `SessionStatement`，通过 `db session check` 对托管库逐条探测并输出 `SessionProbeResult` 与汇总 `SessionPreflightReport` | [CDN 契约](../../deploy/CDN-REVERSE-PROXY-CONTRACT.md) |
| ErrorFormatter、ErrorFormatCtx、ErrorSurface、OperationId、SharedErrorFormatter | 统一对外 API 的错误格式。注册到 `App` 后用于 JSON-RPC `error.data` 与 MCP `structuredContent.error`，HTTP REST（含 404/405）要另在 `Router` 或路由组上注册。Livecell、`/_rpc` 与 HTML 错误页不受影响。`ErrorSurface` 区分出口，`OperationId` 自动带上幂等操作 ID | [SPEC](SPEC.md) |
| wire 键 | 框架用 `kxed_core::key_of` 将任务、事件或 Resident 的声明名称哈希成的 64 位整数标识，用于网络帧头和数据库快速索引 | [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) |

## 平行类型

不同模块可能导出同名类型。使用完整路径区分。

**1. 两步登录返回类型：**

JSON 两步登录统一返回 auth 的 `LoginStep`（`Authenticated(AuthPrincipal)` 或 `Challenge(String)`）；Fly 原生页面登录则使用返回 `AccountPrincipal` 的 `AccountLogin`。详见[账户接口](#账户契约安全原语与可选脚手架)。

**2. 死信与后台异步投递报告（Task、Notify 与 Search 各自独立落盘）：**

| 类型名 | 共用字段 | Task（`kxed::task`） | Notify（`kxed::plugins::notify`） | Search（`kxed::plugins::search::sync`） |
| --- | --- | --- | --- | --- |
| `DeadLetter` | `id`、`failed_at`（JSON 为 `failed_at_ms`） | 任务 `TaskId`、`name` 与 `failure` | 通知 `outbox_id`、渠道、收件人与重试次数 | 索引名、主键 `key`、序号 `seq` 与原因 |
| `DeadLetterReplay` | `replayed`、`next`、`interrupted` | 重放出的 `(旧 ID, 新 TaskId)` 列表及 `failed`（实现 `Serialize`） | 重新放回待发箱的条数 | 重新入队的文档主键数 |
| `RelayReport` | `claimed`、`retried`、`dead_lettered`、`unavailable` | 无后台转发器 | 另含 `delivered`、`offline`、`unconfirmed`、`released` | 另含 `keys`、`applied`、`ignored`、`reissued`、`abandoned`、`written` |

另注：Fly 运维面板 `kxed::plugins::livecell::fly::ops` 下也有供页面渲染的只读副本 `DeadLetter`、`DeadLetterPage`（由 `QueueAdmin` 从 Task 转换）以及 `InspectedRequest`、`InspectedStatement`、`InspectedLog`（由 `RequestLog` 从 `kxed::plugins::inspect` 转换）。

**3. 容易混淆的相近身份与展示类型对照：**

| 类型对 | 各自所在模块 | 一句话区分该用哪一个 |
| --- | --- | --- |
| `AccountProfile` vs `ViewerProfile` | `fly::account` vs `livecell` | `AccountProfile` 是个人设置页读写数据库的账号记录（用户名、昵称、是否绑了 TOTP）；`ViewerProfile` 是顶栏菜单渲染用的只读展示资料（含头像与最多 `MENU_TENANT_LIMIT` 个常用切换租户 `menu_tenants`） |
| `ViewerTenant` vs `TenantChoice` | `livecell` vs `livecell::sdui` | 两者都表示租户切换下拉框里的一行（`id`、`name`、`with_current`），`ViewerTenant` 是宿主提供的身份数据，`TenantChoice` 是 SDUI 下拉组件内部的渲染副本 |
| `Identity` vs `RequestViewer` | `kxed::identity` vs `kxed::plugins::livecell` | `Identity` 给后端接口鉴权、查库（`CurrentTenant`）和发后台任务（`TaskIdentity`）用；`RequestViewer` 解引用为 `Viewer`，专供普通 HTTP 接口调用需要 `&Viewer` 的 Fly / Livecell 服务方法 |
| 两个 `TopicMessage` | `kxed::presence` vs `kxed::plugins::livecell` | 前者是 `ctx.subscribe_topic` 收到的 WebSocket 广播流元素（解码错返 `AppErr`）；后者是 `LivecellRuntime::publish` 推给实时网页组件的内部消息（解码错返 `LiveError`） |
| `AppCtxLivecell` vs `LivecellAppCtx` | `kxed` vs `kxed::plugins::livecell` | `AppCtxLivecell` 让后端通过 `ctx.livecell()?` 向网页推通知；`LivecellAppCtx` 让网页按钮事件反向调后端的 Task、Event 与 Resident |

## 多义词

### actor

都表示「这次操作是谁发起的」，但用在不同模块：

- **数据库审计操作者（`kxed_core::audit::Actor`）**：由 `(guard, subject)` 组成，`#[audit]` 表自动盖章与 `TaskCtx::actor()` 用它。
- **Fly 后台管理操作者（`FlyActor`）** 记录操作发起人的账户 ID。`FlyAccounts::actor_of` 从可信 `Viewer` 核验身份，`admin_for` 将操作者绑定到审计记录。`admin_of` 合并这两步。应用另行判断业务权限。

### command

- **CLI 运维子命令**：二进制自带的命令行工具（如 `./app task list`），用 `#[derive(Command)]` 定义。
- **Livecell 前端交互命令**：用户在网页上点击按钮或提交表单时，浏览器通过 WebSocket / POST 发给服务端页面组件的一次事件请求（受 `command_timeout` 约束）。

### Denied 与 Forbidden

都表示「当前用户无权操作（HTTP 403）」，按所属分层命名不同，框架内部已实现 `From` 自动互转：

- **Fly 业务资源层叫 `Denied`**：如 `ResourceErrorKind::Denied`、`ResourceError::denied(..)` 以及账户操作越权 `AccountError::Denied`。账户操作的其他失败不叫 `Denied`：会话失效为 401 `SignedOut`，两步验证失效为 401 `ChallengeInvalid` / `invalid_login_challenge`，账号不存在或非本租户成员为 404 `NotFound` / `NotMember`，CSRF 失败为 403 `CsrfRejected`，停用账号或错密为 `InvalidCredentials`。详见 [AccountError 的出口](../../crates/livecell/docs/FLY.md#accounterror-的出口)。
- **Livecell 运行时与 SDUI 组件层沿用 HTTP 状态名叫 `Forbidden`**：如 `LiveError::forbidden(..)`、`ViewState::Forbidden`、`ResultView::forbidden()`、`RecordError::forbidden(..)` 与 `ListState::forbid(..)`。

### event

- **后端业务事件（`#[event]`）**：用 `ctx.emit(event)` 在服务模块或跨节点间解耦广播的消息，由 `#[on(E)]` 函数订阅。
- **Livecell 网页交互事件（`ComponentEvent`）**：用户在浏览器点击按钮或输入文字触发的服务端回调方法 `LiveComponent::event`。
- **异常监控上报事件（`ErrorEvent`）**：5xx 报错或任务死信时发给 `ErrorReporter`（如 Sentry）的脱敏告警记录。

### generation 与代次

三个互不相干的递增版本号，用来防止旧状态覆盖新状态：

1. **节点重启代次（`fabric.generation`）**：同一台节点重启后递增，作废重启前的旧网络连接帧。
2. **定时计划重建代次（`incarnation`）**：同一条 Cron 计划删掉重建后递增，防止迟到的旧取消指令取消新计划。
3. **代码发版定时任务代次（`tasks.cron.generation`）**：唯一需要人工在回退上一版代码时临时配置的代次，让该版本定时任务声明重新生效。

### guard

`AuthGuard` 和 `GuardName` 区分普通用户 `user` 与员工后台 `admin` 等独立登录体系。Fly 账户服务通过 `GuardBinding`、`set_guard` 和 `clear_guard` 绑定所属体系。

### kind

- **前端 WebSocket 消息类型字段**：JSON 消息里的 `"kind"` 字段，等于 `#[event]` 的事件名。
- **组件错误分类（`LiveErrorKind`）**：决定 Livecell 报错返回什么状态码和提示级别。
- **底层二进制帧与存储列标识**：Fabric 内部帧头类型编号与 Task 数据库表的 `kind` 列，业务开发不直接接触。

### key

前四种由业务代码传入，后两种由框架自动生成（防重对比表见 [去重与并发限制](../guide/10-tasks.md#去重与并发限制)）：

- **幂等键（`.key(k)`）**：防客户端网络重试把同一笔请求提交两次，同键返回原任务句柄。
- **唯一键（`unique`）**：同键任务还没跑完前，阻止相同业务对象的任务重复进队列。
- **互斥键（`exclusive`）**：允许进队列，但保证全集群同一时刻同键任务最多只有 1 条在跑，其余排队或跳过。
- **子任务键（`ChildKey`）与亲和键**：Map 分片子任务的唯一名，以及让任务贴近指定 Resident 节点运行的路由键。
- **投递键（`TaskCtx::delivery_key()`）**：任务函数内部拿到的稳定去重键，调外部支付/发信 API 时传给对方防重。
- **wire 键（`TaskSpec::KEY`）**：框架对声明名字自动计算的 64 位数字哈希。

### mesh

区分同应用集群底层连接网与跨应用内网互联插件：

- **Fabric 底层节点网格（`mesh`）**：同一应用多实例之间两两建立的加密 TCP 全连接会话网，对业务透明，供 Resident、Task、Event 与 Presence 内部转发（见 [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md)）。
- **跨应用私网双向互联插件（`MeshPlugin`）**：多个不同 `kxed` 应用在独立私网端口（`mesh.bind`、默认路径 `/_mesh/v1`、协议 v2）建立全双工 WebSocket 长连接，承载同步 RPC、异步通知、多副本并发扇出与信用背压双向流（见 [应用间通信](../../crates/plugins/docs/MESH.md)）。

### notify

按调用对象区分四种不同的通知动作：

- **`ctx.resident::<R>(id).notify(msg)`**：向内存有状态对象 Resident 单向发一条消息，不等返回值。
- **`ctx.notify(&to, notification)`**：调用通知插件发送持久化站内信、短信或邮件（落库可靠重试）。
- **`ctx.livecell()?.notify(uid, (level, msg))`**：在后台任务或接口里，向某个在线用户当前打开的所有网页右上角弹一条即时提示（不落库）。
- **组件 `EventCtx` 里的 `ctx.notify(level, msg)`**（或 `Notification::send(ctx)`）：在按钮点击响应里直接给当前这一个浏览器标签页弹一条即时提示。

### Notification

- **`kxed::plugins::notify::Notification`（trait）**：后端通知插件里定义一条业务通知模板（发往哪些渠道、标题正文是什么）的接口。
- **`kxed_livecell::sdui::Notification`（struct）**：前端页面右上角弹出轻提示气泡（Toast）的构建器。

### policy

认证配置中的 `AuthPolicy` 决定哪些请求需要登录。Cedar 策略决定主体可以执行的动作，两者分别见[身份方式](../../crates/plugins/docs/AUTH.md#身份方式)和[授权规则](../../crates/plugins/docs/AUTHZ.md)。

### publish

- **插件声明期发布元数据（`PluginDeclaration::publish`）**：插件组装阶段向其他插件公开静态配置信息（如登录页路径 `LoginPageRegistration`），供 `ProcessLocalProbe::published` 在启动预检时交叉核对。
- **向实时网页广播局部刷新（`ctx.livecell()?.publish`）**：后端数据变更后向订阅了某主题的所有打开网页推送消息，触发页面组件 `info` 局部重绘（另外，流式 procedure 推送事件使用 `ctx.publish::<E>`）。

### resource

- **后端 REST 资源路由（`kxed::http::ResourceRoutes`）**：调 `router.resource("posts", ..)` 快速绑定一组手写 HTTP handler 的路由语法糖。
- **Fly 后台 CRUD 资源契约（`ResourceContract`）**：声明表格列与表单字段，让 Fly 自动生成整套后台增删改查四个可视化页面（其页面地址表也叫 `fly::ResourceRoutes`）。

### routes

- **`App::routes(|router| ..)`**：在代码中注册业务 HTTP 接口路由的方法。
- **`./app routes`**：在终端打印当前应用全部已注册 URL 与方法的离线命令。
- **`routes!(..)`**：OpenAPI 插件宏，把带文档注解的 handler 打包交给 `router.api(..)` 同时挂载路由并生成接口文档。
- **`tasks.routes.<task>`**：配置文件中将指定后台任务改投到其他工作队列的路由配置项。

### scheme

- **登录认证方式名（`Identity::scheme()`）**：记录当前用户是通过 Cookie Session、Bearer Token 还是 JWT 登录的标识字符串。
- **Webhook 签名算法标准（`WebhookSource::SCHEME`）**：声明入站 Webhook 采用 `WebhookScheme` 中的 `Stripe`、`Github`、`StandardWebhooks` 还是默认 `Kxed` 验签格式。

### session

四种不同的「会话」，沟通与排查时请带上定语：

1. **Fabric 节点连接会话**：两台后端服务器之间建立的内部加密 TCP 连接。
2. **HTTP Cookie 会话（`SessionPlugin`）**：传统 Web 存在浏览器 Cookie 对应的服务端键值存储（存闪存消息、未登录购物车等）。
3. **登录认证会话（`AuthSessions` / `StoredAuthSession`）**：用户账号密码登录后签发的可随时在后台踢下线的登录记录。
4. **Livecell 页面会话**：浏览器打开一张实时交互页面后在服务端节点内存里维持的组件状态实例。

### Table 与 Record

- **CLI 命令行输出表格（`kxed::command::{Table, Record}`）**：自定义运维子命令在终端打印对齐表格与键值详情的返回类型（不进 `prelude` 以免与数据库迁移里的 `Table` 重名）。
- **SDUI 网页数据表格（`kxed_livecell::sdui::{Table, Record}`）**：管理后台网页上支持排序、筛选、分页和勾选批量操作的交互式表格组件与单行数据封装。

### tenant

多租户访问分为四个环节。打开 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite` 之一后，`kxed::tenant` 与 `kxed::audit` 同时提供属性宏 `#[kxed::tenant]` / `#[kxed::audit]` 以及 `TenantScoped` 等数据库扩展方法。

1. **身份携带的租户（`Identity::tenant()`）**：用户登录凭证或 JWT（`auth.jwt.tenant_claim`）里绑定的所属租户。
2. **请求提取与路由核对（`CurrentTenant`、`tenant_route`）**：在接口入口提取租户并校验 URL 路径里的租户参数未越权。
3. **后端模型强制租户隔离（`#[tenant]`）**：标在 SeaORM 实体上，让所有增删改查强制要求传入当前租户（通过 `TenantScoped` 编译期拦截忘带租户条件的裸查询 `Entity::find()`）。
4. **Fly 后台数据服务租户隔离（`DataScope`）**：Fly 资源页通过 `scope_resolver(Viewer)` 自动为后台增删改查追加的租户过滤条件。

### webhook

围绕同一个 `S: WebhookSource` 类型的三处配合用法：

- **启动前预检密钥（`App::webhook::<S>()`）**：组装 `App` 时调用，让 `config check` 和启动阶段提前检查是否漏配密钥。
- **请求入口自动验签（`VerifiedWebhook<S>`）**：写在 HTTP handler 参数位置，验签通过才进函数，伪造请求自动回 403 `signature_invalid`。
- **代码内手动签发或验签（`ctx.webhook::<S>()?`）**：在业务代码里获取 `Webhook` 句柄，向外发送 Webhook 时调用 `.sign(body)` 生成签名头。

### widget

- **SDUI 纯渲染卡片契约（`Widget` trait）**：只负责把现成数据画成图表或指标卡，自己不查数据库。
- **Fly 异步取数看板卡片（`DashboardWidget` trait）**：先按当前登录人权限异步查数据库，再把数据塞进关联类型 `DashboardWidget::Widget` 渲染出来，通过 `DashboardWidgets::widget(w)` 挂进 Fly 仪表盘。

### 删除账户

删除 Fly 后台账户用 `AccountAdmin::delete_user`。要和业务行在同一事务里删，用 `FlyIdentityService::delete_user_within` 或 `FlyAdmin::delete_user_within`。失败时返回：

- 还有业务外键引用该账户：409 `account_referenced`。
- 账号不存在：404 `NotFound`。
- 传入的事务属于另一个数据库：500 `WrongDatabase` / `account_transaction_database_mismatch`。

删除账号与成员关系后，原会话在下一次请求复查时失效。CLI 命令 `./app fly user delete` 会立即撤销会话。

### 账户契约、安全原语与可选脚手架

- **多登录标识与表单配置**：`AccountIdentifier` 表示单个已绑定登录标识（如用户名、邮箱、手机号、工号），`LoginFieldConfig` 配置登录页主标识输入项的标签、占位提示、`type` 与 `autocomplete`。
- **安全原语复用**：`PasswordHasher`、`PasswordParams`、`SecurityStamp`、`TotpEngine`、`TotpSealer` 与 `RecoveryCodeEntry` 面向自定义业务账户表导出，供任意 `AccountService` 实现复用 Argon2id 哈希、安全戳与 TOTP/恢复码能力。
- **可选 SeaORM 账户脚手架**：`AccountTables` 显式声明 5 张账户表名（无默认 `fly_*` 表名兜底），表名非法或重复时返回 `AccountTablesError`。

### push、broadcast 与 notify

向前端推消息有六种写法，按「推给谁」和「用户离线时要不要留存」选：

| 调用写法 | 推送目标 | 用户离线时 | 典型适用场景 |
| --- | --- | --- | --- |
| `ctx.push(uid, event)` | 该用户当前在线的全部 WebSocket 连接 | 返回 `Ok(false)`，不留存 | 即时在线提醒（如新私信角标跳动） |
| `ctx.broadcast(topic, event)` | 全集群加入了该频道的全部 WebSocket 连接 | 不留存 | 聊天室群聊、协作白板实时广播 |
| `ctx.notify(&to, notification)` | 指定收件人（支持站内信 + 在线推送 + 邮件/短信） | 站内信落库保留，外部渠道后台重试 | 用户下次上线仍需在消息中心看到的正式通知（如审批通过、导出完成） |
| `ctx.livecell()?.notify(uid, (level, msg))` | 该用户此刻打开着的所有 Livecell / Fly 网页标签页 | 不留存 | 后台异步任务跑完后在用户网页右上角弹一条成功提示 |
| `ctx.livecell()?.broadcast(topic, effect)` | 全集群订阅了该主题的所有 Livecell 网页 | 不留存 | 多人同时查看同一张实时监控页时的群发局部刷新 |
| `ctx.livecell()?.broadcast_all(effect)` | 全集群此刻打开着的所有 Livecell 网页（不限用户与主题） | 不留存 | 全站停服维护倒计时横幅公告 |

`ctx.push`、`ctx.notify`（`Recipient::user_of(&guard, subject)`）与 `ctx.livecell()?.notify` 用同一个用户标识 `identity.uid()`（或 `Uid::of(&guard, subject)`），不用自己拼接。直接操作 `LivecellRuntime` 时，同名方法返回 `RuntimeError`。详见 [PRESENCE 第 1 节](../../crates/runtime/docs/PRESENCE.md#1-presencepush-和-broadcast)、[通知教程](../guide/13-notifications.md) 与 [LIVECELL 实时投递](../../crates/livecell/docs/LIVECELL.md#在-handler-与-task-里投递)。

### 常用扩展入口速查

- **HTTP 资产与路径归一化**：`EmbeddedAssets` 与 `EmbeddedAsset` 用于编译期内嵌静态资产并带强 ETag 响应；`TrailingSlashPolicy`、`TrailingSlashLayer` 与 `TrailingSlashService` 在路由匹配前统一处理尾斜杠。
- **认证与幂等**：`PersonalAccessTokens` 与 `AlwaysValidSession` 用于无状态 PAT 守卫；`IdempotencyConfig`、`IdempotencyFingerprinter`、`IdempotencyKeyScopeExtractor`、`IdempotencyConflict`、`IdempotencyConflictFormatter`、`IdempotencyKey`、`IdempotencyLayer` 与 `IdempotencyService` 让路由支持 `Idempotency-Key`。同键请求重放原结果，业务指纹不同返回 409。键的作用域和冲突响应可自定义，handler 从 `Extension<IdempotencyKey>` 取键。
- **开关、国际化与表格导出**：`FeatureMeta`、`FeatureScopeConfig`、`FeatureScopeLoader`、`ScopeOption`、`ScopeOptionsFuture`、`FeatureSummary` 与 `FeatureScopeOverride` 描述功能开关的显示信息、当前状态和按范围覆写，可选范围可以写死，也可异步加载；`LocaleNegotiation` 汇总请求语言协商结果；`MultiSheetExport` 支持多工作表流式导出。
- **Fly 表单与权限**　`FlyForm`、`FlyRecord` 与 `FlyResource` 从结构体生成表单、记录和资源。`Viewer::roles()` 读取租户角色，`app_roles()` 读取应用岗位，`groups()` 读取用户组。`RequireTotpPolicy` 控制两步验证要求。
- **无数据库的 Spoke**　`FlyStatelessSpokePlugin` 读取 `StatelessSsoClaims`。`SsoRevocationCheck` 和 `SsoStrictOriginCheck` 负责吊销与来源校验。`FlySwitcherHub` 和 `FlySwitcherSpoke` 共享应用切换器信息。
- **运维页面**　用 `CronEntryBuilder`、`CronRegistrar` 注册定时任务。`CronAdmin` 通过 `CronScheduleView`、`CronSchedulePageView` 和 `CronSchedulesResource` 提供调度列表。`NotifyAdmin` 和 `StoreNotifyAdmin` 提供通知通道及死信记录，分别由 `NotifyChannelView`、`NotifyDeadLetterView`、`NotifyDeadLetterPageView`、`NotifyChannelsResource` 和 `NotifyDeadLettersResource` 展示。`PluginMigrations` 汇总已注册插件的数据库迁移。

### 统一持久化存储契约与动态表名

业务模块用存储接口读写数据，用 `<Module>Tables` 指定物理表名。表名不合法时会返回 `TableNameError` 或模块的 `*TablesError`。校验规则和插件入口见[动态表名规范](SPEC.md#统一持久化存储契约与动态表名规范)。

| 用途 | 表名与错误类型 | 存储接口与实现 |
| --- | --- | --- |
| 任务、账本和会话 | `TaskTables`、`LedgerTables`、`LedgerTablesError`、`SessionTables` | `TaskStore`、`LedgerStore`、`SessionBackend` |
| 状态机和领域事件 | `StateMachineTables`、`DomainEventTables` | `StateMachineStore`、`DomainEventStore` |
| 可靠推送与 Webhook | `ReliablePushTables`、`ReliablePushTablesError`、`WebhookTables`、`WebhookTablesError` | `ReliablePush`、`WebhookOutboxStore` |
| 认证、授权与第三方登录 | `AuthTables`、`AuthTablesError`、`AuthzTables`、`AuthzTablesError`、`OAuthTables`、`OAuthProviderTables` | `AuthStore`、`EntityStore`、`OAuthIdentityStore`、`OAuthProviderStore` |
| 审计 | `AuditTables`、`AuditTablesError` | `AuditLogStore`、`SqlAuditLogStore` |
| 动态配置 | `SettingsTables`、`SettingsTablesError` | `SettingsStore`、`SettingsStoreFuture`、`SettingsRow`、`SqlSettingsStore` |
| 功能开关 | `SettingsTables` | `FeatureFlagStore`、`FeatureStoreFuture`、`FeatureOverrideRow`、`SqlFeatureFlagStore` |
| 站内信与通知投递 | `NotifyTables` | `NotifyStoreBackend`、`NotifyStoreFuture`、`SqlNotifyStore`、`NewNotification`、`OutboxDelivery` |
| 缓存与分布式锁 | `CacheTables` | `CacheBackend`、`CacheFuture`、`SqlCacheStore`（别名 `SqlCacheBackend`） |
| 增量预聚合 | `RollupTables` | `RollupLedgerStore` |
| 搜索同步 | `SearchSyncTables` | `SearchSyncStore`、`SqlSearchSyncStore` |
| 动态翻译 | `I18nTables` | `TranslationStore`、`TranslationStoreFuture`、`SqlTranslationStore` |

### 前端子应用与游戏桥接

| 术语与导出 | 用途说明 | 参考 |
| --- | --- | --- |
| createSubAppBridge、createSubAppHost、SUBAPP_PROTOCOL_VERSION、DEFAULT_HIGH_RISK_CAPABILITIES、SubAppInitialContext、SubAppPlayerInfo、SubAppProtocolMismatchInfo、SubAppLifecycleEvent | `@kxed/solid` 连接子应用与宿主。双方用 `kxed_sub_rpc` 协商协议版本，不在 origin 白名单里的一律拒绝，宿主在 `handshake_ack` 里给出初始上下文，`whenReady` 超时后子应用按 `standalone` 运行。之后同步 `locale_change`/`audio_change`/`account_change`。高危能力要宿主确认后才执行，能力列表可配置 | [@kxed/solid](../../clients/solid/README.md) |
| createGameBridge、applySafeAreaCssVars、DEFAULT_ALLOWED_GAME_EVENTS、GameBridge、GameSessionTicket、GameScorePayload、GameMilestonePayload | `@kxed/game-core` 连接游戏与宿主。运行时随宿主暂停恢复主时钟，宿主静音优先，同步安全区变量与视口，并捕获全局错误。另外防止重复游玩、隔离存档，会话票据只放内存，埋点只收白名单事件，也支持分享 | [@kxed/game-core](../../clients/game/core/README.md) |
| createFluentI18n、createDeliveryMessages、FluentCatalog、createSolidFluent、FluentProvider、useFluent、bindFluentText | 客户端 Fluent 文案：`@kxed/fluent` 负责查词、切换语言与换上服务端发布的文案，`@kxed/fluent/solid` 接入 Solid，`@kxed/game-pixi` 的 `bindFluentText` 绑定 Pixi 文字 | [@kxed/fluent](../../clients/fluent/README.md) |
| createGameI18n、GAME_SYSTEM_FONT_STACKS、getSystemFontProfile、normalizeLocaleTag、getBaseLocale、resolveTextDirection | `@kxed/game-core` 管理游戏的语言和系统字体。文案用 `@kxed/fluent`，切换语言时同步文档语言与 RTL 方向，并设置印度各书写系统与乌尔都语 Naskh 的系统字体变量 | [@kxed/game-core](../../clients/game/core/README.md) |
| `GameShell`、`DEFAULT_GAME_SHELL_MESSAGES`、`GameShellMessages` | `@kxed/game-web` 游戏外壳与可注入多语言文案：消费 `--kxed-safe-area-*` 安全区变量与系统字体变量，默认英文兜底并支持通过 `i18n` / `messages` 动态注入 | [@kxed/game-web](../../clients/game/web/README.md) |

### 跨插件契约、事件总线与统一身份

| 术语与导出 | 用途说明 | 参考 |
| --- | --- | --- |
| `PluginBundle`、`AppStorageDefaults`、`AuditActorMapper`、`CanonicalAuditActorKind`、`MappedAuditActor`、`BlindIndexKeyRing`、`BlindIndexKeyError`、`RequestTimezone`、`TimezoneOrigin`、`TimezoneError` | 核心 crate 给各插件共用的类型：组合插件、全局默认表前缀、审计主体到固定枚举的映射、可轮换密钥的 HMAC-SHA256 盲索引，以及从请求取 IANA 时区 | [插件开发](../../crates/core/docs/PLUGIN.md) |
| `EventEmitter`、`PluginEventBus`、`EventEnvelope`、`EventMeta`、`EventCausation`、`EventDeliveryMode`、`EventEmitError`、`EventEmitFuture`、`PendingEvents` | 插件之间传递事件的总线接口，内容原样投递、不脱敏，由 `EventPlugin` 注入，可投给本机、集群广播和持久化订阅。事件带因果链，跳数有上限，防止循环触发。事务里发的事件在提交后派发 | [Event 合同](../../crates/runtime/docs/EVENT.md) |
| `CorsExemptPaths`、`WsOriginExemptPaths`、`CsrfExemptPaths`、`PreferredLocale`、`NotificationLocale`、`RenderedNotification`、`InspectedPanels`、`InspectedPanelTrace`、`InspectedPanelPayload` | 插件登记免 CORS、免 WebSocket Origin、免 CSRF 检查的路径，按用户偏好语言渲染通知，以及把诊断面板快照交给 `Inspect` | [安全插件](../../crates/plugins/docs/HTTP-SECURITY.md) · [多语言](../../crates/plugins/docs/I18N.md) · [运行时诊断](../../crates/plugins/docs/INSPECT.md) |
| `SettingsCapability`、`SettingsEventBus`、`SettingsChangeEvent`、`SettingChangedEvent`、`FeatureFlagChangedEvent`、`FeatureFlagChangeAction`、`MailEventBus`、`MailEvent`、`MailSentEvent`、`MailSendFailedEvent`、`ObjectStoreEventBus`、`ObjectStoreEvent`、`ObjectStoreOperation` | 设置、邮件与对象存储插件的脱敏事件总线与能力标记 | [官方插件](../../crates/plugins/docs/README.md) |
| `DeliveryEventEmitter`、`DeliveryEvent`、`DeliveryEventKind`、`DeliveryEventListener`、`NshEventEmitter`、`NshEvent`、`NshEventKind`、`NshEventListener`、`NotifyEventSink`、`NotifyEventHook`、`NotifyEvent`、`NotifyEventOutcome` | 交付、Native Shell 与通知插件的标准脱敏事件与回调 | [官方插件](../../crates/plugins/docs/README.md) |
| `StateMachineEventEmitter`、`StateMachineEventKind`、`StateMachineEventListener`、`StateMachineTransitionEvent`、`WebhookEventSink`、`WebhookEventHook`、`WebhookEvent`、`WebhookEventKind` | 状态机与 Webhook 插件的标准脱敏事件与发射接口 | [状态机](../../crates/plugins/docs/STATE-MACHINE.md) · [Webhook](../../crates/plugins/docs/WEBHOOK.md) |
| `GrpcEvent`、`GrpcEventHook`、`GrpcEventOutcome`、`JsonRpcEvent`、`JsonRpcEventHook`、`JsonRpcEventOutcome`、`McpEvent`、`McpEventHook`、`McpAuditOutcome`、`LedgerDomainEvent`、`LedgerBatchCommittedEvent`、`LedgerSnapshotSavedEvent`、`LedgerEventSink`、`NoopLedgerEventSink` | RPC 协议适配与复式账本的标准脱敏事件及接收器 | [协议适配](../../crates/plugins/docs/RPC.md) · [账本](../../crates/plugins/docs/LEDGER.md) |
| `IdentityPlugin`、`IdentityCapability`、`IdentityBackend`、`IdentityBackendKind`、`IdentityConfig`、`IdentityPolicy`、`RuntimePolicyOverrides`、`RealmConfig`、`PasskeyRealmConfig`、`ScopeRule`、`IdentityRule`、`CredentialRules`、`PasswordPolicy`、`TotpRuleConfig`、`PasskeyRuleConfig` | 统一身份插件的存储后端、Realm 与凭据策略配置 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `OtpRuleConfig`、`OAuthRuleConfig`、`ApiKeyPolicy`、`WithdrawalPinPolicy`、`SessionPolicy`、`SessionTransport`、`WebSessionConfig`、`AppSessionConfig`、`GuestSessionConfig`、`CookiePolicy`、`CookieSameSite`、`OverflowPolicy`、`ErasurePolicy`、`DeleteMode`、`ReRegistrationPolicy` | 统一身份的会话传输与多端策略、账户删除方式，以及删除后能否再注册的三档策略 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `IdentityService`、`IdentityHandle`、`IdentityRateLimiter`、`SessionReadCache`、`IdentityError`、`IdentityEvent`、`IdentityEventBus`、`IdentityHooks`、`NoopIdentityHooks`、`SharedIdentityHooks`、`AuthActionKind`、`RiskCtx`、`RiskDecision`、`IdentityMetrics`、`IdentityMetricsSnapshot` | 统一身份核心服务、风控钩子、事件总线与低基数指标 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `UtcTimestamp`、`BlindIndexRing`、`AuditActorStamp`、`NormalizedIdentifier`、`PublicIdGenerator`、`PrefixedRandomGenerator`、`RandomDigitsGenerator`、`SequentialGenerator`、`BootstrapAdminOutput`、`IdentityCliOps`、`IdentityDryRunReport` | 统一身份时间戳、轮换盲索引、公开号发号器与运维 CLI | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `User`、`UserView`、`UserKind`、`UserStatus`、`UserIdentity`、`UserIdentityView`、`IdentityType`、`IdentityStatus`、`UserCredential`、`UserCredentialView`、`CredentialType`、`CredentialStatus`、`ApiKeyMeta`、`PasskeyMeta`、`TotpMeta` | 统一身份核心主体、外部标识与多因子凭据数据模型 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `UserSession`、`UserSessionView`、`SessionKind`、`SessionTicket`、`SessionWithUser`、`ChallengeTokenPayload`、`RequiredAction`、`AuthEventRecord`、`UserMergeRecord`、`UserPrivacySnapshot` | 统一身份会话、跨源换票、半认证挑战、合并与隐私快照模型 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `TenantRecord`、`TenantStatus`、`MembershipRecord`、`MembershipStatus`、`TenantInvitationRecord`、`TenantInvitationStatus`、`IssuedTenantInvitation`、`TenancyService`、`TenancyStore`、`TenantSortBy`、`UserSortBy`、`PageResult` | 统一身份多租户扩展服务、成员、邀请与分页查询模型 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `IdentityStore`、`SharedIdentityStore`、`MemoryIdentityStore`、`SqlIdentityStore`、`IdentityTables`、`BindIdentityRequest`、`DeleteAccountRequest`、`ImportUserRequest`、`IssueApiKeyRequest`、`IssueSessionOptions`、`IssuedApiKey`、`IssuedSession` | 统一身份存储契约、SQL 实现与注册/绑解绑/令牌签发请求 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `LoginOutcome`、`PasswordLoginRequest`、`AutoPasswordLoginRequest`、`RebindIdentityRequest`、`RegisterRequest`、`RekeyReport`、`ReopenAccountRequest`、`TotpEnrollmentOutput`、`TxOutput`、`UserAccountSummary`、`VerifiedApiKey` | 统一身份登录、改绑、冷静期恢复、密钥轮换与事务输出类型 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `IdentityRoutes`、`RouteSlot`、`IdentitySessionMiddleware`、`IdentitySessionMode`、`IdentitySessionExtractor`、`AuthSession`、`CurrentIdentity` | 统一身份自带的标准路由与多 Realm 会话鉴权中间件 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
| `IdentityAuthValidator`、`CedarIdentitySubscriber`、`CedarPrincipalChange`、`IdentityOidcSubjects`、`IdentityOAuthSubjectSource`、`IdentityHubPatVerifier`、`IdentityMcpAuthenticator`、`IdentityJsonRpcAuthenticator`、`FlyIdentityAdapter`、`IdentityApiTokenService` | 统一身份对接 Cedar、OIDC、AuthSync、MCP、JSON-RPC 与 Fly 的适配器 | [统一身份](../../crates/plugins/docs/IDENTITY.md) |
