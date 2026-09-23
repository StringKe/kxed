# kxed

kxed 是 Rust backend framework。开发者在一份代码中编写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、Event 和 Resident，构建一个 binary，并用同一套 API 运行一个或多个进程。

`N=1` 就是一台普通 backend 进程。增加同一 binary 的进程只增加执行面，不改变 handler、业务类型或应用结构。成员关系、mesh、`NodeId`、`tell`、`ask` 和 HRW 放置属于框架内部 Fabric，不进入 `kxed::prelude`；kxed 没有全局选主，`steal` 是保留 wire kind 且没有生产者。

kxed 不是分布式框架产品、CLI、代码生成器、持久消息系统或服务网格。`kxed` crate 是官方默认组合与便利 facade，不是强制依赖边界；应用也可以直接组合 capability crate、官方 plugin crate 和第三方 plugin。

## Quickstart

kxed 固定使用 Rust `1.98.0`（本仓库由 `rust-toolchain.toml` 钉住）。从空目录起一个最小 HTTP backend 需要三个文件动作。

第一步，建 crate 并声明唯一依赖。最短路径的应用 manifest 只声明 `kxed`；Tokio、axum、serde、metrics 和官方插件都从 facade 取用，不必重复写进 `[dependencies]`：

```toml
[package]
name = "my-backend"
version = "0.1.0"
edition = "2021"

[dependencies]
kxed = "0.1"
```

第二步，写 `src/main.rs`。应用代码保持普通 axum backend 的写法：

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(|| async { "hello from kxed\n" }));
        })
        .run()
        .await
}
```

第三步，零配置直接跑。默认 HTTP listener 是 `127.0.0.1:8080`，`/healthz`、`/readyz` 和 `/metrics` 由框架保留：

```bash
cargo run
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
```

同一份代码在本仓库里是 [`examples/hello`](examples/hello/README.md)，可以用 `cargo run --locked -p kxed-example-hello` 直接运行。

需要官方插件时在 feature 里选入，不改 `App` 的写法：

```toml
[dependencies]
kxed = { version = "0.1", features = ["security", "auth", "authz", "session-memory"] }
```

## 下一步读什么

| 我要做的事 | 读这一份 |
|---|---|
| 从空目录写出第一个带 HTTP、WebSocket、Task、Cron 和有状态实体的进程 | [`docs/GUIDE.md`](docs/GUIDE.md) |
| 理解框架给了什么、边界在哪 | [`docs/MODEL.md`](docs/MODEL.md) 开发者心智模型，[`docs/SPEC.md`](docs/SPEC.md) 产品行为 |
| 写一个 plugin（自己的或发布给别人的） | [`docs/PLUGIN.md`](docs/PLUGIN.md) |
| 写一个 SDUI 组件（字段、列、entry、widget、主题槽位） | [`docs/LIVECELL-COMPONENT.md`](docs/LIVECELL-COMPONENT.md) |
| 做管理界面、表格、详情页与面板骨架 | [`docs/LIVECELL.md`](docs/LIVECELL.md) |
| 做账号、房间这类有状态实体 | [`docs/RESIDENT.md`](docs/RESIDENT.md) |
| 部署到多进程、容器或 Kubernetes | [`deploy/`](deploy) 与本文件「N=1、N>1 与部署 preset」 |

全部文档索引见本文件末尾的「产品文档」。

## 使用便利 facade：一个 App，一套编程模型

选择 `kxed` facade 时，`App` 是组合根：

- `routes`、`axum_router` 和 `ws` 组装 HTTP 与 WebSocket；
- `on_tcp`、`tcp_framer` 和 `on_udp` 组装业务 TCP 与业务 UDP；
- `events` 配置 Event 声明注册，`#[task]`、`#[event]` 和 `#[resident]` 宏声明经对应 plugin 装配；
- `plugin` 注册业务插件或官方插件；
- `start` 返回可显式关闭的 `Running`，`run` 等待 SIGINT 或 SIGTERM 后走同一退出路径。

