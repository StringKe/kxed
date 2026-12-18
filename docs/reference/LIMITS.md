# 容量与限制

按资源查上限及耗尽时的行为。可调整的值见[配置键](CONFIGURATION.md#配置键)，复现过载用[容量测试](../../benchmark/docs/BENCH.md#21-有界资源)。

## 1. 有界资源

### 1.1 Fabric 与跨节点会话

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| Fabric 单帧载荷 | 64KiB | 同步返回 `TooLarge`；`crates/runtime/src/fabric/types/mod.rs` |
| 本机 Fabric 收件箱 | 4096 条，总计 16MiB | 满载返回 `Busy`；`crates/runtime/src/fabric/handle/lifecycle/mod.rs`、`crates/runtime/src/fabric/types/mod.rs` |
| 每条节点会话入站/出站队列 | 各 256 条，各 8MiB | 触发信用流控或返回 `Busy`；`crates/runtime/src/fabric/types/mod.rs` |
| 对端初始发送信用 | 256 条（1 条专供放置探针） | 业务流量最多使用 255 条信用；`crates/runtime/src/fabric/types/mod.rs` |
| `ask` 与 `ack` 等待槽 | 各 1024 个 | 槽满返回 `Overloaded` 或 `Busy`；`crates/runtime/src/fabric/types/mod.rs` |
| 远端 `ask` 登记表与取消队列 | 登记表 1024 个，取消队列有界 | 满额拒绝新的远端 `ask`；`crates/runtime/src/fabric/session/remote_cancel.rs`、`crates/runtime/src/fabric/session/mod.rs` |
| 应答（Reply）队列 | 每条会话 256 条（上限约 16.5MiB） | 每槽预留 67630 字节，与信用窗口一一对应；`crates/runtime/src/fabric/types/mod.rs`、`crates/runtime/src/fabric/session/core.rs` |
| 集群活跃节点数上限 | 32 个活实例 | 超出时仅放置面降级（`over_limit`），HTTP/WS 连接、本机任务与已收敛节点的 `/readyz` 正常服务（见 `benchmark/docs/BENCH.md` O7）；`crates/runtime/src/fabric/types/mod.rs`、`crates/runtime/src/fabric/handle/mesh/members.rs` |

### 1.2 HTTP、长连接与网络传输

收到 413 时看当前入口允许的单个请求体大小。收到 408 时看读取时间。收到 503 `http_request_body_budget_exhausted` 时看进程中同时读取的请求体总量。可以先降低并行上传数，再按可用内存评估是否提高总预算。

[独立 HTTP 监听](HTTP.md#独立-http-监听)可以单独放宽请求体大小。`server.http.max_in_flight_body_bytes` 缺省取以下各项中的最大值。

- 64 MiB
- `server.http.max_body_bytes`
- 所有已配置的 `server.http.listeners.<name>.max_body_bytes`
- `server.http.grpc.max_message_bytes`

仅在代码中给独立监听设置的上限不参与缺省值计算。如果任一入口的单次上限超过总预算，应用启动失败。可显式提高总预算，或降低该入口上限。

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| WebSocket 与业务 TCP 连接槽 | 默认 4096 个（`server.connections.max`） | WS 升级回 503，TCP 直接关闭连接；`crates/kxed/src/server/admission.rs` |
| SSE 与流式 gRPC 长响应 | 共用 `server.connections.max` 与 `max_per_source` | 单客户端超额时 SSE 回 429 `source_busy`，流式 gRPC 回 `RESOURCE_EXHAUSTED`；`crates/kxed/src/protocol/http/long_response.rs` |
| HTTP 底层连接与探针槽 | 业务与独立 WS 各 `2 × max_in_flight`（默认 8192）；运维端口 128 | 业务端口兼供探针时额外预留 16 槽；运维端口并发上限 64（48 给抓取/状态查询，16 给探针）；HTTP/1 请求头超 16KiB 回 431；`crates/kxed/src/server/http_connections.rs` |
| `/stat` 与 `stat --cluster` | 共用 48 槽抓取通道，单节点响应 1MiB | 集群状态汇总并发为 1、单节点超时 2s、成员快照缓存 1s，集群总响应上限 `MAX_NODES × 1MiB`；`crates/kxed/src/app/cli/stat/cluster.rs`、`crates/kxed/src/assembly/node_stat.rs` |
| HTTP 在途请求体内存总预算 | 主端口和独立监听共享，计算方法见上文 | 每个请求按已读字节向上取整到 1 KiB，占用到处理函数结束。余量不足直接返回 503。流式 gRPC 单独限流。见 [读取与计量](../../crates/kxed/src/protocol/http/deadline.rs) |
| `ctx.after_response` 回调 | 单次请求最多 16 个 | 注册第 17 个回 500 `http_after_response_exceeded`；按序串行执行并受停机排空窗口约束；`crates/core/src/handler/context/after_response.rs` |
| JSON 列表分页参数 | `per_page` 与 `limit` 最大 100，游标最长 2048B | 越界回 400 `invalid_page`；`crates/core/src/handler/pagination/mod.rs` |
| [列表 Procedure](PROCEDURE.md#列表查询与远程选项) | 每页最多 100 条，排序和高级筛选各至多 16 项，单个候选数组最多 100 项 | 搜索词按字符计，最多 256 个。输入校验后还须按业务规格检查字段和操作符 |
| 业务 TCP 与 UDP 入站 | TCP 解码后最多 64 KiB，UDP 数据报最多 65,507 字节 | TCP 帧长还要预留协议头。UDP 并发满会丢包。见[入站监听](../../crates/kxed/src/protocol/README.md#注册具名监听) |
| 主动连接上游 | TCP 每会话默认 64 个等待名额，UDP 每客户端默认 1024 个 | 名额满时等待。响应超时不含排队时间。见 [TCP 提交结果](../../crates/kxed/src/protocol/README.md#如何处理提交结果)和 [UDP 重发](../../crates/kxed/src/protocol/README.md#出站-udp-请求) |
| 单条 WS / 业务 TCP 出站队列 | 256 项，驻留内存 1MiB | 写满返回 `Busy`；`crates/runtime/src/presence/types.rs`、`crates/kxed/src/outbound/mod.rs` |
| UDP 在线绑定与出站队列 | 绑定上限 4096（空闲默认 30s，最大 1h）；出站队列 256 项 | 直接回包与每个绑定各享 1MiB 内存预算；`crates/kxed/src/server/udp/bindings.rs`、`crates/kxed/src/outbound/datagram.rs` |
| 全进程长连接出站总内存 | 64MiB | WS、业务 TCP 与 UDP 共享进程级出站字节配额；`crates/kxed/src/outbound/mod.rs` |

### 1.3 对象存储与出站 HTTP

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| 对象存储分片上传缓冲 | 单次上传峰值约 40MiB；全进程默认 256MiB | `object_store.write_buffer_bytes`（1MiB..=4GiB）等不到额度回 503 `object_store_busy`；`crates/plugins/src/object_store/store/budget.rs` |
| 对象存储流式下载缓冲 | 单响应最多驻留 2 段（每段 8MiB）；全进程默认 256MiB | `object_store.read_buffer_bytes`（1MiB..=4GiB）首段拿不到额度回 503 `object_store_busy`；`crates/plugins/src/object_store/store/download.rs` |
| 出站 HTTP 客户端回包 | 单包上限 16MiB；并发默认 128；在途总字节默认 256MiB | 单包超限回 `TooLarge`；`http_client.max_in_flight` 最大 65536，等不到内存额度回 `Timeout`，单次请求最大超时 300s；`crates/plugins/src/http_client/client/response.rs` |

补充说明：小于 8MiB 的文件通过 `FilePart::store` 上传时直接走单次 PUT，不占用分片上传缓冲池；慢速上传最长占用额度至 `server.http.body_timeout`（安全加固见 [SECURITY](../../SECURITY.md)）。大文件改发预签名直链下载时不占本进程内存。

### 1.4 Presence、Topic、Event 与流式 Procedure

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| 全集群在线用户路由表 | 262144 条，且用户 ID 总字节上限 64MiB | 满额拒绝新连接绑定用户 ID；`crates/runtime/src/fabric/session/presence/mod.rs` |
| 单实例持有在线用户路由 | 默认 8192，范围 `1..=262144` | `presence.max_owner_routes`（集群一致键），同时限制单节点路由快照大小；`crates/runtime/src/presence/config.rs` |
| Topic 房间订阅关系 | 单连接最多 256 个；单实例 `server.connections.max × 16`（默认 65536），键总长 16MiB | 超限返回 `Reject::Busy`；`crates/kxed/src/topic/mod.rs` |
| 跨节点查询 Topic 在线成员 | 全进程跨节点并发查询最多 64 个 | 占 Fabric `ask` 槽位的 1/16，剩余名额不足 `min(对端节点数, 8)` 时立即回 503 `Busy`；`crates/runtime/src/presence/runtime/members.rs` |
| Presence 房间成员实时跟踪 | 单实例 16384 条 `(topic, 连接)`，单条元数据上限 512B | 单次最多读 1024 名成员；变更队列上限 16384 条，溢出时丢弃积压并全量重同步对应 topic（见 [成员跟踪](../../crates/runtime/docs/PRESENCE-GUIDE.md#成员跟踪)）；`crates/runtime/src/presence/tracking.rs` |
| Event 内存订阅者队列 | 每个订阅函数 256 项且 1MiB；全进程总计 64MiB | 队列满时丢弃事件并累加 `kxed_event_drop_total`；`crates/runtime/src/event/fanout/mod.rs` |
| 流式 Procedure 与权限复查 | 流缓冲 16 项（`STREAM_BUFFER`），Livecell 页收件箱 32 项 | 缓冲满时生产端背压等待。同一会话多条流合并为每秒最多 1 次认证库查询。每 15 秒复查角色权限与 `Policy`，仅同一应用、身份、Procedure 和记录的流共享复查。已完成的结果最迟在下个复查点失效。[缓冲](../../crates/runtime/src/procedure/output.rs)与[复查](../../crates/runtime/src/procedure/recheck.rs) |
| 长连接登录态定期复查 | 带身份 `Socket`、SSE 与 Livecell 连接每秒最多复查 1 次 | 空闲连接按会话哈希错峰查询（N 个活跃会话约每秒 N 次查询）；原生 `Ws` 按业务调用频次与 [AUTH 撤销与活动](../../crates/plugins/docs/AUTH.md#撤销与活动) 复查；`crates/core/src/stream_guard/credential.rs` |

### 1.5 Task、Cron 与持久调度

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| 内存任务待执行队列与并发 | 队列默认 1024 项、64MiB；执行并发默认 64（`1..=4096`） | 超限拒绝提交；`tasks.ready.*`、`tasks.concurrency` |
| 内存延时任务队列 | 默认且最大 4096 项、128MiB；最远延时 365d | 入队等待 `tasks.admission_timeout` 默认 1s、最大 60s；`tasks.scheduled.*` |
| 父子任务图（Map / MapReduce） | 单根默认 1024 子项、32 并发、64MiB；全局 4096 子项、256MiB、重排窗 64 | 超限拒绝派生子任务；`tasks.map.*` |
| 任务总超时与单次尝试超时 | `execution_timeout` 与单次 attempt 超时上限各 24h | 绝对截止时刻（deadline）与相对 `execution_timeout` 二选一；`crates/runtime/src/task/options/mod.rs` |
| 内存任务结果保留 | 默认 4096 项、128MiB；保留期默认 5m、最大 24h | 提交时按结果上限预扣额度，执行结束后缩减为实际字节数；`tasks.results.*` |
| 持久化任务结果物理清理 | 最长约 `2 × tasks.results.ttl` | 逻辑过期后再留一倍宽限期返回 410 `Expired`，随后物理删除（磁盘容量按两倍 TTL 估算）；`crates/runtime/docs/STORAGE.md` |
| 内存定时任务（Cron） | 活跃计划 1024 个、在途触发 1024 次、去重窗每计划 8 条、单轮扫描与交接各 32 条 | 超限拒绝注册新计划或新触发；`tasks.cron.*` |
| 任务跨节点载荷与亲和键 | 载荷受 Fabric 64KiB 帧扣除信封头限制；亲和 `namespace` 与 `key` 各 256B | 输入上限至少留 1B、结果上限至少 64B；亲和键须为非空合法 UTF-8；`crates/runtime/src/task/host/routing.rs`、`crates/runtime/src/task/task_id/affinity.rs` |
| 持久事件（durable Event）与启动扫描 | 每个 `#[on(E, durable)]` 订阅者对应一条持久 Task | 事务内 `.within(&txn)` 同事务写入 `1 + (N + 1)` 条 SQL（见 [事务内接纳](../../crates/runtime/docs/STORAGE.md#事务内接纳)）；启动自检最多扫 16 页死信与 512 条在途任务；`crates/kxed/src/assembly/durable_event/` |
| 死信单次批量重放 | 每页最多 256 条（`MAX_DEAD_LETTER_PAGE`），单次调用耗时上界约 4 至 6 个 `control_timeout` | 单轮循环预算为 1 个 `tasks.control_timeout`，到时即停并返回游标 `next` 供续跑；`crates/runtime/src/task/service/dead/replay.rs` |
| 维护模式与队列暂停轮询 | 开启持久任务存储时每 `poll_interval`（默认 100ms）轮询一次；仅用业务库时每 1s 一次 | 请求处理层直接读内存快照，零数据库查询开销；`crates/runtime/src/task/service/control/rows.rs` |
| SQL 任务速率限制与进度查询 | 无待跑任务时零查询；有候选任务时每项限额最多 2 次读 | 唯一键随终态清理批次回收；`TaskHandle::progress()` 按子任务数走索引统计；`crates/runtime/src/task/storage/sql` |
| 任务与业务共用单个 SQLite 文件 | 业务池（默认 20）+ 健康探测 1 + 任务池（默认 4）争用单文件写锁 | 按 `busy_timeout`（默认 5s）排队等锁，高频提交任务会推高业务写入尾延迟（见 [S27](../../benchmark/docs/BENCH.md#39-性能面)），重度写入建议配独立 `tasks.storage.url`；`crates/runtime/src/task/storage/sql/driver/sqlite/mod.rs` |

使用外部数据库或 Redis 持久化后台任务时，总积压容量取决于外部存储空间，不受单实例 `ready.items` 限制（协议细节见 [Task 存储协议](../../crates/runtime/docs/STORAGE.md)，压测记录见 [BENCH 第 2.1 节](../../benchmark/docs/BENCH.md#21-有界资源) 与 [第 3.9 节](../../benchmark/docs/BENCH.md#39-性能面)）。

### 1.6 Resident 与插件执行池

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| 单节点活跃 Resident 实例数 | 默认 16384，最大 262144 | `residents.capacity.instances`，满额拒绝激活新实例；`crates/runtime/src/resident/settings/mod.rs` |
| Resident 归属变更巡检 | 每轮扫描 256 个槽位，整表复杂度 `O(n log n)` | 单轮快照上限等于 `instances`；`crates/runtime/src/resident/table/sweep.rs` |
| Resident 接管探测与调用重试 | 单实体并发探测默认 4（最大 64）；调用默认最多尝试 3 次，含首次和 2 次重试（总次数上限 16） | 重试退避默认 50ms 至 400ms；`crates/runtime/src/resident/placement/claim/mod.rs`、`crates/runtime/src/resident/settings/mod.rs` |
| 插件受管异步后台任务 | 每个插件最多同时运行 1024 个，任务名最长 256B | 满额同步拒绝派生；`crates/core/src/plugin/task_group/mod.rs` |
| 全进程受管同步阻塞线程池 | 1..=32 个工作线程，排队上限 1024 项 | `PluginTasks::spawn_blocking` 队列满时同步拒绝；`crates/core/src/plugin/task_group/blocking.rs` |
| 错误上报后台队列 | 1024 条，单独立线程串行发送 | 队列满时丢弃新错误事件并累加 `kxed_error_report_drop_total`；`crates/core/src/report/pipeline.rs` |

### 1.7 安全、会话、认证与缓存

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| 入站签名令牌与加密密文长度 | 签名 token 与签名 URL 各 16KiB；密文最长 65536 字符（明文 49119B） | 解密验签前直接拦截：超长签名回 403 `signature_invalid`，超长密文回 400 `decrypt_failed`；`crates/core/src/crypto/` |
| 安全插件请求体与限流桶 | 请求体最大 1GiB；代理转发头总长 2048B；内存限流桶 65536 个 | 请求体超限回 413，转发头超长或限流桶满回 503；`crates/plugins/src/security/config/mod.rs`、`crates/plugins/src/security/rate.rs` |
| 业务代码内 `RateLimiter` | 单实例最多注册 64 种配额，每种配额最多 65536 个计数键 | 键表满时对新键回 503 `rate_limit_unavailable`（每秒最多执行一次过期键清理）；`crates/plugins/src/security/rate_limiter/process.rs` |
| 通用认证防爆破限流 | `AuthRateLimiter` 占用 `RateLimiter` 的 3 种配额（每种最多 65536 键） | 按 IP、标识+IP、标识三维扣减对应配额，键表满回 503；`crates/plugins/src/auth/rate_limit.rs` |
| Session 存储容量与过期回收 | 单条会话上限 1MiB；内存模式已登录池与匿名池各最多 100 万条，总内存上限 256MiB | Redis 靠 `EXAT` 自动过期；SQL 每次新建会话顺带清理最多 64 条过期行（清理失败仅记 `kxed_session_sweep_failure_total`）；`crates/plugins/src/session` |
| Argon2id 密码哈希并发名额 | Auth 插件最多 32 并发（峰值约 512MiB）；Fly 默认按 CPU 核数（`1..=8`，默认上限约 152MiB） | 并发占满时不排队，立即返回暂不可用错误防内存耗尽；`crates/plugins/src/auth/config.rs`、`crates/livecell/src/fly/account/primitives.rs` |
| Cache 内存后端与本地互斥锁 | 内存缓存上限 `1GiB` 且 `1048576` 条；本地锁最多 65536 把 | 本地锁表满回 503 `cache_unavailable`，按最小堆自动淘汰过期锁；`crates/plugins/src/cache/config.rs`、`crates/plugins/src/cache/lock/local.rs` |
| 数据库与 Redis 连接池 | 连接串最长 8192B；单个连接池最大 256 连接；Redis 命令缓冲上限 1048576 | `./app db seed` 在命令进程单事务内执行，框架不限播种行数；`crates/plugins/src/redis/config.rs`、`crates/plugins/src/seaorm` |

### 1.8 Livecell、Fly、模板与通知

| 资源项 | 默认值或上限 | 超限行为与源码位置 |
|---|---:|---|
| Livecell 页面实例与回放缓冲 | 单实例最多 4096 页、单会话最多 32 页；每页字段存储 1MiB、命令回放 128 条 / 1MiB | 退役与重挂回放池各 4096 条 / 64MiB；单会话推送队列 128 条 / 16MiB（溢出推 `topic_lagged`）；WS 回推总通道 32MiB；`publish` 单条消息上限 32KiB；`crates/livecell/src/runtime` |
| Fly 成员页与用户页短期读缓存 | 每实例最多 4096 条，缓存复用窗口 1s | 满表按写入顺序淘汰，执行修改操作前强制查主库最新行；`crates/livecell/src/fly/account/resources/recent.rs` |
| Fly 仪表盘卡片并发加载 | 单页默认并发拉取 4 张卡片，单卡超时 5s，整页总超时 `min(10s, command_timeout / 2)` | 超时卡片局部展示错误与重试按钮，不拖垮整页；`crates/livecell/src/fly/dashboard/fetch.rs` |
| Fly 顶栏全局搜索、通知与菜单 | 搜索每组最多 5 条（8 并发）；通知每页 20 条（未读角标封顶 `99+`）；菜单鉴权 8 并发 | 搜索限时半个 `command_timeout`；通知与菜单鉴权各限时 `min(3s, command_timeout × 15%)`，超时回 503；`crates/livecell/src/fly/panel` |
| HTML 模板开发期热更新 | 后台线程每 250ms 扫描文件修改时间，仅重读变动文件 | 仅开发期 `templates.autoreload = true` 开启，渲染期间持锁串行；`crates/plugins/src/templates/fingerprint.rs` |
| 站内信与通知后台转发（Notify） | 单轮拉取最多 1000 行，收件人并发默认 8（最大 64），单条正文上限 16KiB | 收件人 ID 最长 289B，租约最大 1h，重试最多 1000 次，死信单次最多重放 10000 条，积压指标每 5s 最多采样 100000 行；`crates/plugins/src/notify` |

## 2. 生命周期预算

应用先排空并关闭插件，再关闭 Fabric。插件共享停机预算。为保证连接池关闭、租约归还等清理有机会执行，`shutdown` 可以延长窗口。配置进程管理器的强制退出时间时，给这些阶段留出余量。

| 停机阶段 | 时间预算 | 超时兜底行为 |
|---|---:|---|
| 插件共享窗口 | 默认 12s | 超时未结束的受管异步任务被取消。受管阻塞池取消尚未运行的排队项，已开始的同步计算需自行限制耗时 |
| 停止接纳（`begin_drain`） | 剩余预算的 25% 按已启动插件数均分 | 全部插件完成这一轮或超时后才进入 `drain` |
| 插件关闭（`shutdown`） | 进入本阶段时至少预留 `min(总预算, 3s)`，轮到每个插件时至少预留 `min(总预算, 500ms)` | 若原截止时间更晚，沿用原值。超时先发取消信号，宽限后仍未结束记录错误。见[生命周期实现](../../crates/core/src/plugin/lifecycle/cleanup/mod.rs) |
| Resident 停用屏障 | `min(call_timeout + deactivate_timeout + slice(0.1, 250ms), remaining())` | 到期记录警告并继续停机 |
| 在途任务与父子任务图（Map/MapReduce） | 单次最多 3s，受插件剩余时间和清理预留限制 | 超时后取消未完成的任务，释放持久租约。清理成功只记录警告 |
| Presence 在线表排空与关闭 | 各取 `min(剩余预算, 1s)` | 对端节点繁忙时最多等 1s，不占满 12s 总窗口 |
| 单条长连接发送队列排空 | 最多 1s（且不超过全局剩余期限） | 到期立即关闭底层连接并释放连接槽与出站内存配额 |
| Fabric 节点网络最终关闭 | 插件全部关闭后独立享有 3s | 超时直接返回退出；若无异步运行时则走同步紧急关停 |

`tasks.control_timeout`（默认 1s）限制单次控制操作的存储请求。滚动升级前可通过[管理端口](../../crates/runtime/docs/TASK.md#96-双-admission-gatedrain-和恢复)先停止领取任务和新批次。各阶段时间见[退出设计](../concepts/DESIGN.md#191-drain-阶段等待点)和 [SPEC 第 13 节](SPEC.md#13-生命周期)。

## 3. 平台边界

| 运行平台 | 官方保证范围 | 不保证或受限范围 |
|---|---|---|
| Linux（`x86_64`、`aarch64`） | 生产环境首选目标平台，全部部署模板、多进程组网门禁与内核级故障注入均在 Linux 上实测验收 | 无限制 |
| macOS 14 及以上 | 本地开发与测试支持平台 | 不作为生产部署目标 |
| Windows（`x86_64-pc-windows-msvc`） | 日常 CI 通过 `cargo xwin check` 保证核心库与官方插件代码编译零报错 | 未维护 Windows 真机服务端运行矩阵，运行期兼容问题按反馈修复 |

## 4. Fabric 加密成本

多节点通信时，Fabric TCP 连接在完成 Noise NNpsk0 握手后，全程使用 `ring` 库的原地 AES-256-GCM 加密传输（发送侧仅拷贝一次，接收侧原地解密拆帧），每条连接拥有独立会话密钥与前向保密能力：

| 跨节点通信场景 | 加解密开销特征 | 容量与架构建议 |
|---|---|---|
| 两节点一问一答（ask/reply） | 16KiB 消息往返需执行 4 次 AEAD 加解密；64B 小消息的加密耗时占比极小 | 在 1 vCPU 小规格机器上单核兼顾收发与加密时，16KiB 往返吞吐约为明文 TCP 的 0.47 倍 |
| 单节点向全集群广播 Event | 发布节点需为其余 `N - 1` 个对端各加密一次（多核机器上由各连接写协程并行分摊） | 16KiB 事件在 8 节点集群约为明文的 0.83 倍，10 节点约为 0.80 倍 |
| 传输 MB 级大文件或大报文 | CPU 加解密与网卡带宽消耗随字节数线性上涨 | 大体积数据请写入对象存储，Event 与 Task 消息体里只传对象路径或 ID |

同机对照实测依据（OrbStack Linux arm64 容器，对比加密前 `629ed117` 与加密后 `fc5a288c4`，2026-11-24）：

- 1 vCPU 单会话 16KiB 往返（并发窗口 32）：加密后 55,597 次/s（17.99 us）对比明文 117,991 次/s（8.48 us），比值 0.471，每次往返净增 9.51 us，与同核 `openssl speed -evp aes-256-gcm` 4 次 16KiB 理论耗时（10.0 us）吻合，证明框架层无额外内存拷贝损耗。
- 14 核本机 16KiB Event 全集群广播：N=8 中位数为 190,150 次/s（明文 229,503 次/s，比值 0.83）；N=10 为 213,737 次/s（明文 267,599 次/s，比值 0.80），平均每个对端分摊约 2.1 us。

多机参考环境下的各项绝对吞吐数字见 [当前性能结果](../maintainers/PERFORMANCE.md#32-进程内调用presence-与-event)。
