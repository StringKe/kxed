# 资源上限与生命周期预算

本文列出 kxed 进程持有的固定容量、内存与 deadline 预算，每行写上限、超限行为和实现来源，不写运行结果。`kxed-saturate` 按 [BENCH 第 2.1 节](BENCH.md#21-有界资源) 验证这些边界在超限负载下的稳定性；配置键与取值范围以 [配置参考](CONFIGURATION.md) 为准。

## 1. 有界资源

| 边界 | 固定预算 | 合同或实现来源 |
|---|---:|---|
| Fabric payload | 64KiB | `crates/fabric/src/types/mod.rs` |
| 本机 Fabric mailbox | 4096 条，payload 合计 16MiB | `crates/fabric/src/handle/lifecycle/mod.rs`、`crates/fabric/src/types/mod.rs` |
| 每 session 应用 inbound/outbound | 各 256 条，应用 frame 各 8MiB | `crates/fabric/src/types/mod.rs` |
| 每 peer 初始信用 | 256 条，其中 1 条只供放置探针 | `crates/fabric/src/types/mod.rs` |
| ask 和 ack 等待槽 | 各 1024 | `crates/fabric/src/types/mod.rs` |
| 每 Session remote Ask registry 与 cancel queue | registry 1024，control queue固定有界 | `crates/fabric/src/session/remote_cancel.rs`、`crates/fabric/src/session/mod.rs` |
| Reply queue | 每 session 256 条（等于信用窗口），每条预留 67630 字节，字节上界约 16.5MiB | `crates/fabric/src/types/mod.rs`、`crates/fabric/src/session/core.rs` |
| Fabric 成员上限 | 32 个进程；超限只让放置面 degraded，连接面与本机 Task 继续服务 | `crates/fabric/src/types/mod.rs`、`crates/fabric/src/handle/mesh/members.rs` |
| WS/TCP owned connection | 4096 个 | `crates/kxed/src/runtime/admission.rs` |
| HTTP listener 连接 | 业务端口与独立 WS 端口各 `2 × server.http.max_in_flight`（默认 8192）；业务端口同时提供探针时另加 16 条探针预留；运维端口 128，其请求容量 64 中 48 给 scrape、16 留给探针；每条 HTTP/1 连接读写缓冲 16 KiB，请求行加请求头超出时 431 | `crates/kxed/src/runtime/http_connections.rs`、`crates/kxed/src/runtime/admission.rs` |
| `/stat` 与 `stat --cluster` | 与 `/metrics` 共用 scrape 通道（上限 `HTTP_SCRAPE_CAPACITY`，即 48）；每个发起节点的集群收集并发 1，单成员期限 2s；成员侧对 `KIND_NODE_STAT` 的应答 1 秒内复用同一份已编码的快照，N 个节点同时发起收集时一个成员每秒至多做一次快照扫描，`?cluster=1` 与 `stat --cluster` 里远端成员的快照因此至多旧 1 秒；单节点响应体上限 1MiB，集群响应体上限 `MAX_NODES × 1MiB`；每次快照对 Resident 做一次 O(活跃实例) 的分片读锁扫描 | `crates/kxed/src/protocol/http/admission.rs`、`crates/kxed/src/app/cli/stat/cluster.rs`、`crates/kxed/src/app/cli/stat/remote.rs`、`crates/kxed/src/assembly/node_stat.rs` |
| 客户端带回的签名与密文 | 签名 token 与签名 URL（path 加 query）各 16KiB；`Crypto::decrypt*` 的密文 65536 字符（明文至多 49119 字节）。超出时在解码与 MAC、AES-GCM 运算之前拒绝：签名 403 `signature_invalid`，密文 400 `decrypt_failed`；`encrypt*` 拒绝产出超长密文 | `crates/core/src/crypto/signer.rs`、`crates/core/src/crypto/url.rs`、`crates/core/src/crypto/cipher.rs` |
| HTTP 在途请求体 | `server.http.max_in_flight_body_bytes`，默认 `max(64MiB, max_body_bytes, grpc.max_message_bytes)`；按 1KiB 粒度计已读入字节，持有到请求体与 handler future 释放，超出时 503；流式 gRPC 只受单条消息上限约束，不计入；计数是一个原子量，取用失败即拒绝，不排队 | `crates/kxed/src/protocol/http/body_budget.rs`、`crates/kxed/src/protocol/http/deadline.rs`、`crates/kxed/src/runtime/config/server/http.rs` |
| `FilePart::store` 与 `ObjectWriter` 上传内存 | 单次峰值约 40MiB：`WriteMultipart::wait_for_capacity(4)` 等在途少于 4 片后再放入一片，即至多 4 片在途加 8MiB 缓冲；`FilePart::store` 的单次 PUT 只占文件大小，只对小于 8MiB 的文件成立，直接用 `ObjectWriter` 写小文件同样占下面的准入额度；plugin 发布的 `ObjectStoreClient` 句柄上全部分片上传的缓冲与在途字节合计至多 256MiB（`object_store.write_buffer_bytes`，范围 1MiB 到 4GiB，代码里的 `ObjectStorePlugin::with_write_buffer_bytes` 覆盖它）；每个分片上传第一次 `write` 时一次取足额度，之后只归还、不追加：大小未知时取 min(40MiB, 整个额度)，即额度 ÷ 40MiB 个上传同时进行（缺省 6 个）；用 `writer_bounded` 或设了 `FileRule::max_bytes` 的 `FilePart::store` 取 min(max_bytes, 40MiB, 整个额度)，10MiB 上限的上传缺省同时进行 25 个。多出的在 `timeout` 内等不到额度时被拒，返回 503 `object_store_busy`；单个上传占的额度以整个额度为上限，独占时总能写完。慢速上传占住名额最长到 `server.http.body_timeout`，上传入口需认证并限流，见 [SECURITY](../SECURITY.md) | `plugins/object-store/src/store/budget.rs`、`plugins/object-store/src/store/transfer.rs`、`plugins/object-store/src/upload/mod.rs`、`crates/core/src/handler/multipart/file.rs` |
| `download` 与 `inline` 响应内存 | 单个响应至多驻留两段（正在写出的一段与预取的下一段），每段至多 8MiB；plugin 发布的 `ObjectStoreClient` 句柄上的全部读取合计至多 256MiB（`object_store.read_buffer_bytes`，范围 1MiB 到 4GiB，代码里的 `ObjectStorePlugin::with_read_buffer_bytes` 覆盖它），两段都占额度，额度不够时不预取；下载按一个完整段（剩余更少时按剩余）准入，拿不到时在发响应头之前返回 503 `object_store_busy`，首段读完后归还差额，后续段在 `timeout` 内等额度；下载数与普通请求共用 `server.http.max_in_flight`（默认 4096），没有按来源的名额；大文件改用签名 URL 时不经过本进程 | `plugins/object-store/src/store/budget.rs`、`plugins/object-store/src/store/transfer.rs`、`plugins/object-store/src/store/download.rs` |
| SSE 与流式 gRPC 长响应 | 与 WS/TCP 共用 `server.connections.max` 与按来源的 `max_per_source`，单来源至多持有 `max_per_source` 条 | `crates/kxed/src/protocol/http/long_response.rs`、`crates/kxed/src/runtime/admission.rs` |
| UDP Presence idle | 默认 30s，范围大于 0 且不超过 1h；binding 总数 4096 | `crates/kxed/src/runtime/config/mod.rs`、`crates/kxed/src/runtime/udp/bindings.rs` |
| 每条 WS/TCP 连接 outbound | 256 项，retained bytes 1MiB | `capabilities/presence/src/types.rs`、`crates/kxed/src/outbound/mod.rs` |
| UDP outbound | 全进程一条 256 项队列；direct reply 路径与每个地址绑定各有 retained bytes 1MiB | `capabilities/presence/src/types.rs`、`crates/kxed/src/outbound/datagram.rs` |
| 进程 outbound retained bytes | 64MiB | `crates/kxed/src/outbound/mod.rs` |
| Event subscriber | 256 项且 1MiB；进程合计 64MiB | `capabilities/event/src/fanout/mod.rs` |
| Task ready | 默认 1024 items、encoded payload 精确合计 64MiB；Normal concurrency 默认 64、范围 1..=4096 | `tasks.ready.*`、`tasks.concurrency` |
| Task 内存 scheduled | 默认 4096 items 且上限 4096、encoded payload 精确合计 128MiB；horizon 默认 30d 且上限 365d；admission timeout 默认 1s 且上限 60s | `tasks.scheduled.*`、`tasks.admission_timeout` |
| Task graph | 每 root child 默认 1024、per-root in-flight 默认 32、per-root bytes 64MiB；全 Runtime child 默认 4096、graph 合计 256MiB、reorder window 64 | `tasks.map.*` |
| Task 执行 deadline | 绝对 deadline 与 execution timeout 互斥；execution timeout 与单 attempt timeout 上限各 24h | `capabilities/task/src/options/mod.rs` |
| Task 内存 result ownership | 默认 4096 items、encoded result 精确合计 128MiB、TTL 默认 5m 且最大 24h；接纳先预留 result item 与声明的最大 result bytes，发布终态后缩减为实际 bytes | `tasks.results.*` |
| Task 持久终态记录 | 过了 `tasks.results.ttl` 后再留一个宽限期（等于 result_ttl）才物理删除，物理留存最长约 2×result_ttl；存储容量与 Redis 内存按这个上限估算 | `capabilities/task/STORAGE.md`、`capabilities/task/REDIS.md` |
| Task 内存 Cron schedule 和 occurrence | active schedule 1024、accepted occurrence 1024、每 schedule Seen 8、单轮 scan/transfer 各 32 | `tasks.cron.*` 与 public type maximum |
| Task 存储沿用 SQLite 业务库 | 每个进程对同一个 SQLite 文件至多 `database.max_connections`（默认 20）加 1 条健康探测连接，再加 `tasks.storage.max_connections`（默认 4）条 Task 连接；文件在 WAL 下同一时刻只有一个写者，Task 的 FIFO 写闸只给 Task 自己的写入排队，业务写入与 Task 写入互相等写锁；写入密集且不需要 `.within` 时用 `tasks.storage.url` 分到独立文件 | `crates/kxed/src/runtime/config/tasks/storage.rs`、`capabilities/task/src/storage/sql/group/mod.rs`、`capabilities/task/src/storage/sql/driver/sqlite/mod.rs` |
| Task 远端执行 payload | 输入至少 1 byte，上限为 `MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD`；结果至少 64 bytes，上限为 `MAX_REMOTE_ENCODED_BYTES - REPLY_ENVELOPE_OVERHEAD` | `capabilities/task/src/host/routing.rs`、`capabilities/task/src/registry/mod.rs` |
| durable Event 发布 | 每个 `#[on(E, durable)]` 订阅者一条持久 Task、一次存储提交；有 durable 订阅者时的 `ctx.emit(event)`（含 `.key(..)`）按订阅者依次提交，延迟约为订阅者数乘单次提交，前面已接纳、后面失败时返回 `PartiallyAdmitted`；`.within(&txn)` 另加一条提交后派发其余订阅者的记录，全部提交在调用方同一事务里，随该事务一次落盘；事务内的语句数：库身份查询 1 条（只在第一条记录前查一次），加上 N + 1 条记录各自的接纳语句。四个后端每条记录都是 1 条插入，撞上已有 id 或幂等键时才另加删除过期记录、再插入与读回（带幂等键再加 1 条置空）；带 `.key(..)` 时每条另加 1 条同键预读。所以 N 个 durable 订阅者、不带 `.key` 时四个后端都是 1 + (N + 1) 条。语句形状见 [Task 存储的事务内接纳](../capabilities/task/STORAGE.md#事务内接纳) | `crates/kxed/src/assembly/durable_event/emit.rs` |
| 死信重放 | 一次 `TaskService::requeue_dead_letters` 至多一次 `list_dead`、`limit`（≤256，`MAX_DEAD_LETTER_PAGE`）条重放（每条一次 `get` 加一次 `requeue_dead`，各受 `control_timeout` 约束）和超出预算的那一条；第一页（`after` 为 `None`）另加一次存储时钟读取，以及等存储时钟走过这一轮边界的等待，两者各以一个 `control_timeout` 为期限；重放部分的预算是一个 `tasks.control_timeout`，用完停在已处理的位置并返回 `next`，单次调用耗时上界约 4 个 `control_timeout`（第一页约 6 个），远小于 `server.http.handler_timeout` 的默认 30s；返回的 `replayed` 与 `failed` 合计不超过 `limit` 条 | `capabilities/task/src/service/dead/replay.rs` |
| Presence route | 262144 条且 uid bytes 64MiB | `crates/fabric/src/session/presence/mod.rs` |
| 单进程持有的 Presence canonical route | `presence.max_owner_routes`，默认 8192，范围 1..=262144；也是单 owner 快照 count 的接收上限与被顶替集合的上限，集群内必须一致 | `capabilities/presence/src/config.rs`、`capabilities/presence/src/runtime/state.rs` |
| Topic membership | 每连接 256；每进程 `server.connections.max × 16`，默认 4096 条连接时为 65536；key bytes 16MiB | `crates/kxed/src/topic/mod.rs`、`crates/kxed/src/runtime/boot.rs` |
| 集群级 topic 成员查询 | 全部在途查询发往对端的 ask 合计至多 64 个，占全进程 1024 个 ask 槽的 1/16，不挤占 Resident、Task 与 Livecell 转发；要问对端的查询以 `min(对端数, 64)` 个名额为并发窗口，剩余名额少于 `min(对端数, 8)` 时同步返回 `Busy`（503），要问对端的在途查询数因此也至多 64；没有对端的查询不占名额；本机部分每批在连接表锁内至多取 `limit + 1` 个连接，攒够即停 | `capabilities/presence/src/members.rs`、`capabilities/presence/src/runtime/members.rs`、`crates/kxed/src/topic/members.rs` |
| Presence 成员跟踪 | 每进程 16384 个 (topic, 连接) 条目，元数据 512B，每个进程持有全集群副本；`presence_state` 一帧至多 1024 个成员；一次操作在每个 topic 至多一帧 `presence_diff`，超过 64KiB 时切帧；还没交给宿主的变化至多 16384 条，超过时丢弃积压、涉及的 topic 改发全量，投递由一个专用任务串行执行，调用方只入队；收不下 diff 的连接与合计超过 256KiB 的 diff 改发一帧全量，全量入队失败的连接各至多一个等预算的任务，按 topic 依次补发，每次预约至多等 `OUTBOUND_STALL_LIMIT`（120s），见 [成员跟踪](../capabilities/presence/README.md#成员跟踪) | `capabilities/presence/src/tracking.rs`、`capabilities/presence/src/runtime/tracking/deliver.rs`、`capabilities/presence/src/runtime/tracking/diff.rs`、`crates/kxed/src/protocol/ws/channels/presence/resync.rs` |
| Livecell page | 每进程 4096、每 session 32；每 page field store 1MiB，已处理 outcome 回放 128 条且 1MiB（最新一条总保留）；全局 retired 与 remount 回放各 4096 条且 64MiB；每 session 推送通道 128 条且 16MiB（空通道总接纳一条，超出改投 `livecell:realtime-lagged`）；接入节点每条 WS 回推通道排队与组装中合计 32MiB（空通道总接纳一条）；component 自身 state 不计量 | `plugins/livecell/engine/src/runtime/limits.rs`、`plugins/livecell/plugin/src/socket/channels/mod.rs` |
| Plugin managed task | 每 plugin 同时最多 1024 项，name 最多 256 bytes | `crates/core/src/plugin/task_group/mod.rs` |
| Resident 每进程激活实体 | `residents.capacity.instances`，默认 16384、上限 262144 | `capabilities/resident/src/settings/mod.rs` |
| Resident 差分 sweep | 每轮 256 个 slot，整轮 O(n log n)；轮内快照最多 `residents.capacity.instances` 个 key | `capabilities/resident/src/table/sweep.rs`、`capabilities/resident/src/placement/watch/mod.rs` |
| Resident 接管握手并发 | 单个 key 同时探测的前任数 `residents.placement.claim_concurrency`，默认 4、上限 64 | `capabilities/resident/src/placement/claim/mod.rs` |
| Resident 调用重试 | `residents.call_retry.max_attempts` 默认 3、上限 16；退避 `initial_backoff` 默认 50ms、`max_backoff` 默认 400ms | `capabilities/resident/src/settings/mod.rs` |
| Task 放置亲和 key | namespace 与 key 各最多 256 bytes，key 必须非空且是合法 UTF-8 | `capabilities/task/src/task_id/affinity.rs` |
| Process blocking pool | 1..=32 worker，global queue 1024 项，满载同步拒绝 | `crates/core/src/plugin/task_group/blocking.rs` |
| Security request | body 最多 1GiB；可信转发 header 合计最多 2048 bytes；rate key bucket 最多 65536 | `plugins/security/src/config/mod.rs`、`plugins/security/src/rate.rs` |
| Session | record 最多 1MiB；memory store 已登录池与匿名池各最多 1000000 条；两池容量之和乘 record 上限的逻辑 payload 最多 256MiB。database 与 Redis 后端不设条数上限：存量约为新建速率 × 存活期 × `session.max_record_bytes`，存活期对已登录 record 是 `session.expiry`，对匿名 record 是它与 `session.anonymous.ttl` 的较早者；Redis 按 key 的 `EXAT` 到期，SQL 过期行没有独立清理任务，每次 create 前至多删 64 条（`EXPIRED_SWEEP_BATCH`），每次 create 因此多一次 DELETE 往返；清理失败计入 `kxed_session_sweep_failure_total` 并写限频 warn，不阻断这次 INSERT，长期没有新建时过期行留在表里 | `plugins/session/src/config/mod.rs`、`plugins/session/src/sql/mod.rs` |
| 普通 WebSocket 上的 `require_identity`、`grants` 与 `require_*` | 每次检查的认证存储读取、validator 与 `GuardAccess` 调用次数按身份类型计，检查频率由应用决定，见 [AUTH 撤销与活动](AUTH.md#撤销与活动)；Livecell 服务端推送、带身份的 SSE 与 `kxed::net::channels()` 的带身份连接对同一连接至多每秒一次，channels 连接空闲时也按这个频率复查，N 条带身份的 channels 连接对认证存储约为每秒 N 次读取 | `crates/core/src/access/revalidation.rs`、`plugins/auth/src/guards.rs`、`plugins/auth/src/scope.rs` |
| Auth password | 最多 32 并发；组合 memory 最多 524288KiB；组合 work 最多 4194304KiB-passes | `plugins/auth/src/config.rs` |
| Fly 账户密码运算（`SeaOrmAccountService`） | 哈希与校验的并发缺省取可用核数，至少 1、至多 8，`SeaOrmAccountService::with_password_concurrency` 可设定（0 按 1 计）；每次运算在阻塞线程上占 argon2 的 `m_cost` 内存，缺省 `PasswordParams::default()` 为 m=19456KiB（19MiB）、t=2、p=1，内存上界是并发 × `m_cost`，缺省至多 8 × 19MiB = 152MiB，`with_password_params` 换参数时按新 `m_cost` 计；名额满时直接返回 `AccountError::Unavailable`，不排队；`FlyAccountPlugin::seaorm` 只构造一份 service，网页登录与 `FlyTwoFactor` 的 JSON 登录共用这一个名额池 | `plugins/livecell/fly/src/seaorm/account/password.rs`、`plugins/livecell/fly/src/seaorm/account/mod.rs` |
| Fly 仪表盘卡片取数 | 每个页面同时在途至多 `DashboardContract::load_concurrency()` 个，缺省 `WIDGET_LOAD_CONCURRENCY`（4），0 按 1 计；按页面计不按进程计，N 个页面同时进入或刷新时在途取数约为 N × 4，连接池按这个乘积配置。每块卡片从开始取数起各有 `load_timeout()`，缺省 `WIDGET_LOAD_TIMEOUT`（5s），到期显示加载超时并带重试；一轮取数（mount、刷新或重试）以 `round_timeout()` 为界，缺省 `WIDGET_ROUND_TIMEOUT`（10s），到期时在途与还没开始的卡片显示加载超时，还没开始的不再取数；卡片全部卡住时一轮取数最久是卡片数除以并发上限（向上取整）乘以期限与这个界中较小的一个。缺省值与 Panel 导航裁决合计低于 Livecell 缺省 `command_timeout`（20s），调小 `command_timeout` 的应用同时覆盖 `round_timeout()` | `plugins/livecell/fly/src/dashboard/page.rs`、`plugins/livecell/fly/src/dashboard/mod.rs` |
| Fly Panel 导航裁决 | 一次 `allows_paths` 的缺省实现同时在途至多 `AUTHORIZE_CONCURRENCY`（8）个 `allows`；Resource 条目的列表可见性同时在途至多 SDUI 的 `NAVIGATION_CONCURRENCY`（8）个。两段各以 `NAVIGATION_DECISION_TIMEOUT`（3s）为界：`allows_paths` 整批到期按暂时故障回 503，可见性到期的条目按拒绝隐藏；每次 mount、事件与推送至多 2 × 3s，加上仪表盘一轮取数的 10s 低于缺省 `command_timeout` | `plugins/livecell/fly/src/panel/access.rs`、`plugins/livecell/fly/src/panel/navigation.rs`、`plugins/livecell/fly/src/panel/resource.rs`、`plugins/livecell/sdui/src/panel/navigation/access.rs` |
| Authorization | 全部 guard 合计 policy 和 grouping 各最多 8192 条，public 与 protected path 合计最多 128 条；启动时每个带 policy 的 guard 编译一份按 principal 与 object 建索引的表和按 domain 分组的 grouping 链接，规模与该 guard 的配置条数成正比；运行期不缓存裁决结果；name 最多 256 bytes，object 与 path 最多 512 bytes，action 最多 32 bytes | `plugins/authz/src/config.rs`、`plugins/authz/src/engine.rs` |
| Local cache | weighted bytes `1..=1GiB`；entry `1..=1048576`；最小 weight 同时执行两种上限 | `plugins/cache/src/config.rs` |
| Redis | URL 最多 8192 bytes；pool 最多 256；总 command buffer 最多 1048576 | `plugins/redis/src/config.rs` |
| SeaORM | URL 最多 8192 bytes；pool 最多 256 connections，每个具名连接各自一个 pool | `plugins/seaorm/src/config/mod.rs` |
| Seeder（`SeaOrmPlugin::seed`） | 框架不分批、不限条数与内存，也不设期限：一次 `db seed`、`migrate refresh --seed` 或 `migrate fresh --seed` 里调用 `seed.db()` 的 seeder 共用一个写事务，事务大小与进程内存由 seeder 自己的写法决定；只在运行命令的那个进程里执行，服务进程启动时不执行 | `plugins/seaorm/src/seed/mod.rs`、`plugins/seaorm/src/seed/command.rs` |
| 错误上报队列 | 1024 条，写满时丢弃新事件并计入 `kxed_error_report_drop_total`；reporter 在一条专用线程上逐条串行调用 | `crates/core/src/report/pipeline.rs` |
| handler 内限流（`RateLimiter`） | 进程内后端每进程最多 64 个 quota，每个 quota 最多跟踪 65536 个 key；表满时只拒绝新 key（503 `rate_limit_unavailable`），回收已回满的 key 至多每秒一次全表扫描 | `plugins/security/src/rate_limiter/process.rs`、`plugins/security/src/keyed_counter.rs` |
| 账户表登录计数（`with_accounts()`） | 用同一个 `RateLimiter`，五个 quota：查库之前先占的来源额度按来源一个 key，已存在的用户名按（用户名, 来源）一个 key，账户维度按账户一个 key，不存在的用户名只占来源一个 key，账户满额时的放行按（账户, 来源）一个 key；随机用户名不增加按用户名的 key。进程内后端表满时需要新 key 的登录 503 `rate_limit_unavailable`，不在不计数的情况下放行。每次登录的限流调用：成功 6 次（三维各占一次、原子退回来源一次、清零用户名与账户各一次），已存在用户名的失败 3 次，不存在用户名的失败 2 次，账户满额时再加一次放行检查；Redis 后端上每次调用是一次串行往返 | `plugins/auth/src/accounts/limits.rs` |
| 出站 HTTP 回包 | 每个回包整读进内存，最多 `MAX_RESPONSE_BYTES`（16MiB），超出返回 `HttpClientError::TooLarge`；每进程同时在途至多 `http_client.max_in_flight`（缺省 128，上限 65536）个请求；正在读入的回包字节合计至多 `http_client.max_in_flight_response_bytes`（缺省 256MiB，范围 16MiB..=64GiB），声明长度的回包一次取足、其余逐块取，读完归还，本次尝试期限内等不到预算返回 `Timeout`；读完交给调用方的回包不再计入；每次尝试的期限不超过 `http_client.timeout`（上限 300s）与 handler 或 Task 剩余期限 | `plugins/http-client/src/client/response.rs`、`plugins/http-client/src/config.rs` |
| 模板 autoreload 复查 | 只在 `templates.autoreload = true` 的开发态：专用后台线程每 250ms 复查一次，不在 tokio worker 上，也不占渲染锁，渲染路径只比较两个 64 位指纹；每次复查的成本是一次目录遍历加每个文件一次元数据读取，O(文件数)，与请求数无关；只有长度或修改时间变了的文件，以及上次读取时修改不到 2 秒的文件再读内容，所以按字节计的成本只来自刚改过的文件；渲染持锁，同一时刻只渲染一个模板，start 时写一条 warn。不进性能门禁，生产不开启 | `plugins/templates/src/fingerprint.rs`、`plugins/templates/src/render.rs` |
| 通知 relay | 每轮至多 `notify.batch_size` 行（上限 1000），`notify.max_attempts` 上限 1000，`notify.lease_duration` 上限 1h；一条通道正文最多 16KiB；收件人 id 最多 289 字节（32 字节 guard 名、`:` 与 256 字节 subject）；死信一次重放至多 10000 条；积压 gauge 每个通道每 5 秒至多数 100000 行 | `plugins/notify/src/config.rs`、`plugins/notify/src/notification.rs`、`plugins/notify/src/store/dead_letter.rs`、`plugins/notify/src/store/backlog.rs` |
| Livecell `publish` 消息 | 序列化后最多 `MAX_TOPIC_MESSAGE_BYTES`（32KiB），超出时返回错误，不投递 | `plugins/livecell/engine/src/runtime/publish/message.rs` |
| JSON 列表分页 | `per_page` 与 `limit` 最多 100，游标最多 2048 bytes，越界 400 `invalid_page` | `crates/core/src/handler/pagination/mod.rs`、`crates/core/src/handler/pagination/cursor.rs` |
| durable 订阅死信的启动扫描 | 每次启动至多读 16 页死信，读取期限 5s，日志至多列 32 组 | `crates/kxed/src/assembly/durable_event/startup_scan.rs` |
| 维护模式与队列控制 | 每个服务进程每个 `tasks.storage.poll_interval`（缺省 100ms）读一次 Task 共享控制行，同时发布队列控制与维护快照，空闲时也照常读；没有打开 Task 存储、维护状态在业务库 `database.url` 的 `kxed_task_control` 表时，每个服务进程每 1s 读一次业务库并多占 1 条连接；维护 stage 只订阅快照，不读存储 | `capabilities/task/src/service/control/queues.rs`、`capabilities/task/src/service/control/rows.rs`、`crates/kxed/src/protocol/http/maintenance/mod.rs` |
| SQL Task 限速、全局并发、唯一键与批次进度 | 带 `rate` 或 `global_concurrency` 的声明每次领取先做一条无锁候选读，没有候选时不读名额行与计数行，空闲时的读次数与限额数无关；有候选时每个限额至多两条读（名额行按 `<group>#` 前缀、计数行按主键），领到后取名额是内存集合比较，正常只写一行；唯一键行只在终态记录清完积压的 `prune` 轮清理，每轮沿主键至多看 `limit` 行；`TaskHandle::progress()` 每读一次聚合这一批全部 child，成本是 O(已接纳 child 数) 的索引读 | `capabilities/task/src/storage/sql/control/limits.rs`、`capabilities/task/src/storage/sql/control/unique.rs`、`capabilities/task/src/storage/sql/graph/read.rs` |

这些预算必须在 admission 前检查，并通过 permit 或等价 ownership 覆盖 queue 中与正在写出的 retained bytes。容量不足返回 bounded error，不能用无界 channel、静默丢弃错误或无界 task spawn 绕过预算。

上表各行的性能面与缺少的运行证据：HTTP 在途请求体预算的满额拒绝与归还由 `crates/kxed/tests/integration/http_body_budget.rs` 在真实进程上证明，带请求体的吞吐由 [BENCH 第 3.9 节](BENCH.md#39-性能面) 的 S25 覆盖；满额时的进程内存、持久终态记录宽限期下的存储与 Redis 内存峰值，以及没有性能面的 Task 存储沿用 SQLite 业务库、durable Event 发布、普通 WebSocket 逐条消息检查身份与 SQL Task 限额读取，都登记在 [已知问题](KNOWN-ISSUES.md#缺少验证证据)。

本表只列固定预算与它们的实现来源。表中出现的 `tasks.*` 默认值与 `capabilities/task/src/settings/mod.rs` 的 `TaskSettings::default` 一致。

持久 Task 的待执行记录、Cron 计划和已提交结果由数据源配额与保留期约束。每进程领取的 Normal 记录数受 `concurrency`、`ready_items` 和 `result_items` 的最小值限制；这些本机容量不限制共享数据库的积压总量。完整边界见 [`Task 存储协议`](../capabilities/task/STORAGE.md)。

## 2. 生命周期预算

| 阶段 | 固定预算 | 判定 |
|---|---:|---|
| Plugin drain 和 shutdown 总 deadline | 12s | async task 超时必须失败、abort 并 join；blocking 排队项取消，运行中 closure 停止观察 |
| `begin_drain` 轮 | 进入该轮时剩余时间的 25%，按本轮 plugin 数均分成单体上限 | 整轮返回后才执行第一个 `drain`；卡死的 `begin_drain` 不得吃掉 drain 窗口 |
| Resident 停用屏障 | `min(call_timeout + deactivate_timeout + PluginStop::slice(0.1, 250ms), remaining())` | 预算耗尽写 warn 并放行，不挡住退出 |
| Fabric final shutdown | PluginManager lifecycle cleanup 后独立 3s | 超时必须返回错误；drop 无 runtime 时 emergency stop |
| Task graph drain | Plugin 12s 绝对 deadline 内 | 先关 external root/Cron gate，已接纳 graph 保留 internal child gate；deadline 到达后关 internal gate、cancel graph、跳过未开始 reduce、abort 并 join |
| Presence drain 与 shutdown | 各取 `min(lifecycle 剩余预算, 1s)` | 持续 Busy 的对端不能吃掉 12 秒全局预算 |
| 单连接正常 FIFO drain | 最多 1s，且不得越过更早的全局 deadline | deadline 后释放连接和 byte permit |

下游子预算一律从 `PluginStop` 的 `total_budget()` 与 `slice(fraction, floor)` 派生，不写死常量：`shutdown_timeout` 调小时子预算随之缩小，测试 harness 也能把整个退出压到几百毫秒。`tasks.control_timeout`（默认 1s）在停机路径上约束无参的 `TaskService::drain`/`shutdown` 与停机 release 的单次存储调用，不截断 lifecycle 给 Task graph 的 12 秒绝对窗口；运行期它还是每次后台存储调用的期限，见 [CONFIGURATION](CONFIGURATION.md)。部署示例的退出窗口与内部最坏 deadline 的构成见 [SPEC 第 13 节](SPEC.md#13-生命周期)。Fabric 必须在 PluginManager cleanup 后关闭；正常退出、plugin 启动失败回滚和 `Running` drop 都不能反转 manager ownership 顺序。已经开始的 `PluginTasks::spawn_blocking` closure 无法抢占，可以越过 lifecycle 与 Fabric 的期限（Tokio 阻塞线程池的工作在 `run()` 返回后由 `#[kxed::main]` 至多再等 2 秒，见 [SPEC 第 13 节](SPEC.md#13-生命周期)）；operation 的输入、计算量和最长耗时必须有独立硬上限，且不能依赖 App、Fabric 或 plugin shutdown hook 才结束。