入站请求在哪个进程收到，handler 就在哪个进程执行。普通 HTTP、WebSocket、TCP 和 UDP 不会为了多进程而转发。只有业务显式使用的 Task、result dispatch、Event、push 和 broadcast 会借助内部 Fabric 到达其他执行面。

| 表面 | 开发者 API | 核心语义 |
|---|---|---|
| HTTP | axum Router、extractor、middleware | 收包进程直接执行和响应 |
| WebSocket | `Ws::recv/send_text/send_bytes/bind/join/leave/close`、`WsExt::send` | 默认 HTTP upgrade，连接固定在接入进程 |
| TCP | `Tcp::recv/send/bind/join/leave/close`、`TcpFramer` | 默认 `u32le length + payload`，支持 streaming codec |
| UDP | `Datagram`、`UdpCtx::reply/bind_addr` | 一数据报一次本机 handler，不保证交付 |
| Task | `#[task]`、`TaskService`、Now/At/After/Cron | 唯一后台工作模型，三种 mode 与四种 trigger |
| Result dispatch | `#[dispatch] async fn` | 在可执行进程完成函数并返回 typed result |
| Event | `#[event]`、`emit()`、`#[on(T)]` | 每个活进程的订阅者各尝试执行一次 |
| Resident | `#[resident]`、`ResidentRef::call/call_until/notify/stop` | 每个实体全局至多单 owner，调用严格串行，激活从业务存储重建 |
| Livecell | `LivecellPlugin`、`LiveComponent`、`page` | 声明式服务端 UI 与 admin 面板骨架，集群下 Pinned 归址透明代理与 store 快照重挂恢复 |
| 连接通知 | `push(uid, event)`、`broadcast(topic, event)` | 定位连接所在进程后写入客户端 queue |

Task、result dispatch、Event 和客户端通知具有不同生命周期。默认 assembly 为 Normal、Map、MapReduce 的 Now、At、After、Cron 提供持久接纳、重试与故障恢复。Cron 计划与游标持久保存，图任务保留 mapper 完成态和有序子结果。数据源由 `tasks.storage` 配置，或通过 `App::task_store` 注入，不随进程数量切换。共享同一数据库与 namespace 的实例自动分担工作，见 [Task 存储协议](capabilities/task/STORAGE.md)。业务副作用仍以业务键保证幂等。

所有同步投递都是有界试探。容量、关闭、路由和尺寸问题通过 `Reject::Busy`、`Closed`、`PeerDead`、`NoRoute`、`TooLarge` 返回，不用无界 queue 隐藏压力。固定预算与 release 门禁见 [`docs/BENCH.md`](docs/BENCH.md)。

## Framework kernel 与插件

`App::new()` 通过 facade 私有 assembly 自动组装 Presence、Event、唯一的 Task capability、runtime view、Mailbox 和 Transport。配置只控制公开连接、Task execution 与 Task scheduling capability，不改变 plugin identity；所有已链接的 Task、Event inventory 和 builder 声明仍在每个执行面统一校验。HTTP、WebSocket、业务 TCP 和业务 UDP 由 Transport plugin 持有。

Fabric 是 plugin 系统下方的执行底座，不是 plugin。`FabricKernel` 在 plugin lifecycle 前启动，向框架内建组件提供 bounded mailbox、成员、session、路由和 backpressure，并在全部 plugin 停止后才关闭。Fabric 没有 plugin identity，不进入依赖图，也不出现在 `Running::plugin_statuses()`。

业务扩展可以实现 `kxed::plugin::Plugin`，通过 `App::plugin(...)` 注册。不使用 facade 的应用可以直接依赖 `kxed-core`，实现同一个 Plugin contract 并建立自己的组合根。`kxed-core` 同时拥有 handler 合同：plugin 用 `http_transform` 加 `merge_main` 挂 HTTP 路由，handler 取 `AppCtx` 返回 `AppErr`；用 framework state 里的 `WsRoutes` 注册签名为 `Fn(Ws)` 的 WebSocket handler。依赖图支持 concrete plugin dependency 和 typed capability dependency；生命周期固定为：

```text
dependencies -> build -> start -> ready -> admission
                                             |
shutdown <- reverse shutdown <- reverse drain <- reverse begin_drain
```

`build` 只做同步校验和 state 提供，`start` 获取资源并注册 managed task，`ready` 完成真实探测。失败会逆序 rollback。

退出是两轮独立的逆拓扑遍历：`begin_drain` 只停止接纳新工作，已接纳的工作继续；整轮返回之后才执行第一个 `drain`，`drain` 才关闭 task scope、等待在途工作、abort 并 join 超时 task；最后一轮 `shutdown` 释放资源。一个 plugin 失败不会跳过其他 plugin。两轮共享同一个 shutdown deadline，需要子预算的 cleanup 从 `PluginDrain::total_budget()` 与 `slice(fraction, floor)` 派生。typed state 属于当前 App，以 `Arc<T>` 共享，不使用 global registry。

## 官方插件

官方插件复用成熟 library，并由同一 Config Repository、dependency graph、health、readiness 和 shutdown 管理。每个 `kxed-plugin-*` 都能直接依赖和独立组合；`kxed` feature 与 `kxed::plugins` 只是便利 re-export。外部连接仍由应用显式注册对应 plugin 后创建。

| Feature | Facade module | Plugin | 能力 |
|---|---|---|---|
| `security` | `kxed::plugins::security` | `SecurityPlugin` | body limit、timeout、CORS、安全 header、有界 rate limit、敏感 header 标记 |
| `session-memory` | `kxed::plugins::session` | `SessionPlugin::new()` | Tower Sessions memory store、cookie expiry、signed/private cookie |
| `session-redis` | `kxed::plugins::session` | `SessionPlugin::redis()` | 复用 Redis plugin 的 pool 作为 session store |
| `auth` | `kxed::plugins::auth` | `AuthPlugin` | JWT Bearer identity 和有界 Argon2 password verification |
| `authz` | `kxed::plugins::authz` | `AuthorizationPlugin` | Casbin cached domain RBAC、deny override、default deny |
| `cache` | `kxed::plugins::cache` | `CachePlugin` | Moka 有界本地 cache，key/value 使用共享 allocation |
| `redis*` | `kxed::plugins::redis` | `RedisPlugin` | Fred pool、timeout、reconnect、TLS/Sentinel/replica feature |
| `seaorm-*` | `kxed::plugins::seaorm` | `SeaOrmPlugin` | SeaORM pool、startup/health probe、graceful close |
| `livecell` | `kxed::plugins::livecell` | `LivecellPlugin` | SDUI 组件 runtime、实时 morph、Pinned 归址透明代理与重挂恢复 |
| `livecell-sdui` | `kxed::plugins::livecell::sdui` | 同上 | 基础组件：字段与编辑器、校验、提交面、布局、动作、表格、详情、仪表盘、通知、面板与导航、账户表单、主题槽位 |
| `livecell-fly` | `kxed::plugins::livecell::fly` | 同上 | 独立应用层 crate `kxed-livecell-fly`：Resource service 契约、列表、新建、编辑与详情页面 |
| `livecell-fly-seaorm` | `kxed::plugins::livecell::fly::seaorm` | 同上 | 可选 SeaORM CRUD、可信租户条件、字段白名单与复合主键；驱动由 `seaorm-*` 选择 |

`kxed` 的全部 feature 就是下面这些，默认一个都不开：

- 插件选入：`security`、`session-memory`、`session-redis`、`auth`、`authz`、`cache`、`redis`、`seaorm-postgres`、`seaorm-mysql`、`seaorm-sqlite`、`livecell`、`livecell-sdui`、`livecell-fly`、`livecell-fly-seaorm`；
- Redis 传输与拓扑附加项，各自隐含 `redis`：`redis-rustls`、`redis-rustls-ring`、`redis-sentinel`、`redis-replicas`、`redis-unix-sockets`；
- 测试：`testing` 打开 `kxed::testing::PluginHarness`，只在 `[dev-dependencies]` 里选入。

`authz` 隐含 `auth`，`session-redis` 隐含 `redis`，`livecell-sdui` 隐含 `livecell`。已经选入 `livecell` 时，`security` 与 `authz` 各自再打开 `kxed-plugin-livecell` 的同名 feature，把 Livecell 的 CSP 与 body limit 交叉校验、navigate 路径裁决接到这两个官方插件上；没选 `livecell` 时它们不引入任何额外依赖。

HTTP plugin 按固定阶段组合一次：`Security -> Session -> Authentication -> Authorization -> ApplicationHooks`。注册冲突在启动期失败，不在每个请求上查 plugin registry。`RequestContext` 以共享 state 携带 request id、deadline、cancellation 和一次性设置的 `Identity`。当前认证面是 JWT 与 password verification，当前授权面是 Casbin domain RBAC；文档不宣称 CSRF 或 OIDC 流程。

Security 默认忽略来源 header，并让整个进程的 public graph 共用一个 rate key。只有可信入口先重写来源地址时才启用 `forwarded_headers`，相关 header 合计最多 2048 bytes。Cache 同时约束 weighted bytes 与 entry 数，Redis 和 SeaORM URL 最多 8192 bytes；完整 typed key 和组合上限见各 plugin README。

完整官方插件应用见 [`examples/plugin-stack`](examples/plugin-stack/README.md)。

## 统一配置

`ConfigLoader` 基于 `config-rs` 与 `dotenvy` 组装不可变 `ConfigRepository`。`ConfigSection` 为框架、官方插件和业务插件提供 typed namespace、默认值和启动期校验，解析后的 section 按类型缓存。密码、token、URL 和 cookie key 使用 `SecretString` 等 `secrecy` 类型。

从低到高的覆盖优先级固定为：

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> process KXED__* environment
-> ConfigLoader::with_override
```

默认环境是 `local`，`KXED_ENV` 选择环境目录，`KXED_CONFIG_DIR` 选择配置目录；应用也可通过 builder 显式设置 `root`、`config_dir` 和 `environment`。文件路径形成 namespace，例如 `config/server.toml` 是 `server`，`config/plugins/mail.toml` 是 `plugins.mail`。环境变量使用双下划线映射层级，例如：

| Config key | Environment key | 默认值 |
|---|---|---|
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` |
| `server.http.max_in_flight` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT` | `4096`，范围 1..=65536 |
| `server.websocket.bind` | `KXED__SERVER__WEBSOCKET__BIND` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443` |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444` |
| `server.udp.idle_timeout` | `KXED__SERVER__UDP__IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h` |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空，配置时独立运维端口提供 `/healthz`、`/readyz` 和 `/metrics` |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 1..=4096 |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | `127.0.0.1:7900` |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `127.0.0.1:7901` |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `1`；`seeds` 为空时必须为 `1`，`seeds` 非空时必须 `>= 2` |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空；给出时要求 `quorum` 是它的严格多数派 |
| `fabric.detector.phi_threshold` | `KXED__FABRIC__DETECTOR__PHI_THRESHOLD` | `8.0`，范围大于 0 且不超过 `64.0` |
| `fabric.detector.gossip_interval_ms` | `KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL_MS` | `500`，范围 50..=5000 |
| `fabric.detector.dead_node_grace_secs` | `KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE_SECS` | `3600`，范围 60..=86400 |
| `fabric.session.retire_deadline_ms` | `KXED__FABRIC__SESSION__RETIRE_DEADLINE_MS` | `3000`，范围 100..=60000 |
| `fabric.psk` | `KXED__FABRIC__PSK` | 空，至少 8 字符，为 TCP 7900 握手加连接绑定 MAC 质询、为 UDP 7901 的 gossip kv 加 keyed MAC |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` |
| `residents.call_retry.attempts` | `KXED__RESIDENTS__CALL_RETRY__ATTEMPTS` | `3`，范围 1..=16；只重试 `Unavailable` 与 `Busy` |
| `residents.placement.claim_concurrency` | `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY` | `4`，范围 1..=64 |
| `cache.allow_process_local_in_cluster` | `KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER` | `false`；N>1 下不承认进程内 cache 时发出降级信号 |
| `session.allow_process_local_in_cluster` | `KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER` | `false`；N>1 下不承认进程内 session store 时发出降级信号 |

旧的扁平环境变量和职责枚举入口会被明确拒绝，避免同一配置被两套规则解释。非法、非 UTF-8 或未知 typed field 在启动期 fail closed。

## N=1、N>1 与部署 preset

零配置全部 listener 绑定 loopback，seeds 为空，可以直接作为 N=1 backend。N>1 只需为相同 binary 配置可信私网 bind、advertise 和 seeds。业务代码不出现节点身份或选主。Livecell 这类有状态 page 应用是 N>1 的例外，但例外形式是透明代理而不是 LB 亲和：page token 编码 owner 的 pinned tag，接入节点自动把消息代理给 owner，owner 退出后浏览器带 store 快照重挂，不需要 sticky session，见 [`docs/LIVECELL.md`](docs/LIVECELL.md) 第 8 节。

运行组件由三个 typed config switch 派生为框架内部 process capabilities：

| 部署 preset | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
|---|---:|---:|---:|
| `app` | `true` | `true` | `true` |
| `public` | `true` | `false` | `false` |
| `background` | `false` | `true` | `true` |

这些名称只描述部署 workload，不是 public enum、环境变量枚举、业务 API 或另一种 runtime。`background` 关闭公开连接，它的 HTTP listener 只提供 `/healthz`、`/readyz` 和 `/metrics`。配置 `server.management.bind` 时这三个 endpoint 在该 listener 与运维端口上同时提供；只有 `server.public.enabled = true` 时它们才从业务端口移除，物理隔离到运维端口。`public` 与 `background` 仍运行相同 image、inventory、Event plugin 和 Fabric substrate。execution 与 scheduling 独立开关。声明了 `#[resident]` 的应用不能用 `public` preset：`residents.hosting.enabled = true` 要求 `tasks.execution.enabled = true`，两者矛盾时进程启动失败，需要显式把 `residents.hosting.enabled` 设为 `false` 才能让该进程只做调用方。

Fabric TCP `7900` 和 gossip UDP `7901` 支持通过 `fabric.psk` 启用对称预共享密钥：TCP 握手取得连接绑定的双向 MAC 质询，gossip 的每个被解析 kv 带 keyed MAC，握手后的数据帧不加密也无完整性保护。因此 PSK 是端点准入而不是通道安全，集群端口无论是否配置 PSK 都必须限制在同一应用的可信私网，边界与轮换流程见 [`SECURITY.md`](SECURITY.md)。产品最多支持 32 个活进程；超过上限只让放置面 fail closed（Resident 与显式内存 Cron 返回 `Unavailable`），HTTP、WebSocket、业务 TCP、业务 UDP 与本机 Task 继续服务，`/readyz` 不因此返回 503，超限由 `kxed_fabric_over_capacity` 告警。

Resident 与显式内存 Cron 的单 owner 放置要求参与进程看到同一份成员视图：每个进程发布自己的视图指纹，只有与本机指纹一致的成员数达到 `fabric.placement.quorum` 时才放置。N 进程部署把 quorum 设为 `N/2 + 1`，两进程部署设为 `2` 且没有容错；未达 quorum 的进程拒绝新的实体激活与内存 Cron occurrence。默认持久 Cron 在共享存储中协调，数据库可用时不受 Fabric 放置 quorum 影响。详见 [`docs/RESIDENT.md`](docs/RESIDENT.md) 与 [Task 存储协议](capabilities/task/STORAGE.md)。

## 生命周期和运维

框架保留三个 HTTP endpoint 的全部 method 和 fallback：

- `GET /healthz`：进程存活；
- `GET /readyz`：plugin、listener 和 Fabric 状态可接纳流量；发布 `resident_hosting` 的进程在放置面连续 degraded 超过 30 秒后返回 503；
- `GET /metrics`：Prometheus text exposition。

`Running::shutdown().await` 与 `App::run()` 的 signal 路径先置 draining 让外部 admission 与 readiness 转假，再逆序跑完 `begin_drain`、`drain` 与 `shutdown` 三轮，最后给 Fabric 独立的退出窗口。Fabric 的 `accepting` 在前两轮保持真，直到 `shutdown` 轮才关闭，已接纳的 Resident 调用、Event emit 与本机 Task 因此能在收尾前完成。Plugin 总 deadline 为 12 秒，Fabric final shutdown 为 3 秒，部署终止窗口为 20 秒，为 signal、调度和收尾保留 5 秒余量；Task graph 在同一个 12 秒绝对窗口内 drain，Presence 的 drain 与 shutdown 各取 `min(剩余预算, 1 秒)`，单条 WS/TCP 普通 FIFO drain 最多 1 秒且不越过全局 deadline。Tokio runtime 外的隐式 Drop 只能 emergency stop，服务和测试应显式等待退出。

框架持有的 async task 在 deadline 后会 abort 并 join。已经开始执行的同步 blocking closure 无法被 Rust 安全终止，超时后由进程级有界 worker 继续持有直至返回，可能晚于 App 或 Fabric 完成退出；plugin 不得把无限阻塞操作放入该边界。

核心指标包含 runtime、plugin readiness、Fabric、Task、Cron、Presence、Event、topic、连接与 UDP 的固定 series。日志记录稳定 lifecycle、peer、kind、protocol 和错误类别，不记录 payload、body、uid 原值或 panic message。完整指标、告警和退出合同见 [`docs/SPEC.md`](docs/SPEC.md) 与 [`deploy/observability`](deploy/observability/README.md)。

## Examples

- [`examples/hello`](examples/hello/README.md)：最小 HTTP backend；
- [`examples/full-backend`](examples/full-backend/README.md)：HTTP、WebSocket、TCP、UDP、即时和延时 Task、MapReduce、Cron、Event、push、broadcast、带 `tick` 与放置亲和的 `#[resident]` 游戏房间实体，及 Security、Session、Cache、SeaORM、可选 Redis；
- [`examples/custom-tcp-framer`](examples/custom-tcp-framer/README.md)：newline-delimited 自定义业务 TCP framing；
- [`examples/plugin-lifecycle`](examples/plugin-lifecycle/README.md)：custom Plugin、typed state、managed service/work task 和测试 harness；
- [`examples/plugin-stack`](examples/plugin-stack/README.md)：使用 `kxed` App 并直接依赖官方 security、session、auth、authz、cache、Redis 和 SeaORM packages，可在同一 binary 中选择本机或外部资源；
- [`examples/livecell-foundation`](examples/livecell-foundation/README.md)：官方 Livecell 底座单进程示例，覆盖字段、声明式校验与提交面、morph、navigate、notify、upload、realtime、带筛选面板与汇总行的表格列表页，以及 Infolist 详情加 Widget 仪表盘页；
- [`examples/livecell-custom-field`](examples/livecell-custom-field/README.md)：在 example crate 内定义框架不存在的字段类型与主题槽位，证明 SDUI 扩展点不需要改框架源码；
- [`examples/livecell-cluster`](examples/livecell-cluster/README.md)：Livecell 在 N>1 下的 Pinned 归址、跨节点代理、三段式共享存储上传与 store 快照重挂，是 `cargo xtask livecell-cluster-smoke` 的被测应用。

## 部署

- [`deploy/compose`](deploy/compose/README.md)：Docker Compose 的 N=1、NGINX、stock Caddy、public/background 拆分和 PostgreSQL/Redis full stack；
- [`deploy/ec2`](deploy/ec2/README.md)：systemd、binary SHA-256、NGINX、stock Caddy、VPC Fabric 和 N=1 退出路径；
- [`deploy/k8s`](deploy/k8s/README.md)：app/split、Gateway API、Ingress 加 L4 Service、不可变 digest 和两阶段 N=1 rollback；
- [`deploy/observability`](deploy/observability/README.md)：私网 scrape、Prometheus rules 和处置合同。

所有拓扑运行相同 full-backend image。公开入口不路由 `/metrics`。生产 image 必须固定 registry `@sha256:` digest；Fabric 端口不进入公网 load balancer。

## 验证和性能门禁

仓库验证由 Rust `xtask`、Cargo tests 和 shell deployment smoke 驱动，不用 Python 或 Ruby 读取源码文本来冒充行为测试。

```bash
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
CARGO_TARGET_DIR=target/all-features cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
CARGO_TARGET_DIR=target/all-features cargo test --locked --workspace --all-targets --all-features
CARGO_TARGET_DIR=target/all-features RUSTDOCFLAGS='-D warnings' cargo doc --locked --workspace --all-features --no-deps
cargo check --locked -p kxed-example-hello -p kxed-example-full-backend -p kxed-example-custom-tcp-framer -p kxed-example-plugin-lifecycle -p kxed-example-livecell-cluster -p kxed-example-livecell-custom-field -p kxed-example-livecell-foundation
cargo test --locked -p kxed-example-plugin-stack
cargo xtask default-process-smoke
cargo xtask livecell-cluster-smoke
cargo xtask task-cluster-smoke
cargo xtask package
cd plugins/livecell/engine && vp check && vp test && vp run bundle && git diff --exit-code assets/
deploy/compose/validate.sh
tests/deploy/static.sh
```

release 性能与多进程门禁：

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
./target/release/kxed-resident-orchestrator
```

`benchmark/` 直接链接当前产品代码，属于根 workspace 并使用根 `Cargo.lock`。固定预算、阈值、命令和当前证据只以 [`docs/BENCH.md`](docs/BENCH.md) 为准；没有当前 revision 的 release 原始输出时，性能状态是 `UNKNOWN`。

## 产品文档

- [`docs/GUIDE.md`](docs/GUIDE.md)：从空目录到一个跑得起来的进程，逐节加上 HTTP 路由、WebSocket、后台任务、Cron 和有状态实体；
- [`docs/SPEC.md`](docs/SPEC.md)：产品行为和完成面；
- [`docs/DESIGN.md`](docs/DESIGN.md)：内核、插件、协议、性能和部署设计；
- [`docs/MODEL.md`](docs/MODEL.md)：开发者心智模型；
- [`docs/PLUGIN.md`](docs/PLUGIN.md)：写第三方 plugin 的依赖、配置、lifecycle、路由注册与发布指南；
- [`docs/LIVECELL-COMPONENT.md`](docs/LIVECELL-COMPONENT.md)：写自有 SDUI 字段、布局、entry、列、widget、主题槽位、样式与 browser 插件的指南；
- [`docs/BENCH.md`](docs/BENCH.md)：容量预算、性能门槛和证据；
- [`docs/LAYOUT.md`](docs/LAYOUT.md)：仓库所有权和依赖方向；
- [`docs/RESIDENT.md`](docs/RESIDENT.md)：有状态实体的放置、quorum、接管门控和容错边界；
- [`docs/LIVECELL.md`](docs/LIVECELL.md)：Server-Driven UI framework 的所有权、资产交付、Panel 与 Resource 契约、wire protocol、容量和多进程边界；
- [`docs/FABRIC-TRANSPORT.md`](docs/FABRIC-TRANSPORT.md)：Fabric 传输边界和验证；
- [`docs/REFERENCES.md`](docs/REFERENCES.md)：设计取舍引用的外部系统与论文。
