# 性能与容量验收

本文维护 release 性能、容量与多进程门禁的负载、阈值和判定方法，面向维护者。被测资产是根 workspace 里的 `benchmark/`，它直接链接当前 `kxed`、`kxed-fabric` 和 `kxed-presence` 实现，同时测量 Fabric、Task、Presence 与 facade 私有默认 assembly，因此既约束框架内部的传输、背压和多进程行为，也证明能力 crate 可以不经 `kxed` facade 独立依赖。

## 1. 证据语义

本文件把四类信息分开：

- 产品预算：代码必须持续满足的固定容量、内存和 deadline，主参考是 [资源上限与生命周期预算](LIMITS.md)；
- 功能门禁：验证生命周期、错误语义和业务表面是否正确；
- 性能门禁：必须用 release binary 在实际运行时达到的阈值；
- 运行证据：在 [验收记录](verification/README.md) 中汇总已执行的命令和结果，未执行或缺少可核实结果的项目标为 `UNKNOWN`。

`PASS`、`FAIL`、`UNKNOWN` 与 `INFO` 的含义见验收记录的[状态词汇](verification/README.md#状态词汇)；没有与当前工作树绑定的运行证据时不能推断通过或失败。

`tell`、`tell_acked` 与 `ask` 的成功各自证明到哪一步见 [Fabric 传输选择](FABRIC-TRANSPORT.md#传输结论)。吞吐、接收增量和业务完成数不得互相替代。

### 1.1 证据边界

本文的阈值对任何 revision 都成立；某个 revision 是否达到阈值，只看以该 revision 命名的验收记录。尚未解除的性能 FAIL 与 UNKNOWN 在 [已知问题](KNOWN-ISSUES.md) 各占一行，写明影响与解除条件；AWS 参考环境上为新 revision 取得证据的步骤见 [benchmark/aws 的新 revision 取证](../benchmark/aws/README.md#新-revision-取证)，本机能判定的回退由第 3.10 节的 perf-smoke 覆盖。

没有专门性能面、只按复杂度约束的路径：Livecell 渲染时条目身份的换算。Repeater、Builder 与 KeyValue 每次渲染为每个数组建一次身份索引，条目里的字段查表换算：n 行 f 个字段的集合，身份计算是 O(n)，换算总量是 O(n × f)，不随行数平方增长。规则见 [LIVECELL 7.2](LIVECELL.md#72-字段值读写合同)；`plugins/livecell/engine/src/store/tests/address.rs` 里两个用例分别证明：200 行 × 10 字段用例 `an_item_index_names_every_field_exactly_like_item_path` 证明查表结果与逐字段现算逐字节相同；`an_item_index_reads_the_array_once_when_it_is_built` 证明索引在建立时取走声明值，渲染结束清掉登记之后结果不变。换算时不再扫视图里数组这一点没有用例直接证明。

notify 与 search 的 outbox 领取同样只按复杂度约束，没有专门性能面：沿 claim 索引 `(id, lease_until)` 按 id 序取满一批到期行即停，每轮扫描量是这一批最后一条到期行之前的索引项数。到期行在 id 序前部时接近一批的行数；id 靠前的 k 行未到期时每轮多扫 k 项，每个进程各扫一遍。取舍与理由见 [notify 的投递](../plugins/notify/README.md#投递) 与 [search 的 relay](../plugins/search/SYNC.md#relay)；`plugins/notify/src/store/outbox.rs` 的 `claim_candidates_follow_id_order_instead_of_sorting_due_rows` 只证明到期行在 id 头部时查询计划不为 ORDER BY 排序，id 靠前一段未到期时的扫描量没有用例证明。

Repeater、Builder 与 KeyValue 的集合目标在条目循环之前算一次，条目按钮共用它：`plugins/livecell/sdui/src/fields/key_value/tests.rs` 的 `a_large_nested_key_value_names_every_row_button_after_the_identity_target` 把 500 行的 KeyValue 嵌在 Repeater 条目里，证明共用的集合目标带外层条目的身份段，每行按钮首参都与 `store::item_path` 逐字相同；`row_inputs_bind_the_identity_paths_item_path_gives` 证明行内输入框查表得到的目标与 `store::item_path` 相同。只算一次这一点不改变输出，没有用例直接证明。

Repeater 与 Builder 把声明条目按 key 建一次映射再查表，复杂度是 O(条目数 + 声明数)：`plugins/livecell/sdui/src/fields/repeater/tests/mod.rs` 的 `declared_items_are_matched_by_one_key_index` 与 `plugins/livecell/sdui/src/fields/builder/tests.rs` 的 `declared_blocks_are_matched_by_one_key_index` 各用 1000 条 store 条目对 1000 条声明，对声明 key 闭包计数，断言求值次数不超过条目数的 4 倍，逐条线性查找会超过 50 万次。大 Repeater 页面没有 release 基准，S24 的整页渲染是 Fly 列表页，不含 Repeater 与 Builder。

## 2. 产品预算

固定容量、内存与 deadline 预算的上限、超限行为和实现来源见 [资源上限与生命周期预算](LIMITS.md)。本节只写这些预算在负载下的验证方法。

### 2.1 有界资源

每条边界的定义见 [LIMITS 第 1 节](LIMITS.md#1-有界资源)。超限稳定性由 `kxed-saturate` 验证：每条边界在单进程里以超过上限的并发持续施压 60s（`KXED_BENCH_SATURATE_SECS` 可调），每秒采样进程内存与打开的描述符。判定 PASS 需同时满足以下条件：
- 窗口内既有接纳也有有界拒绝，且没有拒绝以外的错误。
- 内存没有持续增长：把每秒样本四等分，取各段中位数 Q1 到 Q4，只有 Q3 > Q2 + max(Q2 的 5%, 8MiB) 且 Q4 > Q3 + 同样余量时才判为持续增长；输出字段是 `mem_quarter_medians=Q1/Q2/Q3/Q4`。只看后两段的连续上升，是为了不把分配器在窗口前段的一次性抬升或单次回落误判成泄漏。这条判据有检出下限：60s 窗口每段 15 个样本，相邻两段中位数相隔约 15s，线性增长要快于每秒约 0.53 MiB（8MiB / 15s）才会判 FAIL，基线 220 MiB 时 5% 余量对应每秒约 0.73 MiB；更慢的泄漏由第 3.9 节 S21 的两小时 soak 发现。
- 后半窗描述符峰值不超过前半窗峰值加 16。
- 撤负载 3s 后描述符回到起点加 16 以内。
- 各驱动声明的 p99 上限成立。
- 恢复探针在 10s 内成功。

驱动开跑前发现本机条件不足以构成有效压力时，结局是 `SAT <id> UNKNOWN setup: <原因>`，进程非零退出，验收记 UNKNOWN 并附原因。L37 开跑前测一满 4096 深 buffer 的并发排空时间，取 3 次中位数乘 2（对应半占空比代理），超过 command timeout 5s 的一半时按这条规则记 UNKNOWN 并附该时间。L13 与 L12 的慢读客户端接收缓冲固定为 64KiB，不随系统默认值变化，测量不受整机网络内存的影响。

内存在 Linux 取 `/proc/self/statm` 的 RSS，在 macOS 取 `phys_footprint`（resident size 会计入 malloc 已释放未归还的页）。驱动清单用 `kxed-saturate --list` 查看；不能在单进程里越限的边界（需要多进程排队、或回环上不会阻塞的 UDP 发送）不在清单内。

Linux 上被测进程与部署模板同样设 `MALLOC_ARENA_MAX=2`：AWS 的 `benchmark/aws/env.sh` 为控制机上直接运行的 binary 设置，launcher 为它拉起的每个进程设置。glibc 默认 arena 数下 L14 的 RSS 按 arena 数分台阶上涨，测到的是分配器保留而不是框架预算，原因与对照数据见 [deploy/README.md](../deploy/README.md#内存分配器)。设置该变量后 L14 在 Linux glibc 上的运行见 [`2026-10-04-65070a3a-linux.md`](verification/2026-10-04-65070a3a-linux.md)。

L5 与 L15 的内存随分配器回收周期起伏，周期超过 60s，这两个驱动的窗口至少为 180s。60s 窗口只覆盖第一次上升，分段比较会把回落前的平台判为增长。

需要时驱动把被测上限调小，使 60s 内的压力足以越限。L24 的 Livecell 驱动把 `LivecellLimits` 的 `max_pages` 由默认 4096 改为 512、`max_pages_per_session` 由默认 32 改为 4，其余字段取默认值；被测 App 注册 SecurityPlugin 并设 `security.trusted_proxy.policy = forwarded_headers`（`rate_key_buckets` 调到 65536，`max_body_bytes` 调到 64 MiB），驱动的每个请求在 `X-Forwarded-For` 里换一个 `10.0.0.0/8` 来源，模拟大量浏览器经可信代理到达，首屏准入闸的 `source_requests_per_second` 保持默认 32。L24 只把 page 预算的拒绝（全局满载的 503 与 session 满载的 413）计为有界拒绝，准入闸的 429 与 503 记为错误，驱动随之 FAIL。上面的判据只看越限后的拒绝、内存与描述符、p99 和恢复，不依赖上限的具体数值，因此这一调整不改变门禁判定；产品的固定预算仍以 LIMITS 为准。

L49-search 的 8 个并发写入循环（`plan.concurrency = 8`）经 16 条连接的池（`CONNECTIONS = 16`）共用一个 SQLite 文件库（WAL），SQLite 只有一个写者，写语句偶尔等满 sqlx 默认的 5s busy_timeout 后得到 `SQLITE_BUSY`（code 5，`database is locked`）。search 把这类暂时性数据库错误与整轮超过租约都归为 `SearchError::Unavailable`，relay 轮次随即交还租约并退还尝试次数（[`plugins/search/src/error.rs`](../plugins/search/src/error.rs)、[`plugins/search/src/sync/relay/mod.rs`](../plugins/search/src/sync/relay/mod.rs)）。驱动把 `Unavailable`、以及业务事务自身语句上 `ErrorCause` 判为暂时性且不是连接故障的错误，计为有界拒绝，与第 3.9 节的连接池获取超时同一口径；其余数据库与引擎错误仍记为错误。恢复探针排空 relay 后要求 `pending` 为 0，证明这些拒绝没有丢掉已提交的变更。判据对拒绝占比没有上限，只在整个窗口没有一次写入被接纳时 FAIL，所以这一项证明 BUSY 与 `Unavailable` 期间不丢变更、内存与 fd 不增长，不证明饱和下的写入吞吐。

L39-body 把 `server.http.max_body_bytes` 与 `grpc.max_message_bytes` 设为 1MiB、`server.http.max_in_flight_body_bytes` 设为 8MiB，32 个并发循环持续 POST 1MiB 请求体，handler 持有每个请求体 20ms；预算满额后的 503 `http_request_body_budget_exhausted` 计为有界拒绝，被拒请求的连接不复用，驱动在拒绝后退避 100ms，使新建连接留在回环临时端口容量之内，所以 p99 上限放宽到 1s。2026-10-22 在 macOS 本机 release 构建上运行 60s：接纳 20795、拒绝 14159，内存四分位中位数 56.9/45.7/36.9/27.0 MiB 没有增长，fd 峰值 47 到 53 后回到起点 23，恢复探针成功，`SATURATE PASS`。

L40-redis 与 L40-sql 测量持久终态记录的宽限期占用，不要求拒绝：app 用 `tasks.results.ttl = 5s` 连接专用 Redis（`KXED_BENCH_SATURATE_REDIS_URL`）或 PostgreSQL（`KXED_BENCH_SATURATE_TASK_PG_URL`，库里须有 Task 表所在的 schema），32 个循环持续提交带 4KiB 输入的持久 Task 并等待结果，窗口 60s 是 ttl 的 12 倍。驱动每秒采样存储占用（Redis 为整库 `used_memory` 与键数，PostgreSQL 为 `kxed_task%` 各表含索引的总大小与 `kxed_task_records` 行数），撤负载后等 20s 再采样，输出 `STORE L40-<后端> ...` 行；回收后记录数回到起点加 256 以内才算通过，其余判据同上。

2026-10-22 本机运行：Redis 提交 77555 个 Task（约 1211/s），记录数稳态中位数 15352、峰值 20202，`used_memory` 稳态中位数 98.4MB、峰值 128.4MB（起点 2.4MB），回收后 2.8MB、6 个键，稳态记录数约为 `2 × 速率 × ttl`（12110）的 1.27 倍；PostgreSQL 提交 15701 个 Task（约 245/s），`kxed_task_records` 稳态中位数比起点多 3486 行（`2 × 速率 × ttl` 为 2452），表与索引总大小从 37.7MB 升到峰值 49.3MB，回收后记录数回到起点，表大小仍为 42.0MB（已删除的行在 autovacuum 之前不归还给文件系统）。Redis 的键数包含每个 Task 的索引键，所以高于按记录数估算的值。两项都是 `SATURATE PASS`；容量规划按终态记录物理留存 2×ttl 估算，Redis 内存随回收回到起点，PostgreSQL 的表大小不回落。

### 2.2 生命周期预算

停机各阶段的固定预算与判定见 [LIMITS 第 2 节](LIMITS.md#2-生命周期预算)，由 workspace 的 lifecycle 测试与第 3.4、3.5 节的多进程退出判据证明。

## 3. Release 性能门禁

### 3.1 单进程和双端门禁

`kxed-gates` 的基础样本使用 64B payload，每个吞吐阶段测量 400ms。

| ID | 测量 | PASS 条件 |
|---|---|---|
| B0 | 不含任何 kxed 代码的 tokio `mpsc` 加 `oneshot` 串行往返 | `INFO`，没有门槛，不参与通过判定 |
| B1 | `Dest::Local` bounded mailbox tell | 有限值且 ≥ 1,000,000 tell/s |
| B2 | local handler 加 oneshot ask | 有限正数，作为功能吞吐门禁 |
| B3 | localhost TCP pair tell | 有限值且 ≥ 100,000 tell/s |
| B4 | 暂停对端消费后耗尽 credit | 恰好接纳 255 条（最后 1 条信用只供放置探针），下一条 `Busy` latency ≤ 1000us |
| B4b | 双向 ask 先各占一个 credit，再填满剩余窗口 | 两个 ask 都在 2s 内通过独立 Reply lane 完成 |

B0 测量本机唤醒任务并取回应答的往返能力，用来辅助判断 B2 的变化是否来自宿主调度。F1d 包含 SQL 持久接纳和结果提交，不能用 B0 的固定比例解释其吞吐。

B1 与 B3 的生产者在主线程上运行，消费者在 runtime worker 线程上运行。生产者遇到 `Busy` 时让出 OS 线程；单 CPU 主机上两者共用一个核，自旋会占满时间片，使测量值变成时间片轮转的结果。多核主机上没有其他可运行线程时，让出立即返回，与自旋等价。

`cargo run --locked --release -p kxed-bench --bin kxed-gates -- --channel-control` 在同一个 current-thread runtime 上比较裸 TCP echo 与 Fabric TCP pair ask。两端启用 TCP_NODELAY，载荷为 64 B、1 KiB、16 KiB，最多 1、32、256 个在途请求，每组重复 3 次并交替顺序。两种路径都校验完整响应及序号。裸 TCP 逐条写入，echo 使用 Tokio copy；Fabric 保留 framing、流控、handler 和队列，因此这是实现开销与批量策略对照，不是语义等价的 RPC 库排名。

默认每轮发送 500ms，吞吐计时还包含连接建立、最后一批应答和关闭；延迟从各请求提交时开始。`CHANNEL_SAMPLE` 区分完成次数与 `Busy`，只从成功往返计算吞吐和分位数。CPU 覆盖同进程的客户端及两端服务，RSS 是整个 sweep 的进程高水位，不能解释为该样本独占内存。`--channel-control fabric 16384 256` 可选择单组，`--channel-control 16384 32` 只跑这一组载荷与窗口、两种路径照常交替，`KXED_BENCH_GATES_CHANNEL_CONTROL_DURATION_MS=5000` 可延长发送阶段供采样；采样运行不能混入无采样的性能中位数。

只有 binary 输出 `GATES PASS` 且退出码为 0 才算通过。单条指标满足但容量 sweep 失败时，整个 binary 仍是 `FAIL`。

### 3.2 Framework 门禁

`kxed-gates` 先以显式内存 `TaskService` 运行 F1，再启动 facade 默认 assembly，`tasks.concurrency` 为 16，装载 SecurityPlugin、SessionPlugin、AuthPlugin 与 AuthorizationPlugin。两种模式复用同一个 Normal handler、提交、结果读取和 checksum 校验，分别计算完成吞吐。内存服务在测量后关闭，不与持久负载并行。

持久路径每轮使用独立临时目录内的 SQLite 文件，WAL 与 `synchronous=FULL`，从持久化结果计算 Normal 与 `MapReduceTask` 完成吞吐。两条路径的测量窗口上限各为 120s，结束后关闭服务并清理本轮数据。默认 assembly 的公开 `/metrics` 用于复核持久路径的本机执行、取消和存储错误。

| ID | 固定负载 | PASS 条件 |
|---|---|---|
| F0 | 真实 `App` 验证 typed config cache、未知嵌套字段拒绝、release 合同 config 值、完整 Plugin lifecycle、Security response header、memory Session cookie 属性与 bounded record 重载、JWT identity 与无凭证 fail closed；默认 guard 用内存 `AuthStore` 签发有状态 token，admin guard 只接受 JWT 并经 `auth.guard_paths` 成为 `/admin` 与 `/private` 的 primary guard，两个 guard 各自的 `GuardAccess` 只向同一 subject 授予不同名的权限 | lifecycle 为 `Ready`，SecurityPlugin、SessionPlugin、AuthPlugin、AuthorizationPlugin 全部 ready 且 failure count 为 0；HTTP、identity 与 authz 断言全部通过：`/admin/report` 上 admin 身份获得 `report:view` 时 200、缺权限 403，默认 guard 同一 subject 的 token 不是该路径 primary guard 的身份，得到 401；`/user/report` 对认证层匿名可达，无凭据时由 AuthorizationPlugin 返回 401，默认 guard 身份获得 `profile:view` 时 200、缺权限 403 |
| F1 | 显式内存 TaskService；8192 个 `Normal + Now` Task，16 worker，最多 32 个提交与结果等待在途 | 每个结果均为 `Succeeded`，完成总数和 sequence checksum 正确；吞吐 ≥ 20,000 Task/s |
| F1d | 默认 SQLite WAL/FULL 持久化；与 F1 使用相同 handler、任务数和并发配置 | 每个持久结果均为 `Succeeded`，完成总数和 sequence checksum 正确；吞吐 ≥ 1,000 Task/s |
| F2 | admission 512 个 `Normal + After(60s)` Task 并逐个 cancel，重复 cancel 已 cancel 的 handle，再运行一个 `After(10ms)` Task | admission 与 cancel 各 ≥ 1,000 Task/s；重复 cancel 稳定返回 `Cancelled`；被 cancel 的 Task 未执行；due latency ≤ 250,000us |
| F3 | 并行运行 2 个 `MapReduceTask` root，每 root 256 children、`tasks.map.per_root_in_flight=8`，随后运行第 3 个 root 并在实际 child 执行后 cancel | 两个 root 的有序结果和 checksum 正确；吞吐 ≥ 200 children/s；全局 child 并发在 2..=16，每 root 不超过 8；取消后重新 lookup 得到持久 `Cancelled`，结束后无 child handler 残留 |

测量结束后从 `/metrics` 复核：After started ≥ 1、成功取消答复 ≥ 514、Normal success ≥ 8193、MapReduce started ≥ 3 且 success = 2、Task local route ≥ 8705 且 remote = 0、closed admission 与全部 storage error counter 为 0。ready、running、roots、children gauge 收敛为 0。取消和结果的正确性还由持久句柄验证，指标缺失直接失败。

F0-F3 只覆盖 Normal Now、Normal After 与 MapReduce 的 release 性能路径。`At` trigger、Map 模式、Cron schedule、result TTL、idempotency、retry、linked cancellation、typed lookup 与 `tasks.execution.enabled`/`tasks.scheduling.enabled` 矩阵等框架合同不在本 binary 内，由 workspace tests 证明，测试归属见 [LAYOUT 第 10 节](LAYOUT.md#10-测试所有权)。

### 3.3 N=1/2/4/8/10 容量门禁

每档启动独立 OS 子进程，每档运行 3 次并取聚合计数中位数。每个子进程都必须在 tell、ask、CPU 和 HTTP 阶段产生正计数，父进程必须观察到恰好 N 个不同 PID。

固定阶段：

```text
共同起跑预留 750ms
tell 700ms -> 100ms -> ask 400ms -> 100ms -> CPU 700ms -> 100ms -> HTTP 700ms
```

HTTP 阶段启动完整 `kxed::App`，通过同一条 keep-alive TCP connection 串行请求 `/capacity`；每次 request 必须在 1s 内得到 `200` 和 `ok` body。

`cargo run --locked --release -p kxed-bench --bin kxed-gates -- --http-control` 提供同条件的原生 Axum 对照。每档分别运行完整 App 和只含同一路由的 Axum，每进程使用同一个 current-thread runtime 承载服务端与客户端，分别开 1 或 16 条 keep-alive 连接。每条连接同一时刻只有一个请求，预热 100ms、测量 1s、重复 3 次并交替服务端顺序。输出实际请求数、QPS、每个 PID、CPU 秒和峰值 RSS。CPU/RSS 包含本机压测客户端；该对照用于判断框架附加开销和并发连接影响，不作为独立压测机驱动的服务端饱和 QPS。

同一 sweep 额外运行 `kxed-authz` 模式：在 `kxed` 模式的基础配置与路由上装载 AuthPlugin 与 AuthorizationPlugin，只用默认 guard（不声明额外 guard、不使用 `GuardAccess`），每个请求携带 JWT，认证后由一条 identity 策略放行 `/capacity`。它只与同一次 sweep 中相同 N、连接数和重复轮次的 `kxed` 行对照，差值是认证、授权中间件与 Authorization 请求头的附加开销。该模式是 `INFO`，不参与 C 门禁通过判定，不与 `axum` 做倍率比较；源码只针对当前版本的 auth 与 authz API，不用于跨 revision 对照。

| 档位 | tell | CPU | HTTP | ask |
|---|---|---|---|---|
| N=2 | 聚合 ≥ N=1 | 聚合 ≥ N=1 | 聚合 ≥ N=1 | 每进程完成，比例 `INFO` |
| N=4/8/10 | 聚合 ≥ N=1 的 90% | 聚合 ≥ N=1 的 90% | 每进程完成，比例 `INFO` | 每进程完成，比例 `INFO` |

该门禁测量负载分配到多个执行面后的主机总容量，不把对同一 mailbox 的并发竞争当作扩进程收益，也不承诺线性扩展公式。分机放置下测得的倍率只代表所测 revision，不随每个版本复测，容量规划不能把历史记录当作当前 HEAD 的数字。

不同面的倍率口径不同，不能混用：Task 的固定批次由全部实例分担，Event 的每个事件在每个实例的监听者上各执行一次，callback/s、发布 Event/s 与 Task/s 表达的成本不同；Task 还包含持久接纳、租约和结果提交，不能与 best-effort Event 的完成吞吐直接比较。各门禁同时保留完成数量、结果校验、实际执行 PID、延迟、CPU 和 RSS，只提高接纳速率、扩大缓冲或忽略丢弃不能证明执行能力提高；门禁用于固定负载回归，不给出任意业务的线性扩展保证。

`kxed-gates --network-control` 是不经过 kxed 的裸 TCP echo 对照，用于区分框架瓶颈与宿主网络栈瓶颈。每个实例在一个 current-thread runtime 上同时运行 echo 服务与客户端，64 B 载荷、TCP_NODELAY，窗口为 1 和 32，每档测量 2s、重复 3 次。`local_pair` 连接本实例的服务，`cross_instance` 让实例 i 连接实例 `(i+1) % N` 的服务，N=1 时跳过。聚合吞吐是各实例往返数之和除以最慢实例的耗时，倍率以同窗口 `local_pair` N=1 的中位数为基准。吞吐与倍率是 `INFO`；只有 worker 协议错误或非零退出才判为失败。

### 3.4 多进程 Fabric 门禁

`kxed-fabric-orchestrator` 默认启动 10 个真实 OS 进程，允许 `KXED_BENCH_FABRIC_N=10..31`，并在过程中追加一个 late process，始终不超过 Fabric 的 32 进程上限。O4 的 late process 被 SIGKILL 并回收后，O4b 的新进程复用它的实例位，因此隔离放置需要 N+1 个实例位。ssh 放置的画像预检只要求实例位 0 至 N-1 同画像，late process 的实例位可以是不同机型（AWS 参考环境上是控制机），它的画像单独写进 `ORCH_CONFIG` 的 `launcher_settings.late_hosts_profile`。

| ID | 行为 | PASS 条件 |
|---|---|---|
| O1/O1b | 初始进程全部汇合并建立 full mesh | ≤ 2000ms，每进程 session 数为 N-1 |
| O2 | 所有初始进程运行 500ms mesh tell | `ok>0`、`received_delta>0`、`errors=0`、最大 `Busy` ≤ 10000us |
| O3 | 一个健康源向一个 peer，以 32 bounded in-flight 运行 500ms ask；其余集群进程保持运行 | `ok>0`、`busy=0`、`errors=0`、localhost p99 < 1000us |
| O1c | late process 加入并形成新 full mesh | ≤ 2000ms |
| O4/O4u | kill Presence owner，等待 membership 与 user route 收敛 | ≤ 6000ms；kill 前投递成功，kill 后精确 `NoRoute` |
| O5 | 剩余进程重新运行 300ms mesh tell | `ok>0`、新 `received_delta>0`、`errors=0` |
| O4b | SIGSTOP 一个进程后立即开始持续 6s 的 tell | phi removal ≤ 10000ms，SIGSTOP 之后的负载 `ok>0` |
| O6 | 向剩余进程发 stop 并等待退出 | ≤ 2000ms，全部退出码为 0 |

O1 从首个进程（seed）写出启动通告、其余 N-1 个进程开始启动时起算，到全部进程报告 `live=N`、`sessions=N-1` 为止，包含 N-1 个成员进程的启动、gossip 汇合与 mesh 建连，不包含 seed 进程自身的启动。seed 从 spawn 到通告的耗时另打 `O1_SEED_BOOT` 行，只作 `INFO`：macOS 首次 exec 刚写出的二进制要先过系统评估，本机实测这一段从 11-25ms 变成 550-860ms，verify-all 的 bench 阶段每次先重建再运行，算进 O1 会让它稳定超限而与汇合无关；成员进程复用已评估过的同一二进制，没有这段开销。seed 通告等待是防挂死的就绪守护，上限 5000ms，不是 PASS 条件。O1c 与 O4b 重新加入从 spawn 起算，此时二进制已运行过，启动只有十几毫秒。

表中的时限是本机放置的值。docker 与 ssh 放置在首个进程的启动通告等待与 O1、O1c、O4b 重新加入、O6 的上限上各加 5000ms 启动余量（`benchmark/src/launch/mod.rs` 的 `ISOLATED_STARTUP_ALLOWANCE`），用于容器启动、ssh 建连与网络接入，O1、O1c 与 O6 的实际上限因此是 7000ms；O2 至 O5 与 O4b 的 phi 摘除时限不加余量。实际取值写在 `ORCH_CONFIG` 的 `startup_allowance_ms`。

TCP EOF 后 session teardown 只作为 `INFO` 输出，不能替代 O4 的 membership death 证据。`received_delta` 必须来自本次命令前后的新差值，历史累计量不能通过 O2 或 O5。

O4 与 O4b 是故障场景，本机放置即可判定，证据按可靠性登记在 [故障矩阵的进程与集群一节](FAULT-MATRIX.md#进程与集群)，不随性能批次的 AWS 复测。

全部 harness 被测进程（含 late process）由 launcher 注入同一个 harness PSK（`kxed_bench::launch::FABRIC_PSK`），O1-O6 一律在带 PSK 的加密路径上运行；用 `ConfigLoader::testing()` 的 worker 不读进程环境变量，显式覆盖 `fabric.psk`。`KXED_BENCH_FABRIC_N=31` 的运行需要 32 个隔离实例位，未在满足该放置的环境上运行，状态为 UNKNOWN；单机共享 CPU 的运行不满足放置前提，结果不能判定 PASS 或 FAIL。

### 3.5 Resident 多进程门禁

`kxed-resident-orchestrator` 启动 3 个真实 `kxed-resident-node` 进程（普通 `kxed::App`，声明一个以文件为存储的 `Counter` Resident，`fabric.placement.quorum = 2`，`lease_renew_interval 100ms`、`lease_duration 500ms`、`claim_grace 200ms`），通过每个进程的 `POST /counter/room-1` 驱动同一实体。全局账本要求每次成功调用恰好加一：结果未知（504/502，或请求已写出但连接断开、应答超时或畸形）的调用允许后续值最多跳过等量个数，任何回退、重复或跳号都是 FAIL。

| ID | 行为 | PASS 条件 |
|---|---|---|
| R0 | 3 进程汇合，`kxed_fabric_live_nodes = 3` 且 `kxed_placement_degraded = 0` | ≤ 15000ms |
| R1 | 每个进程各发 5 轮调用 | 全部由同一个 pid 执行，计数严格连续 |
| R2 | SIGSTOP owner，其余进程继续调用 | 接管在 20s 内完成，新 owner 唯一，冻结进程不回答任何调用 |
| R3 | SIGCONT 旧 owner，等待其 `kxed_placement_lease_teardown_total ≥ 1` 与 `kxed_resident_deactivate_total{reason="relocated"} ≥ 1`，随后 3s 内向全部进程持续调用 | 计数不回退、不重复；恢复进程必须先回收残留实例再重新参与 |
| R4 | SIGKILL 当前 owner，其余进程调用 6 次 | 接管在 20s 内完成，新 owner 唯一，计数延续 |
| R5 | 向存活进程发 SIGTERM | 20s 内全部退出码为 0 |
| R6 | 冻结 3 进程中的 2 个，存活者是当前 owner | 探针 TTL 3s 之后、8s 判定窗口内 `kxed_placement_degraded = 1` 且 `kxed_placement_degraded_reason{reason="quorum"} = 1`；已激活 key 与冷 key 的调用都为 503；`lease_duration` 后 `kxed_placement_lease_teardown_total` 与 `kxed_resident_deactivate_total{reason="relocated"}` 各 +1；SIGCONT 一个进程后 degraded 归 0 且计数从存储值延续 |
| R7 | owner 在一次长 handler 中被 SIGSTOP，排队调用经 `/probe` 的 `dispatched` 确认已交给 Resident；接任者只经 6 次只读调用激活、不做业务写入，之后 SIGCONT | 接任者激活后存储 fence 已不小于其 fence；恢复后只有已在执行的调用可以跑完（`/probe` 的 `entered` 增量恰为 1），排队 envelope 不执行 handler；迟到写入被 fence CAS 拒（`rejected` 增量 ≥ 1）；存储 value 与 fence 都不回退；实体以 `Superseded` 停用 |
| R8 | 用同一 `fabric.node_id`、`generation + 1` 重启 R4 里被 SIGKILL 的进程 | 30s 内收敛回 3 live 且非 degraded；`kxed_placement_unstable_identity = 0`；HRW 只按 NodeId 打分，该进程重新赢回同一 key；`kxed_placement_claim_total{outcome="released"|"absent"} ≥ 1` 且 `{outcome="skipped"} = 0`；全集群 `kxed_resident_instances` 求和在 20s 内收敛为 1，任一运行中进程的 `/metrics` 读不到时该次采样不算收敛；fence 严格递增，计数连续 |
| R9 | SIGTERM owner 期间持续调用同一 key | 接任者 `claim_total{released|absent}` 增量 ≥ 1 且 `claim_total{lease_wait}` 增量为 0（旧 owner 本身应答交接，不靠等租约）；旧进程 20s 内退出码 0；调用方只看到 200 或 503，`Timeout`/`Interrupted`（504/502）合计 ≤ 4，出现其他错误类型即 FAIL，存活进程连不上、响应超时或应答畸形同样 FAIL |
| R10 | 丢弃当前 owner 与另两个进程之间的 Fabric 入站包，依次只切 TCP session、只切 UDP gossip、双向切两者、只切 owner 入站、只丢 owner 发出的 UDP gossip，各持续 35s，期间从三个进程持续调用同一 key；每个场景后恢复并等 3 live 非 degraded | 账本不回退、不重复，没有 409（fence CAS 拒绝）；多数派接管之后被隔离进程不再执行调用；除只丢出向外，切断 4s 后两侧不同时非 degraded；窗口结束时被隔离进程 degraded；五个场景多数派都在窗口内接管；只切 session 与只切入站经静默排除接管，接任者第一次成功执行的调用发出时刻不早于切断后 15s，且每个多数派进程的 `kxed_fabric_placement_silent_peers` 与 `kxed_fabric_placement_excluded_peers` 在窗口内达到 1 |
| R11 | 选当前 owner A、一个第三方进程 C 与两边都可达的 B，只在 A 与 C 之间双向丢弃 TCP session 与 UDP gossip 30s，A-B、B-C 保持连通，期间从三个进程持续调用同一 key；结束后恢复并等 3 live 非 degraded | 账本不回退、不重复、不跳号，任何 409 即 FAIL；接管发生时旧 owner 之后不再执行调用；各进程窗口内的成功、503 与结果未知调用数只作 `INFO` 输出 |
| R12 | `kxed-resident-orchestrator rolling`：3 个不设 `fabric.node_id` 的进程，6 个 key（`roll-0`..`roll-5`）各一个顺序调用者，持续轮流调用在册进程；依次挑持有 key 最多的原进程，先从在册表摘除，再 SIGTERM，等它退出后在同一槽位以新身份拉起，并等回到 3 live 且非 degraded | 每个进程 `kxed_placement_unstable_identity = 1`；被替换进程 20s 内退出码 0；调用方只见 200、503 与 504/502，504/502 每个 key 不超过 4 × 3 次，在册进程连不上、应答丢失、409 或其他状态码都判 FAIL；逐 key 账本计数连续，换 owner 时 fence 严格上升；每轮替换后 30s 内每个 key 都再有成功应答；每个 key 至少换过一次 owner，最后一次写入由替换进程执行，`/stored/{key}` 的 fence 与 value 等于这次应答；全部替换后各进程 `kxed_fabric_placement_quorum_undersized = 0`；SIGTERM 清退时 20s 内全部退出码 0 |
| R13 | `kxed-resident-orchestrator storm`：3 个显式身份的进程先各成功调用一次，再轮流 SIGKILL 一个进程并立即以同一 `fabric.node_id`、`generation + 1` 拉起，共 6 轮，相邻两次 kill 相隔一个 `lease_duration`（500ms，目标进程还没应答 `/probe` 时等它起来），期间从三个进程持续调用同一 key | 账本不回退、不重复、不跳号，fence 随换 owner 严格上升，200、503 与 504/502 之外的状态码判 FAIL；风暴后 30s 内回到 3 live 且非 degraded，每个进程连续两轮由同一 pid 应答；全集群 `kxed_resident_instances` 求和在 20s 内收敛为 1 且就是该 pid 所在进程；`/stored/room-1` 的 fence 与 value 等于最后一次应答，即接任者的 `activate` 从存储重建；SIGTERM 清退时 20s 内全部退出码 0 |
| R0b | `kxed-resident-orchestrator cold-start`：先只拉起 node 0，seeds 指向另外两个尚未启动的进程的 gossip 地址（quorum 2），8s 内持续调用；随后拉起另外两个进程 | 孤立期间调用只得到 503 且至少一次，任何成功应答或其他状态码判 FAIL，孤立进程 `/readyz` 不为 200；拉起后 30s 内汇合为 3 live 且非 degraded，三个进程的调用由同一 pid 执行、计数从 1 开始连续，全集群只有一个 active；SIGTERM 清退时 20s 内全部退出码 0 |

执行顺序是 R0-R3、R6、R10、R11、R7、R4、R8、R9、R5。R13 与 R0b 分别由 `storm` 与 `cold-start` 子命令在各自的独立集群上运行，`cargo xtask reliability --only resident-orchestrator` 在主场景的 3 次运行与 `rolling` 之后各跑一次。全局账本另外断言 fence 单调：同一 key 的每次接管必须给出严格大于前一次的 fence，否则是 FAIL。R0-R11 设置 `KXED__FABRIC__PSK` 运行，并显式给定 `fabric.node_id` 与 `fabric.generation`，因此它同时是 PSK 下 mesh 形成、owner 冻结恢复、SIGKILL 接管与同身份重启的唯一多进程证据。R12 由 `rolling` 子命令在独立集群上运行，不设显式身份，因此不与 R8 的 `unstable_identity = 0` 共用一次运行。

R3 覆盖恢复进程复用陈旧内存实例这条双 owner 路径；「凭视图没变跳过接管握手」的路径在本 harness 的 1s window 下结构上不可达，由 `capabilities/resident` 的单元测试覆盖。R7 覆盖另一类：旧 owner 恢复后迟到的写入。它是 [`RESIDENT.md` 第 7 节](RESIDENT.md#7-容错边界)「存储层的 compare-and-set 加 fence() 是防止旧实例晚到写入的最后一道防线」的唯一多进程证据：node 的 `activate` 在同一把存储锁内先带本次 fence 做只抬 fence 的条件写、再返回存储值，存储按 `fence >= 已记录 fence` 做 CAS，CAS 被拒时调用 `ctx.supersede()`。接任者只激活不写，旧 owner 的迟到写入仍被拒绝并计数，证明防线不依赖接任者先做业务写入。长 handler 在 orchestrator 向恢复后的旧 owner 发 `POST /release/{id}` 之前一直阻塞，上限 60s；放行信号只存在于该进程内存，不经共享目录，因此 ssh 放置下共享目录的文件可见性延迟不影响放行时机。

本 harness 的 takeover window 是 1s（`lease_duration 500ms + claim_grace 200ms`，取 1s 下限），短于 `PLACEMENT_PROBE_TTL`，因此集群进程的冷激活不会走零 RTT 捷径；离开保持期是 4.6s（不握手下界 4.1s 加 `lease_duration`），联系不上的前任从确认离开起等满它才放行。R8 的 `claim_total{outcome="skipped"} = 0` 是这条配置不变式的回归保护，不是门控本身的证据。

R6 的 `/readyz` 30s 翻转是可选断言：`PLACEMENT_DEGRADED_GRACE` 固定 30 秒且没有环境变量可以缩短，默认跳过并打印 `R6 readyz=SKIP`，置 `KXED_BENCH_RESIDENT_READYZ=1` 才执行。

R10 在 docker 放置设置 `KXED_BENCH_DOCKER_NETFILTER_IMAGE` 时运行：辅助容器共享实例的网络命名空间，用 `iptables-restore` 丢弃来自对侧的 7900/tcp 或 7901/udp 入站包，发送方看到的是静默丢包；双向分区由两侧各自丢弃对方的入站包组成。ssh 放置在设置 `KXED_BENCH_SSH_NETFILTER=1` 时以 `sudo -n iptables-restore` 替换各主机的 filter 表注入同样的规则，启动前与 launcher 释放时把每台主机恢复成不含分区规则的空表，只适用于没有其他防火墙规则的专用测试机；未设置时与 local 放置（共用一个网络命名空间）一样打印 `R10 partition=SKIP`。只切 session 或只切 owner 入站时被隔离进程的 gossip 仍到达多数派，多数派要等它被静默排除后才接管，机制见 [`RESIDENT.md` 第 5.2 节](RESIDENT.md#52-视图一致性-quorum)与[第 7 节](RESIDENT.md#7-容错边界)。只丢 owner 发出的 gossip 时多数派按 gossip 判死，owner 仍收得到多数派的推送与 session，要到多数派改视图后最后一批旧指纹探针过期才失去 agreement；多数派在判死之前与 owner 看到的是同一份集群，两侧同时成立 agreement 不算分裂，这个场景只断言接管之后 owner 不再执行调用。

R11 使用与 R10 相同的注入方式，条件不满足时打印 `R11 partition=SKIP`。

同一 binary 的 `account` 子命令（C1）与真实应用进程上的故障场景（C2 至 C6）见 [故障与恢复场景](RELIABILITY.md)。

### 3.6 共享数据源的持久 Task 门禁

`kxed-task-orchestrator` 要求 `KXED_BENCH_TASK_DATABASE_URL` 指向专用 PostgreSQL、MySQL、Redis 或 Valkey 数据源。四种后端分别运行；Redis/Valkey 使用 AOF `always` 和 `noeviction`，持久化边界见 [存储合同](../capabilities/task/REDIS.md)。控制进程启动同一 binary 的 N 个普通 `kxed::App`，其中一个同时提交和执行任务。所有 N 使用相同 handler、Task API、数据源和单实例配置，先等待 Fabric 汇合，再预热和测量。

| 项目 | 固定负载和资源 | 通过条件 |
|---|---|---|
| D1 Normal | N=1/2/4/8/10；每轮 512 个 Task，每个执行 4,000,000 次整数计算；提交与结果等待最多 128 个在途 | 每个持久结果成功，sequence、总数和 checksum 正确，每个新增 App 都贡献结果 |
| D2 MapReduce | 每轮 16 个 root，每个产生 32 个相同 CPU 子任务；每个 root 全局在途上限为 8 | 子结果按提交顺序完整读取，512 个 child 的数量和 checksum 正确，16 个 root 的持久结果与成功计数完整；每个新增 App 至少完成 child 或成功协调 root，二者分别记录 |
| D3 扩容收益 | 每个 N 预热后各测 3 轮；每个 App 使用 1 个 Tokio runtime thread、8 个 Task 执行槽和默认 100ms 存储轮询间隔 | 每个 N>1 的 Normal 与 MapReduce 中位完成吞吐分别高于 N=1 |
| D4 资源与退出 | 每轮前后读取各 App 的 CPU、进程峰值 RSS 和 Task 指标 | 存储错误为 0，执行队列、running、root 和 child gauge 归零，全部 App 正常退出并回收 |
| D5 数据清理 | 每个 N 生成独立 namespace；成功和失败都先退出全部进程 | SQL 在事务中清理五张 Task 表的 namespace 记录；Redis/Valkey 分批清理该 namespace 的键；均查询确认剩余为 0 |

`TASK_CLUSTER` 保存全部 App PID、提交实例和具备 scheduling 资格的实例。`TASK_SAMPLE` 保存每轮的完成吞吐、结果延迟、checksum、执行进程的贡献和全部 App 的资源样本。N=1 必须由唯一 App 完成全部任务；N>1 的每个新增 App 必须贡献结果，提交实例承担接纳和结果读取，某轮可以没有完成 handler。Normal 必须完成计算，MapReduce 可以完成 child 或成功协调 root；root 数不加入 child/s，新增 App 两者都为 0 则 FAIL。只核对 child 的验证器会把独占 root 调度的实例误判为闲置，所以 root 协调单独计数。Normal 的 p50/p95 是单个任务从提交到持久结果的延迟；MapReduce 按 root 统计。`TASK_SCALE` 保存中位吞吐与 N=1 的比值。进程 CPU 样本包含框架和业务活动，RSS 是各 App 生命周期的高水位；控制进程和数据库资源另行记录。所有 App 共享宿主，N 增加同时增加 runtime 线程总数，D3 的比值用于这一固定配置与负载。

集群汇合后先取一秒无业务负载样本，`TASK_IDLE` 报告所有 App 的 CPU 合计和峰值 RSS。这一阶段仍运行 membership、持久领取和 Cron 轮询，用于检查增加实例后的空闲成本，不能视为纯 TCP 空闲连接成本。

资源读取使用 `getrusage(RUSAGE_SELF)`。macOS 的 RSS 单位为 byte，Linux 的 KiB 转换为 byte；单位依据 [XNU 的 rusage 实现](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_resource.c)、[Mach 类型定义](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/task_info.h)和 [Linux getrusage 文档](https://github.com/mkerrisk/man-pages/blob/master/man2/getrusage.2)。

Normal 另外报告 `phase_p50_p95_us`：`admission` 是 submit 调用耗时；`submit_to_handler` 从提交前到 handler 开始，包含接纳；`handler` 包含计算与协作调度的墙钟时间；`result_visibility` 从 handler 结束到提交端读回结果，包含持久结果提交和等待通知或轮询。后三段分解同宿主端到端等待，各阶段分位数不能直接相加。`KXED_BENCH_TASK_POLL_INTERVAL_MS` 仅供受控诊断，允许 1..=1000，默认 100；配置会写入 `TASK_CONFIG`，非默认间隔的结果不能混入默认基线。

每轮固定批次之后再测两种稳态模式。提交端在 1s 预热和默认 3s 的测量窗口内保持在途窗口满载，Normal 保持 128 个 Task，MapReduce 保持 16 个 root。计数方式如下：

- Normal 统计窗口内被提交端读回且通过校验的 Task。
- MapReduce 的 root 同步推进、成批完成，按 root 计数会随窗口边界整批跳变。它统计各进程在窗口开闭两个墙钟时刻的 child 成功数之差，root 延迟取全部已排空的 root。

窗口关闭后停止提交，排空并逐个校验全部已提交任务和参与规则；窗口内没有完成任何分区判为 FAIL。`TASK_SUSTAINED` 输出窗口吞吐、窗口 CPU 与各进程完成数。`TASK_SCALE` 同时输出固定批次与稳态的 N=1 比值，稳态比值为 `INFO`，不参与 D3 判定。`KXED_BENCH_TASK_SUSTAINED_MS` 可把窗口设为 500..=600000ms。`KXED_BENCH_TASK_EMIT=each` 让 mapper 逐个调用 `emit_child`，只用于对照默认的 `emit_children` 批量接纳。

`process_started` 和 `process_succeeded` 记录每轮各进程 Normal、Map 和 MapReduce 的实际开始与成功完成次数，来自计时区间外读取的公开指标。child 结果 PID 证明计算完成，root 成功计数证明协调工作完成；只开始而未成功的 root 不能证明参与。两者的数量分别校验，root 成功不能补足缺失的 child。分担失败时另输出 `TASK_DISTRIBUTION_SAMPLE`，保留完成账本及各进程前后资源、执行计数，随后按原规则清理进程和 namespace。

`./target/release/kxed-task-orchestrator --distribution-control` 固定 N=10，使用同一业务负载连续测量 20 轮 Normal 和 MapReduce。第 2 个 App 是唯一具备 scheduling 资格的实例，全部 App 保持 8 个执行槽，用于验证 root 协调位于非提交进程时的分担。子进程回报实际 scheduling 配置，控制进程逐个核对。它保留每轮结果、checksum、每个新增进程贡献和资源归零断言，首个失败处停止；通过输出 `TASK_DISTRIBUTION PASS`。该模式没有 N=1 对照，不替代 D3 扩容验收；`TASK_SCALE` 的 `baseline_nodes` 明确当前比值的基准实例数。

同一 binary 的 `--datasource-partition`（T-DS）是故障场景，流程与判据见 [故障与恢复场景](RELIABILITY.md#t-ds-task-数据源分区)；`--partition` 的注入与判定见 [benchmark README 的运行一节](../benchmark/README.md#运行)。

### 3.7 Event 分发、传播与监听者性能

`kxed-event-orchestrator` 启动同一 binary 的 N=1/2/4/8/10 个普通 `kxed::App`，每个进程固定 1 个 Tokio worker thread，主线程运行控制命令和发布 future，并声明两个独立的 `#[on]` 监听者。每个监听者验证完整载荷和唯一序号，只有完成回调才计入吞吐。载荷字段是 `Bytes`，CBOR 下按字节串编码，线上体积与标称载荷大小一致。Event 保持 bounded best-effort；`emit()` 返回成功不能证明远端或全部监听者收到，测试不重发失败的 publish。启动先核对 membership、连接数量和所有发布者的独立 Event 探针；连接建立早于准入状态传播，不能仅凭 socket 存在开始计时。

E 系列与 saturate 的 Event 驱动经 `kxed_event::EventService::emit` 直接发布，测的是 Event 分发与 Fabric 传播本身，不含应用写 `ctx.emit(..).await` 时 facade 多出的 future 装箱与 durable 订阅者查表；应用发布路径的成本由第 3.9 节的 S10 测量。

| 项目 | 固定负载与资源 | 通过条件 |
|---|---|---|
| E1 单发布者 | 每个 N 预热 128 个事件；64 B 和 1 KiB 载荷各 65,536 个事件，16 KiB 载荷 8,192 个事件；窗口 32，每种测 3 轮 | 每个进程的两个监听者都收到全部事件，重复、无效载荷和丢弃均为 0 |
| E2 多发布者 | 所有 App 同时发布 64 B 事件，每个发布者窗口 16；总数从 65,536 向下取整到 `16 × N` 的倍数，每种测 3 轮 | 每个监听者独立验证所有发布者的序号集合，不得用合计次数掩盖缺失监听者 |
| E3 慢监听者与容量 | 每个进程暂停第二个监听者，向第一个持续投递 512 个事件；分别使用 64 B 和 16 KiB 载荷 | 快监听者收到全部事件，慢监听者分别触发 item 或 byte 拒绝；释放后 `已处理 + drop = 期望回调数`，inflight bytes 归零 |
| E4 异常隔离 | 同一事件的一个监听者首次 panic，另一个正常；随后再发布一次 | 每个进程 panic 增加 1，健康监听者处理两次，发生过 panic 的监听者继续处理下一次 |
| E5 崩溃与重入 | N=2 中 SIGKILL 一个进程，存活进程处理 48 个事件，再启动替代进程 | 替代进程不重放离线期间的事件；成员和连接汇合后两个进程都处理新的 48 个事件 |
| E6 排空与资源 | 第二个监听者积压 64 个已接纳事件后退出每个 App | 每个监听者都完成 64 个回调，inflight bytes 归零，所有进程退出并回收；报告退出耗时 |
| E7 纯计算监听者 | N=1/2/4/8/10，单发布者窗口 32，预热 32 个事件后每轮发布 256 个，测 3 轮；每个进程的两个监听者各执行与 Task 相同的 4,000,000 次整数计算 | 每个监听者逐项验证结果与 sequence，checksum 和完成数准确，丢弃、重复、无效结果为 0；分别报告发布事件/s、完成计算/s、计算完成延迟、CPU 和 RSS |

E4 至 E6 是故障场景，本机放置即可判定，证据按可靠性登记在 [故障矩阵的进程与集群一节](FAULT-MATRIX.md#进程与集群)；E5 只在 N=2 时运行，只取故障场景的证据时设 `KXED_BENCH_EVENT_NODES=2`，健康轮次照常在这一档运行。

`EVENT_RESULT` 同时输出尝试、接纳、拒绝、完成回调、每个监听者计数、Event/s、callback/s、传播 p50/p95/p99、CPU 和 RSS。`publisher_p50_us` 按首个进程的监听样本统计，`remote_p50_us` 按其余进程统计；单发布者时分别对应发布端与远端，多发布者时仅表示观察进程分组。每个事件广播到 N 个进程会产生 `2 × N` 个回调；callback/s 增长不等同于发布吞吐增长。`EVENT_MEDIAN` 汇总 3 轮中位 callback/s，不预设广播吞吐随 N 线性增长的门槛。

测量时间包含控制进程的有界窗口调度、IPC 和等待全部监听者完成，因此是该驱动负载的端到端吞吐。App 内的等待命令只在监听者计数达到窗口目标或出现无效、重复回调时被唤醒；逐回调唤醒会让主线程在 1 vCPU 上抢占 Tokio worker，测到的是驱动而不是 Event。传播延迟从构造事件前的同宿主 Unix 时间算到监听者接收，不含之后的载荷校验耗时；CPU 包含完整校验和监听账本。CPU 和 RSS 合计只含 App，RSS 是生命周期峰值；控制进程另计。健康负载不故意填满队列，E3 独立记录过载损失。进程重启不证明网络分区或可靠投递；必须重试的业务落库使用持久 Task。

E7 与 D1/D2 复用 `benchmark/src/cpu.rs` 的计算内核，每次计算分 64 段协作让出 Tokio 执行权，没有 sleep、业务数据库访问或额外计算线程。预期结果在计时窗口外生成，监听者完成计算并核验后才计数。`completion_p50_us`、`completion_p95_us`、`completion_p99_us` 包含排队、传播和计算；传播延迟仍单独报告。Event 是广播，256 个事件在 N 个进程上触发 `512 × N` 次计算；Task 的 512 次计算由 N 个进程分担。两者的总工作量不同，不能用相同发布数或 callback 数直接比较扩容倍数。

### 3.8 实例放置与单实例基线

全部 benchmark binary 只接受 release 构建，debug 构建启动即以退出码 2 结束。多进程 binary 通过 `KXED_BENCH_LAUNCHER` 选择本机、docker 或 ssh 放置；各放置的变量、固定端口、共享目录与 ssh 前提见 [benchmark README 的实例放置](../benchmark/README.md#实例放置)。

本机与 docker 放置的倍率受回环与核数约束，第 3.9 节的 N=1 下限与 N=10 倍率下限只在 ssh 多机放置的参照画像上判定，其余放置按实测值报告。ssh 放置的测量前提是 binary 分发之后、第一项测量之前在全部测试机与控制机上清一次页缓存，没有这一步的记录与之后的记录不可直接比较，做法见同一节。

`kxed-gates --single-process` 只运行 B 与 F，不运行容量 sweep。多台同规格机器可以同时各运行一次，以平均值作为单实例指标，并同时报告最小值与最大值。这种聚合只适用于不共享外部资源的负载；共享数据源的 D 门禁不能这样做，多个单实例同时运行会改变数据库负载。

### 3.9 性能面

`kxed-surfaces` 测量第 3.1 至 3.7 节未覆盖的面。每个 worker 进程在自己的 multi-thread runtime 上同时运行服务端与客户端。每条客户端串行执行操作并校验结果：回显按序号逐字节比对，扇出要求全部订阅者收到同一序号，插件读回自己刚写入的值。

| ID | 面 | 一次操作 | 每进程客户端 | 外部对照 |
|---|---|---|---|---|
| S1 | Fabric 本机 ask | `Dest::Local` 上一次 8B ask，回复逐字节等于请求；`Busy`/`Overloaded` 记为有界拒绝 | 16 | 单个消费任务上的 bounded `mpsc` 加 `oneshot` |
| S2 | Fabric session ask | 同进程两个 Fabric 经回环 TCP session 做 64B ask，回复逐字节等于请求；16 条客户端共用一条 session | 16 | S7 的裸 `TcpListener` 长度前缀 echo，每条客户端一条连接 |
| S3 | HTTP GET | keep-alive 连接上一次 GET，校验 200、`Content-Length: 2` 与 body `ok` | 16 | 同一 Router 的裸 `axum::serve` |
| S4 | HTTP 鉴权链 | 带登录 cookie 的 GET，经 session 读取、认证记录复查与路径授权；每条连接建立时先 `POST /login` 一次 | 16 | 同一授权策略下的 JWT bearer（`jwt`）与不装鉴权的 kxed（`plain`） |
| S5 | WebSocket echo | 64B 二进制帧往返 | 16 | axum `WebSocketUpgrade`，读缓冲与 kxed 同为 8 KiB |
| S6 | WebSocket topic 扇出 | 发布一条 64B 消息，16 个订阅连接全部收到 | 4 组 | axum 加 `tokio::sync::broadcast`，读缓冲与 kxed 同为 8 KiB |
| S7 | 业务 TCP echo | 64B 长度前缀帧往返 | 16 | 裸 `TcpListener` |
| S8 | 业务 UDP echo | 64B 数据报往返，1s 未回即错误 | 16 | 裸 `UdpSocket` |
| S9 | Presence push 与 route | 经一条连接触发向另一条连接的 uid push，目标连接收到 | 16 | 无 |
| S10 | Event 本机投递 | `emit` 一个带客户端 id 与序号的事件，本进程 `#[on]` listener 把序号交回该客户端并校验；`Busy` 记为有界拒绝 | 16 | 单个消费任务的 bounded `mpsc` 代替 Event 分发，回送路径相同 |
| S11 | Task 提交与结果 | 提交一个 Normal Task 并等待结果，结果等于输入序号；`AdmissionTimeout` 记为有界拒绝。kxed 是默认 SQLite 文件持久化（WAL、FULL），配置与 F1d 相同 | 16 | 显式内存 TaskService，`result_ttl=1s`、`result_items=262144` |
| S12 | Task 共享存储 | 与 S11 相同的提交与结果；kxed 为 PostgreSQL，另测 MySQL 与 Valkey，三者的连接串分别由 `KXED_BENCH_SURFACES_TASK_PG_URL`、`KXED_BENCH_SURFACES_TASK_MYSQL_URL`、`KXED_BENCH_SURFACES_TASK_VALKEY_URL` 给出，缺任一项时 S12 在 setup 失败；存储连接数取默认 4；每个进程独立 namespace，只共享数据库实例 | 16 | 无外部对照，三种后端互比 |
| S12b | Task 共享存储 TiDB | 与 S12 相同的负载与配置，后端为 `KXED_BENCH_SURFACES_TASK_TIDB_URL` 指向的 TiDB，缺少时在 setup 失败；单独成面使 TiDB 自己的 2 倍过载与恢复也被判定 | 16 | 无外部对照，与 S12 的 MySQL 对比 |
| S13 | Resident 调用 | 对本客户端独占 id 的一次 call，回复值严格递增 | 16 | 无 |
| S15 | dispatch 调用 | 调用一个 `#[dispatch]` 回显函数，回复序号等于请求；503 记为有界拒绝 | 16 | `tokio::spawn` 后等待 JoinHandle |
| S16 | Livecell 事件往返 | 一次 click event 到 morph 回执，校验计数值；附报每事件回执字节与每 page 内存 | 16 | 无 |
| S17 | cache 插件 | 自有 key 的 64B insert 后 get | 16 | 直接使用 moka，另起与插件相同的 300ms 周期 maintenance |
| S18 | redis 插件 | 自有 key 的 64B SET 后 GET | 16 | 直接使用 fred，池大小相同 |
| S19 | seaorm 插件 | SQLite WAL 上按主键 upsert 后 select | 16 | 直接使用 sea-orm，池大小与 pragma 相同 |
| S23 | search 插件 | 每进程 5000 行文档（`tenant_id`、`category`、`title`、`views`）建在独立表或索引前缀下；租户 1 内单词检索取第一页 20 条，每第 8 次改为按 `category` 分组计数取前 10；kxed 为 `DatabaseEngine` 查 `KXED_BENCH_SURFACES_SEARCH_PG_URL` 指向的 PostgreSQL，连接池 4；`Unavailable` 记为有界拒绝；缺任一连接串时在 setup 失败 | 16 | Meilisearch（`KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_URL`、`_KEY`）、Typesense（`KXED_BENCH_SURFACES_SEARCH_TYPESENSE_URL`、`_KEY`）、ClickHouse（`KXED_BENCH_SURFACES_SEARCH_CLICKHOUSE_URL`），同数据同请求，均经 `plugins/search` 对应引擎；PostgreSQL 的检索表达式无法建 GIN 索引，kxed 模式是全表扫描 |
| S24 | Fly Resource 表格事件 | Fly Panel 下一页 Resource 列表（进程内 600 行、5 列、3 列可排序、状态筛选、每页 25 行），每条客户端依次发排序、翻页、筛选三种字段更新之一；查询变化后列表页把查询写回 URL，runtime 导航重挂并整页渲染。校验回执无错误、导航地址带本次参数、morph 含数据行；附报每种事件的服务端耗时与回执字节 | 16 | 无 |
| S25 | HTTP 请求体 | keep-alive 连接上一次 `POST /ingest`，请求体是 4096 B 的 JSON（`Content-Type: application/json`），handler 读完整个请求体并校验长度后返回 `ok`；校验同 S3。kxed 的请求体经 LIMITS 的在途请求体预算逐帧计量并在请求结束时归还 | 16 | 同一 handler 的裸 `axum::serve` |

kxed 的 WebSocket 升级把 tungstenite 读缓冲设为 8 KiB（`crates/kxed/src/protocol/ws/mod.rs` 的 `WEBSOCKET_READ_BUFFER`）。S5、S6 与 S20、S22 的 axum 对照用 `benchmark/src/lib.rs` 里同值的常量，比值与每连接内存只反映框架差异。读缓冲不同时差异不只在框架：`ca70bcb7` 的 S16 profile 里 tungstenite 把默认 128 KiB 读缓冲 resize 后再读 socket，memset 占 3.07%（[记录](verification/2026-10-08-aws-s4-s16-profile.md#s16)）。

每个面依次测 `KXED_BENCH_SURFACES_N` 的每个档位，每档每个模式重复 3 次，偶数轮倒序运行各模式。每次预热 300ms、测量 3s。聚合吞吐是各进程完成数之和除以最慢进程的耗时，与第 3.3 节 C 门禁口径一致；N 倍率只衡量主机总容量，不代表单个实体的扩展。分位延迟合并全部进程的对数直方图（每档 5%），报告 p50、p99 与 p999。

2 倍过载在 N=1 上运行：客户端数翻倍，以 N=1 kxed 吞吐中位数的 2 倍作为开环总速率，均分到各客户端的计划时刻发送。延迟从计划时刻起算，落后的计划不跳过，窗口结束时未发出的计划计为 missed。过载窗口后暂停 500ms，再以闭环运行 1s 测恢复吞吐。过载阶段与容量一样跑 repetitions 轮（默认 3），每轮输出一行带 `repetition` 字段的 `SURFACE_OVERLOAD`，下面的 goodput 与恢复判据都按各轮中位数判定，单轮的抖动不决定结论。

判定 PASS 需同时满足以下条件：

- 基线阶段每个进程都有完成，没有错误，也没有有界拒绝。基线负载低于各面上限，出现拒绝说明上限或驱动有误。
- 过载阶段与恢复阶段没有错误。显式有界拒绝（Busy、Overloaded、连接池获取超时）允许出现并单独报告。
- 过载 goodput 不低于容量的 50%，即过载不引起吞吐塌缩。
- 恢复吞吐不低于容量的 80%。
- ssh 多机放置下，下表各面的 N=1 kxed 吞吐中位数不低于下限，N=10 聚合吞吐与 N=1 之比不低于倍率下限。

| ID | N=1 下限 | N=10 倍率下限 | 基线（N=1，N=10 倍率） |
|---|---|---|---|
| S4 | 32,000/s | 9.0 | 40,555/s，10.23 |
| S5 | 59,000/s | 9.0 | 74,453/s，9.62 |
| S6 | 3,400/s | 7.0 | 4,265/s，8.00 |
| S7 | 89,000/s | 9.0 | 111,402/s，10.10 |
| S8 | 133,000/s | 9.0 | 166,688/s，10.00 |
| S9 | 49,000/s | 9.0 | 61,316/s，10.09 |
| S13 | 290,000/s | 9.0 | 362,427/s，9.96 |
| S16 | 21,000/s | 9.0 | 26,908/s，9.85 |
| S17 | 330,000/s | 9.0 | 413,039/s，9.99 |
| S18 | 14,000/s | 3.0 | 20,303/s，3.52 |
| S19 | 18,000/s | 9.0 | 23,007/s，10.00 |

基线是 2026-09-29 在 AWS c7gd.medium 10 台 ssh 放置上对 `bcbec996` 的一次运行（[记录](verification/2026-09-29-surfaces-aws.md)），是下限的依据，不随版本刷新。各 revision 是否达到门槛只看以该 revision 命名的记录，尚未达到的下限登记在 [已知问题](KNOWN-ISSUES.md) 的 `s4-floor`、`s9-floor` 与 `livecell-s16-residual-cost`。N=1 下限取基线的 80%，覆盖同型号实例之间与轮次之间的波动。S18 的三轮 N=1 在 17,802/s 到 22,290/s 之间，下限取基线的约 70%。

倍率下限取 9.0，低于实测最小值 9.62。S6 与 S18 例外：

- S6 每条消息扇出到 16 条连接，N=10 时 kxed 与 axum 对照同样只到 8.00 与 7.45，下限取 7.0。
- S18 的全部进程共用一个 `appendfsync always` 的 Redis，N=10 时 fred 对照同样只到 3.35，倍率反映的是外部服务上限，下限取 3.0。

本机与 docker 放置的倍率受回环与核数约束，这些门槛只在 ssh 放置下判定，其余吞吐、倍率与 p99 按验收记录中的实测值报告。S1、S2、S3、S10、S11、S12、S12b、S15、S23 与 S25 没有 N=1 下限与倍率下限，只按上面前四条判据判定；S20、S21、S22 与 S24 另有下文的判据。

S24 另有每事件成本上限，由 `benchmark/src/bin/surfaces/budgets.rs` 判定。判定值是 N=1 kxed 各轮 worker 报告值的中位数，逐项输出 `SURFACE_BUDGET`。服务端耗时从 `LivecellRuntime::decode_command` 解码开始，经 `LivecellRuntime::handle_decoded`（含回执编码）结束，含导航重挂、列表取数、逐行权限与整页渲染，不含 WebSocket 帧收发；它是 16 条客户端并发时的平均值，包含排队等 CPU 的时间。字节是编码后回执的长度。每次事件都改变查询，列表页把查询写回 URL，runtime 导航到新 page 并回送整页 HTML，所以三种事件的回执大小相近。

| 项 | 上限 | 基线（3 次中位数） | 判定范围 |
|---|---|---|---|
| 排序服务端耗时 | 10,500µs | 5,515µs（5,366-5,712） | 本机放置、校准画像 |
| 翻页服务端耗时 | 10,500µs | 5,483µs（5,350-5,697） | 本机放置、校准画像 |
| 筛选服务端耗时 | 10,500µs | 5,496µs（5,345-5,764） | 本机放置、校准画像 |
| 排序回执字节 | 101,600 B | 92,358 B | 任何放置 |
| 翻页回执字节 | 104,400 B | 94,869 B | 任何放置 |
| 筛选回执字节 | 101,700 B | 92,432 B | 任何放置 |

耗时基线是本机 macOS（Mac17,6，18 逻辑核）上按 `decode_command` 加 `handle_decoded` 计时的连续 3 次 `MALLOC_ARENA_MAX=2 kxed-surfaces S24`，表中取 3 次的中位数，括号内是 3 次的范围；字节基线取最近 3 份工作区干净的 verify-all 记录里 `bench` 阶段 `kxed-surfaces` N=1 输出的中位数，没有 3 份时取本机连续 3 次 `KXED_BENCH_SURFACES_N=1 KXED_BENCH_SURFACES_SECS=2 KXED_BENCH_LAUNCHER=local kxed-surfaces S24` 的中位数。样本、主机负载与上一版上限的推导见 [`82389240` 校准记录](verification/2026-10-09-82389240-s24-s25-calibration.md)。

当前字节基线取自 `bd60e269` 上本机连续 3 次运行（排序 92,318 至 92,368 B，翻页 94,826 至 94,879 B，筛选 92,430 至 92,432 B）；此前最近 3 份带 bench 阶段的 verify-all 记录（`d6784d5e`、`d12a3841`、`ca70bcb7`，排序 70,672 至 71,145 B）都早于下面的字节增长，不能代表当前渲染。比上一版基线多约 21.7 KB，逐项对比回执 HTML 的来源都是功能新增，没有重复输出或整页替代局部 morph：列表、新建与行内链接带 `return_to` 回到原查询（`e0544ac7`，每页约 130 个链接，约 8 KB），断线提示条（`035509e5`），折叠侧栏导航项的 Tooltip（`e4f38c28`），主题切换改为带图标的分段控件（`0e825949`），行操作列固定在行尾，每个行动作格带固定列 class 与偏移样式（`d10fc05d`、`501337f8`，约 2.8 KB）。

- 字节由渲染结果决定，与硬件无关，上限取基线加 10%，任何放置都判定。回执超限说明列表页渲染或导航回执变大了。
- 耗时上限取基线的 2 倍，向上取到 500µs。当前基线在高负载主机上测得，按 2 倍规则会放宽到 11,000 至 11,500µs，上限保持 10,500µs（基线的 1.9 倍），放宽要等低负载下的干净 HEAD 样本。
- 耗时上限是校准画像上的绝对值，只在本机放置、画像与校准画像一致时判定。校准画像是 macOS、arm64、机型 `Mac17,6`（Apple M5 Max）、18 逻辑核，取自 `kxed-surfaces` 输出的 `SURFACES_HOST` 行（机型来自 macOS `sysctl hw.model` 或 Linux DMI `product_name`，核数来自 `available_parallelism`），定义在 `budgets.rs` 的 `TIME_REFERENCE`；操作系统、架构、机型或核数任一项不同都记 UNKNOWN，同为 Apple Silicon 的其他机型也一样。换校准主机时按本节口径重测基线并同时改这个常量。AWS 1 vCPU 上的服务端耗时登记在 [已知问题](KNOWN-ISSUES.md#s24-aws-1vcpu) 的 S24 一行。S24 没有 AWS N=1 下限，不在上面的下限表里。

S16 用同一机制守卫事件往返的回退，判定值同样是 N=1 kxed 各轮的中位数：

| 项 | 上限 | 依据 | 判定范围 |
|---|---|---|---|
| 每操作进程 CPU（`cpu_us_per_op`） | 72.6µs | 回退期间的 revision 为 86.6 至 88.1µs；工作区干净的 `87ebe624` 连续 3 次 perf-smoke 为 60.85、69.23、59.20µs，中位数 60.85µs（[校准记录](verification/2026-10-09-87ebe624-perf-smoke-calibration.md#s16-预算)） | 本机放置、校准画像 |
| 每事件回执字节（`morph_bytes_per_event`） | 359 B | 全部 revision 为 326 至 327 B，上限取加 10% | 任何放置 |

每操作 CPU 是测量窗口内的进程 CPU 除以完成数，S16 的客户端在同一进程，所以含客户端收发帧。主机重负载时这个值会升高，perf-smoke 因此在 S16 预算首次 FAIL 时只复跑 S16 一次，以复跑结果判定；回退期间的 86.6µs 一级两次都会超限。上限取实测中位数 60.85µs 与回退下沿 86.6µs 的几何中点（约 72.6µs），是基线的约 1.19 倍；负载样本与复跑口径见 [`87ebe624` 校准记录](verification/2026-10-09-87ebe624-perf-smoke-calibration.md)。

72.6µs 放过 `4a0a9df6` 的 71.1µs 那一级：上限要低于 71.1µs 才拦得住它，而校准时负载下已测到离它不到 3% 的样本，上限压到这一带时负载会让首轮与复跑都超限。这一级回退只能靠 [已知问题](KNOWN-ISSUES.md) 的 `livecell-s16-residual-cost` 与 AWS 参考环境的 S16 N=1 下限发现，冒烟拦的是 86.6µs 一级，以及比基线高约 19% 以上的回退。回退区间的二分数据见 [2026-10-06 `cc4cbfa9` 记录](verification/2026-10-06-cc4cbfa9-local.md)。

S20 测进程成本，命令为 `kxed-surfaces S20`，只在本机放置下运行。kxed 模式是带 `/cost` 路由和空闲 WebSocket 路由的默认 App。同一 binary 里 S11 声明了一个持久 Task kind，所以这个 App 装配了默认 SQLite 存储的 TaskService 和它的空闲扫描。对照是单 listener 的 axum。每个被测服务都是独立子进程，客户端留在测量进程内，因此内存差只计入服务端。每个模式依次测以下各项：

- 启动 5 次，报告从 `main` 入口到监听就绪的中位数，以及从 spawn 到就绪的中位数。
- 静置 5s 后，报告空闲 RSS 与描述符数，并报告随后 10s 窗口内的 CPU 占比。
- 建立 1000 条空闲 WebSocket 连接，静置 2s，以 RSS 增量除以连接数作为每连接内存。
- 同时启动 10 个进程，报告就绪中位数、静置后的 RSS 总和，以及总和与 10 倍单进程空闲 RSS 之比。

判定 PASS 的条件是：子进程都能就绪、正常退出、测量请求成功，并且 kxed 模式不超过下表上限。axum 对照与描述符数只报告。

| 项 | kxed 上限 | 基线（3 次） |
|---|---|---|
| `main` 到就绪中位数 | 400ms | 202.9-203.0ms |
| 空闲 RSS | 10 MiB | 7,143,976-7,258,664 B |
| 空闲 10s CPU 占比 | 3% | 1.10%-1.19% |
| 每条空闲 WebSocket 的 RSS 增量 | 192 KiB | 142,508-142,557 B |
| 10 进程 RSS 总和与 10 倍单进程之比 | 1.2 | 0.983-1.003 |

基线是 2026-09-29 本机 macOS（Apple M5 Max）在 `77b504c7` 上的 3 次运行（[记录](verification/2026-09-29-cost-local.md)）。

空闲 RSS 与每条空闲 WebSocket 的 RSS 增量这两项的上限按 macOS `phys_footprint` 口径设定，只在 macOS 上判定。Linux 上同一测量取 `/proc/self/statm` 的 RSS，包含共享库常驻页，与 `phys_footprint` 不可比，这两项只报告，其余三项照常判定。

- 就绪约 200ms 来自 Prometheus recorder 构造时的 `quanta` 时钟校准，它在 Apple Silicon 上跑满 200ms 上限，上限取约 2 倍。
- 空闲 RSS 上限在最大基线上留约 40% 余量，每连接内存与内存比各留约 35% 与 20%。
- 空闲 CPU 上限取基线的约 2.5 倍。`f7bec0c8` 上是 0.55%，本基线已翻倍，比例低的量在轮次与主机之间波动更大。

S21 是混合负载 soak，命令为 `kxed-surfaces soak`。`KXED_BENCH_SURFACES_SOAK_HOSTS` 台主机中的每一台都为 S4、S5、S6、S7、S8、S9、S10、S11、S13、S16、S17 各起一个 worker 进程，同时以开环速率施压。每个面的总速率约为 AWS N=1 容量的 1.5%，写在 `benchmark/src/bin/surfaces/soak/mod.rs` 的 `MIX` 表里。开环发送每次都要等定时器，单次开销高于闭环，11 个面在 c7gd.medium 上合计约占 70% CPU。每个 worker 的拉起间隔 50ms，并按面轮转主机，避免同一主机上的 ssh 握手超过 sshd `MaxStartups`。`KXED_BENCH_SURFACES_SOAK_SECS` 是总时长，默认 7200s。`KXED_BENCH_SURFACES_SOAK_WINDOW_SECS` 是采样窗口，默认 60s。每个窗口报告完成数、有界拒绝、错误、missed、p99、RSS、描述符数与线程数。最后一个窗口后，worker 丢弃客户端并停服，静置 15s 后再采样一次。

每个 worker 同时满足以下条件判定 PASS：

- 报告的窗口数等于预期，进程退出码为 0，stderr 中没有 WARN 或 ERROR 级别的日志。窗口指标只覆盖被测操作，同一 App 里其他组件的持续故障只体现在日志里。
- 每个窗口都有完成，没有错误和有界拒绝。missed 不超过客户端数加 50ms 的计划量，即截止时每条客户端最多一个在途计划，加上一次调度延迟。
- 最后四分之一窗口的 RSS 峰值不超过第二个四分之一窗口峰值的 110% 加 4 MiB。第一个四分之一是预热，不参与比较。
- 第一个四分之一之后，描述符峰值不超过第一个四分之一的峰值，线程峰值最多高 4 个。
- 最后四分之一窗口 p99 的中位数不超过第二个四分之一的 2 倍。
- 停服后描述符数不超过建服前，线程数最多高 4 个。4 个线程的余量对应 tokio blocking pool 空闲线程 10s 后才退出。

参照运行是 2026-09-30 AWS 10 台 c7gd.medium 上 `0a5057d6` 的一次 2 小时运行（[记录](verification/2026-09-30-soak-aws.md)）。漂移上限与余量不是从这次数据收紧得到的，而是泄漏与发送落后的判定线：2 小时内 10% 的 RSS 增长或 p99 翻倍都应报告。

S22 测 browser runtime，命令为 `kxed-livecell-browser`。它启动 headless Chrome，经 DevTools 协议打开一个 Livecell 计数器页，同一 profile 连续加载 3 次，第一次是冷缓存。每次加载报告 `livecell:connected` 与 DOMContentLoaded 相对导航起点的时间，以及 Resource Timing 给出的 runtime.js 传输与解码字节。随后在页面里执行 50 次预热和 1000 次点击。每次点击前随机等待 0 至 17ms，使点击均匀落在帧内各相位。报告点击到计数文本在 DOM 中变为预期值的延迟，以及 `kxed:morph.updating` 到 `kxed:morph.updated` 的 morph 耗时。runtime 在下一个动画帧提交 morph，所以 DOM 延迟包含最多一帧的对齐等待；有 vsync 时浏览器只在帧边界绘制，立即写入 DOM 也要等到同一帧才可见。对照是同一页面对 axum WebSocket echo 的 64B 往返。每次点击都得到预期值、没有 `livecell:error` 且浏览器正常退出，判定 PASS；延迟与体积只报告。`KXED_BROWSER_CHROME` 指定浏览器可执行文件。

S22 的体积与 morph 耗时在功能门禁 `browser-regression`（`plugins/livecell/engine/e2e/interactions.test.mjs`）里有固定预算：未压缩 `plugins/livecell/engine/assets/runtime.js` 不超过 143,000 B（约 140 KiB）；计数页 200 次点击里，每次点击的 morph 之后用同一段 HTML 连续直接调 20 次 `Alpine.morph`，取均值作这次的空 morph 基线（单次空 morph 短于页面上 `performance.now` 的计时粒度，累计后再除才不被取整左右），两组各去掉最慢的一成后取均值，morph 不超过基线的 8 倍；用例通过与失败时都打印一行 `MORPH_RATIO <比值> limit 8 p99 <毫秒>`，绝对 p99 只报告。页面另加载 vendor 的 Alpine CSP 构建与 Morph，两者是上游发布物，不计入 runtime 预算。Alpine CSP 构建每次求值都重新解析表达式，morph 预算的余量以 `browser-regression` 的实测为准。体积是产物文件的字节数，可用 `wc -c plugins/livecell/engine/assets/runtime.js` 取得，与测试里 `readFileSync(...).length` 一致。实测字节数与 morph p99 属于运行结果，保存在验收记录（首次基线见[记录](verification/2026-09-29-browser-local.md)），本文不维护。

体积预算是产物的回归线，取值使产物不超过预算的 92%，约 8% 的余量足够区分重复 helper 或误打进的依赖这类非功能膨胀。逼近时先检查 runtime 的改动：用 source map 按源模块统计字节，删掉重复代码；有产品依据才按同一比例重设预算，并在当轮验收记录里写明新增模块与字节数。morph 判据取比值而不是绝对毫秒：本机负载高时绝对 p99 会成倍拉长，而且与改动无关（load average 9 到 13 下的实测见[命名第 g 批记录](verification/2026-10-17-75a1d674-naming-g.md)）。两组在同一页交替采样，截尾均值不随单次调度停顿跳动，但负载对分子分母的拉长并不相同。

8 倍是在单次计时的基线下定的：[命名第 h 批](verification/2026-10-17-0b371a0c-naming-h.md#runtime-体积与-morph-比值)在 load average 7.8 到 16.8 下 7 次运行的比值是 2.91 至 5.85，取最大值再留约 1.37 倍余量。基线改为 20 次累计后，[第 i 批合入](verification/2026-10-17-bc12a8f2-naming-i-merge.md#runtime-体积与-morph-比值)在 load average 5.4 到 7.5 下 3 次是 5.76 至 6.13，[第 i 批集成](verification/2026-10-17-58cf2f45-naming-i.md#结果)的完整 gate 一次是 6.05，[第 j 批集成](verification/2026-10-17-fe36c15b-naming-j.md#结果)的完整 gate 一次是 5.98，[第 k 批集成](verification/2026-10-18-1e886bc9-naming-k.md#结果)的修复前首轮与最终 gate 各一次是 5.70 与 6.29，[第 l 批集成](verification/2026-10-18-17bb7bee-naming-l.md#结果)的首轮与走查修复后重跑各一次是 5.44 与 5.53，[第 m 批集成](verification/2026-10-18-f9848c3a-naming-m.md#结果)的首轮与走查修复后重跑各一次是 6.01 与 6.11，[第 n 与 o 批合并后集成](verification/2026-10-18-431b021c-naming-no.md#结果)的完整 gate 一次是 7.05，[第 p 批集成](verification/2026-10-18-e0544ac7-naming-p.md#结果)的首轮、用例修复后与最终重跑各一次是 7.00、6.19 与 6.55，空闲主机上还没有读数。拦截灵敏度随当时的比值变化：按新基线的这 15 次读数，比值在 7.05 时 runtime 的 morph 路径慢约 13% 即超限，在 5.44 时慢约 47% 超限，余量约 1.13 倍；负载更高时比值若继续升高，余量还会缩小。待补的空闲读数与负载 9 以上的 10 次连跑登记在 [KNOWN-ISSUES](KNOWN-ISSUES.md)，比值逼近 8 倍时按那里写的条件重定倍数。比值超限时先查 runtime 的 morph 路径（leaving 保留、morph 钩子、field store 失效）有没有改动，再看主机负载。

### 3.10 perf-smoke

`cargo xtask perf-smoke` 是本机可判定的短时性能冒烟，是 `cargo xtask release` 的最后一步，也可以单独运行；它不进日常 gate。它以 release 构建 `kxed-gates` 与 `kxed-surfaces`，依次运行 3 次 `kxed-gates --single-process`、一次 `kxed-gates --channel-control 16384 32`（第 3.1 节的通道对照，只取 16KiB、窗口 32 这一组，每轮 500ms、3 轮交替），以及 N=1 下的 S1、S2、S3、S4、S5、S7、S9、S10、S13、S15、S16、S25（每面 2 s、3 次），全程约 14 分钟。

`kxed-gates` 失败时把每条失败分两类打印：吞吐与时延的数值门槛（B1、B3 下限，B4 `Busy` 时延，F1、F1d、F2、F3 吞吐下限，F2 到期时延，基线回退）打 `FAIL_RATE`；结果、计数、顺序与准入不对（B2、B4 信用、B4b、已取消的延时 Task 被执行、完成数或校验和不符、MapReduce 顺序与在途上限、framework 指标计数、存储错误、容量 sweep）打 `FAIL_CONTRACT`。冒烟只对 `FAIL_RATE` 按 3 次中多数通过判定，与 B 系列比值取 3 次中位数同一口径：主机瞬时停顿只拖垮一次，稳定的吞吐回退每次都失败。`FAIL_CONTRACT` 出现一次即 FAIL，竞态类缺陷可能 3 次里只现一次，不能表决掉；非零退出却没有任何分类行（崩溃、被杀）也按合同失败处理。放宽为多数通过的样本见 [perf-smoke 校准记录](verification/2026-10-07-a7edde7c-perf-smoke-calibration.md)；放宽之后稳定回退仍判 FAIL 由 `judge_tests.rs` 注入的样本证明，真实运行上的反例登记在 [已知问题](KNOWN-ISSUES.md#perf-smoke-counterexamples)。

S16 没有对照实现，按第 3.9 节的每事件预算判定，缺少 `SURFACE_BUDGET` 或任一项 FAIL 都算失败；首次运行的 `SURFACE_FAIL` 全部来自 S16 的预算超限行（`<key> median X exceeds the Y ceiling`）或任一面的过载恢复行（`overload: median recovery ...`）时，只把出问题的面复跑一次，以复跑结果判定；过载恢复只看撤负载后 1s 的闭环窗口，共享主机的瞬时负载足以让单个窗口低于容量的 80%（[`5acc4b23` 的 S5](verification/2026-10-08-5acc4b23-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) 与 [`ce0ccf10` 校准第 1 次的 S10](verification/2026-10-08-ce0ccf10-perf-smoke-calibration.md#第-1-次的-s10-过载恢复)），真实的恢复回退两次都会失败；还有其他面的 `SURFACE_FAIL` 时不复跑，S16 自身的 `errors=`、`setup:`、`overload rep=` 错误、缺 `SURFACE_BUDGET` 行，以及任一面的 `overload: median goodput ... fell below half` 同样不复跑。每个被复跑的面在判定明细里记一行 `INFO rerun <面>`，内容是首轮的 `SURFACE_FAIL` 原因；比值仍取首轮的 `kxed-surfaces` 输出，复跑只决定 `SURFACES PASS` 与 S16 预算两项；每操作 CPU 在校准画像以外的主机上记 UNKNOWN，这时 S16 只判回执字节，冒烟结论为 `PERF_SMOKE UNKNOWN`。

判定只看同一轮里的比值。对照比值的分子分母在同一台机器上测，机器快慢同时作用于两边；S9、S13 没有对照实现，按 B0 归一，B0 是单线程往返而面用多条客户端，比值随核数与芯片变化，只在校准画像上成立：

| 比值 | 定义 | 上限 |
|---|---|---:|
| B1、B2、B3、F1 | 同进程裸 tokio 往返速率（B0 `host_round_trip`）/ kxed 对应速率，取 3 次 `kxed-gates` 的中位数 | B1 0.0437、B2 1.710、B3 0.0900、F1 0.824 |
| F1d | 同一次运行的 F1 内存 Task 速率 / F1d 默认 SQLite 持久 Task 速率（WAL、FULL），取 3 次中位数 | 98.9 |
| S2-16K | 裸 TCP echo / Fabric session ask 的往返速率，16KiB、窗口 32，各取 3 轮中位数 | 2.303 |
| S1、S2、S3、S5、S7、S10、S15、S25 | 对照实现 / kxed 的 `ratio_vs_kxed` | S1 8.121、S2 1.615、S3 1.933、S5 1.445、S7 1.466、S10 1.846、S15 4.081、S25 1.576 |
| S4-plain | 不装鉴权的 kxed（`plain`）/ 带 session、认证复查与路径授权的 kxed，`ratio_vs_kxed`；S4 的 `jwt` 对照不判定 | 1.588 |
| S9、S13 | 3 次 `kxed-gates` 的 B0 `host_round_trip` 中位数 / 该面 N=1 kxed 吞吐中位数 | S9 2.681、S13 0.421 |

比值越大说明 kxed 越慢。上限定义在 `tools/xtask/src/perf_smoke/verdict.rs`，取校准画像主机上工作区干净的 `0c223554` 连续 3 次 perf-smoke，并与上一锚点 `87ebe624` 同机交替对照：

- B2、B3、F1d、S2-16K、S4-plain、S5、S10、S15 取 `0c223554` 3 次的中位数乘 1.5，S3 取 3 次的最大值乘 1.5。
- B1、F1、S13 保持 `87ebe624` 校准时的上限：这三项按 B0 归一，`0c223554` 一侧的 B0 偏低，按它重定会收紧到已知单次样本之下。
- S9 取 `87ebe624` 3 次的最大值乘 1.5，S2 保持引入时 3 次的最大值乘 1.5：两者都出现过单次负载离群，中位数乘 1.5 会让单次 perf-smoke 误报。
- S1、S7、S25 按中位数规则会放宽，按下面的重定规则保持原上限。
- 每一项的上限都至少比已知单次样本高 10%，`tools/xtask/src/perf_smoke/tests/mod.rs` 按这个余量核对。

各次原始值、中位数、锚点对照与负载条件见 [2026-10-10 校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md)，上一轮见 [`87ebe624` 校准记录](verification/2026-10-09-87ebe624-perf-smoke-calibration.md)。

校准画像是校准记录里的主机：macOS、arm64、机型 `Mac17,6`（Apple M5 Max）、18 逻辑核。冒烟从 `kxed-surfaces` 输出的 `SURFACES_HOST` 行读画像（机型取自 macOS `sysctl hw.model` 或 Linux DMI `product_name`，核数取自 `available_parallelism`），在判定明细的第一行记 `INFO machine profile`，与 `tools/xtask/src/perf_smoke/profile.rs` 的 `CALIBRATED` 比对。受画像约束的项有三类：S9、S13 的 B0 归一比值由冒烟按 `CALIBRATED` 核对，第 3.9 节 S16 的每操作 CPU 与 S24 的三项服务端耗时由 `kxed-surfaces` 按 `budgets.rs` 的 `TIME_REFERENCE` 核对，两个常量取同一台主机。操作系统、架构、机型或核数任一项不同时，这些项记 UNKNOWN（明细里写实测值，不与上限比较），其余同轮对照比值、S16 回执字节与全部合同项照常判 PASS 或 FAIL；缺 `SURFACES_HOST` 行说明两个 bench binary 不是同一版本，记 FAIL。换校准主机时重跑本节的 3 次校准，同时改这两个常量与校准记录。

B 系列单次之间相差 30% 至 39%，所以冒烟对 B 系列与 F1、F1d 也取 3 次中位数再比较，与上限的取法一致。S 系列只在每次运行内部取 3 轮中位数，每次 perf-smoke 按单次运行判定，比值超限不复跑；已知的单次负载样本因此必须落在上限之内，`tools/xtask/src/perf_smoke/tests/mod.rs` 用各项已知的单次最大值对照上限，样本取自 perf-smoke 校准、verify-all 与锚点对照记录。kxed 吞吐正常而对照实现吞吐翻倍的单轮是对照一侧的离群，不收为样本；单次 perf-smoke 因这类离群判 FAIL 时，先看同一次其他面与负载，再在空闲主机上重跑整轮。

重定规则：如果每次都在新 HEAD 上按中位数乘 1.5 重定，每轮几个百分点的变慢都会被吸收进上限，多轮之后累计回退超过 1.5 倍余量也不会判 FAIL。所以收紧可以直接按干净 HEAD 的 3 次运行重定，但不收紧到已知单次负载样本之下；放宽某一项之前，要在同一台机器上把 HEAD 与锚点 revision `0c223554` 交替运行该项，做法见 [benchmark README 的锚点交替对照](../benchmark/README.md#锚点交替对照)。HEAD 该项比锚点高 5% 以内时可以放宽；高过 5% 时先在 [已知问题](KNOWN-ISSUES.md) 登记这项变慢与归属，再放宽。锚点只在登记过的变慢被接受之后改到新的干净 revision，并写进校准记录；`0c223554` 是 CBOR 成本被接受后的锚点，此前为 `87ebe624`。

F1d 的提交受 fsync 支配，按 B0 归一会把磁盘与 CPU 混在一起，所以按同一次运行的 F1 内存 Task 归一，比值只反映 SQLite 持久路径相对内存路径的额外成本，Task 核心的变化同时作用于分子与分母。F1d 吞吐降一半时比值约为上限的 1.3 倍，会被拦下，逐段 2% 的累积回退拦不住。

S4 与 S13 在 AWS 参考环境上都出现过低于 N=1 下限的回退，S9 也低于过下限，冒烟给它们各加一个本机比值：

- S4-plain：分子分母是同一 App 的同一 HTTP 接入，比值只反映 session 读取、认证记录复查与路径授权这条链的成本。本机放置的 CPU 有很大一部分花在同进程的客户端上，鉴权链的成本被稀释，AWS 1 vCPU 上同一比值约为本机的 3 倍；冒烟拦不住只在 AWS 上低于 S4 下限的那一级回退，也测不到 Graviton3 上随代码量出现的前端停顿，它拦的是鉴权链成本成倍增长的回退。
- S13：B0 是单线程往返，比多客户端的面更受主机负载影响，S13 用 16 条客户端，比值随核数变化，不在校准画像上时记 UNKNOWN。拦截灵敏度随同一次运行的 B0 漂移：比值的基数越低，吞吐要降得越多才会超过上限，按校准记录里的中位数折算，Resident 本机调用要慢到原来约 36% 至 67% 以下才判 FAIL，B0 偏低的运行里吞吐降到一半的回退也拦不住。
- S9：与 S13 同样按 B0 归一，拦截灵敏度同样随 B0 漂移，按校准与第 35 轮记录的中位数折算，Presence push 与 route 要慢到原来约 42% 至 59% 以下才判 FAIL。这个上限由 `929b16fe` 从 2.369 放宽而来，放宽之后与锚点 `0c223554` 的同机交替见 [第 35 轮锚点对照](verification/2026-10-10-46e22bdb-r35-perf-s9-s10-anchor.md)。AWS 上的 S9 下限本机守不住，只能靠 AWS 复测。

S25 守 HTTP 在途请求体预算这条热路径：S3 到 S4 的请求都不带请求体，预算的逐帧计量与归还只在带请求体的请求上运行。分子分母是同一 handler，axum 对照没有这项预算，比值含 kxed 公共 HTTP 路径与请求体计量两部分；S3 同轮给出前者，两者同时升高说明是公共路径，只有 S25 升高说明是请求体路径。上限是引入时 `83b2a9db` 工作区的中位数乘 1.5（[校准记录](verification/2026-10-08-83b2a9db-s25-calibration.md)）；之后的锚点对照里差值小于单个 revision 几次之内的离散，所以没有放宽，见 [`82389240` 的同机交替](verification/2026-10-09-82389240-s24-s25-calibration.md#s3-与-s25-锚点对照) 与 [`0c223554` 校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md)。

S2 与 S2-16K 守 Fabric session：

- S2-16K：Fabric 加密前这个比值约为 1.0，加密让它升到约 1.6，这一回退登记在 [已知问题](KNOWN-ISSUES.md) 的 `fabric-noise-large-payload`；上限在它之上，拦的是往返速率再降到 0.67 倍左右或更大的回退。两种路径在同一进程里交替运行，主机负载同时作用于两边。
- S2：64B 上加密只让这个比值升了约 10%，S2 守的是 Fabric 会话层与 Reply lane 的大幅回退，不守 64B 的加密成本。64B 的单轮比值在同一时段内相差到 1.65 倍，按中位数乘 1.5 定上限时单次 perf-smoke 约每 3 次误报 1 次，所以取最大值；上限由离群样本决定，按典型值换算，kxed 的 64B 往返速率要降到原来的约 0.41 倍才判 FAIL，降到一半的回退拦不住。样本见 [校准记录](verification/2026-10-07-a7edde7c-perf-smoke-calibration.md) 与 [`de6dbb69` verify-all](verification/2026-10-07-de6dbb69-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md)。

任一比值超过上限、任一项没有测到、任一次 `kxed-gates --single-process` 出现 `FAIL_CONTRACT` 或没有分类的失败、3 次中至少 2 次出现 `FAIL_RATE`、通道对照非零退出、`kxed-surfaces` 没有打印 `SURFACES PASS` 或缺 `SURFACES_HOST` 行时输出 `PERF_SMOKE FAIL` 并以非零退出，错误信息逐项列出未通过的原因；没有失败、但因不在校准画像上而有 S9、S13 或 S16 每操作 CPU 记 UNKNOWN 时输出 `PERF_SMOKE UNKNOWN` 并以非零退出，错误信息列出未判定的项；全部判定通过才输出 `PERF_SMOKE PASS`。画像一行、每个比值的实测与上限、S16 每项预算的中位数与上限、每次 `kxed-gates` 的结局与每一行 `INFO rerun` 都由 `cargo xtask verify-all` 写进记录的「perf-smoke 明细」，通过时也写，跨 revision 可以对照趋势。冒烟会清除 `KXED_BENCH_BASELINE`、`KXED_BENCH_RECORD` 与 `KXED_BENCH_BASELINE_TOLERANCE`，不读写历史记录。

perf-smoke 只发现较大的回退，宽松上限放过 30% 至 50% 以内的变化，S2 放过约 59% 以内的变化；S9 与 S13 按 B0 归一，放过的比值升幅随同一次运行的 B0 在约 50%（B0 偏高）到约 180%（B0 偏低）之间漂移。上限以 Fabric 加密之后的状态为基线，拦的是在此之上的再一次回退，不是回到加密前的水平。冒烟内只有默认 SQLite 的持久 Task（F1d）；其余持久后端的提交路径由第 3.6 节的门禁覆盖，MySQL group commit 的 N=1 吞吐见 [已知问题](KNOWN-ISSUES.md) 的 `task-mysql-group-commit-throughput`。S6、S8、S11、S17、S19、S20、S24 不在冒烟内，它们与 S4、S9、S13 一起由 `verify-all` 的 `bench` 阶段在本机放置下运行（第 5 节），判定第 3.9 节里本机可判的部分；S12、S12b、S18、S23 需要测试服务，只在完整门禁里运行。绝对吞吐与多进程扩容仍以第 3.1 至 3.9 节的门禁与 AWS 参考环境为准。

#### 1 vCPU 容器冒烟

上面的上限按本机 18 核校准，拦不住只在 AWS 1 vCPU 上出现的那一级回退：S4、S13 与轻量 dispatch 在 AWS 上下降时本机比值都在上限内（[已知问题](KNOWN-ISSUES.md) 的 `dispatch-1vcpu-regression`）。[1 vCPU 容器二分](verification/2026-10-07-perf-1vcpu-bisect.md)表明，Linux 容器限 1 个 CPU 能复现这类回退的方向。`cargo xtask perf-smoke --one-vcpu` 是这一口径的可选步骤，不进 gate、release 与 verify-all，用途是在不跑 AWS 的轮次里提前发现这一级回退；前置、构建与测量方式见 [benchmark README 的 1 vCPU 容器冒烟](../benchmark/README.md#1-vcpu-容器冒烟)。

- 判定：`FAIL_CONTRACT`、`SURFACES PASS` 与 S16 预算的判法与本机冒烟相同，`FAIL_RATE` 只记 `INFO`（`kxed-gates` 的绝对速率门槛按多核主机定，在 1 vCPU 里多数不过，见 [`82389240` 记录](verification/2026-10-09-82389240-perf-1vcpu-container.md)）；S16 的每操作 CPU 在 Linux 上为 UNKNOWN，容器里只守回执字节。比值对照 `tools/xtask/src/perf_smoke/verdict.rs` 的 `ONE_VCPU_CEILINGS`。容器里的比值与 18 核不可比，这张表须在容器内单独校准；表为空时每个比值打一行 `INFO <名> ... (no ceiling yet)`，其余都通过时输出 `PERF_SMOKE UNKNOWN` 并以非零退出。
- 校准：在干净 HEAD 上连续 3 次运行 `--one-vcpu`，每个比值取中位数乘 1.25（比 18 核的 1.5 收紧，目标是拦 20% 一级的回退），写一份以该 revision 命名的校准记录，保存原始输出、OrbStack 与内核版本、宿主机型以及明细第一行 `INFO machine profile` 给出的容器画像，再把上限填进 `ONE_VCPU_CEILINGS`。容器模式只记录画像，不按 `CALIBRATED` 把 S9、S13 改记 UNKNOWN；填上限时要同时给容器画像一个参照常量并接到同一核对上，否则换宿主后的 B0 归一比值会被当作可比。上限填入之前的缺口登记在 [已知问题](KNOWN-ISSUES.md#perf-smoke-one-vcpu-ceilings)。

### 3.11 框架固定开销

相对裸 Axum 与裸 TCP 的固定开销按设计保留，不作为缺陷修改：

| 对照 | 开销来自 |
|---|---|
| HTTP 单实例 QPS 相对裸 Axum，以及加 JWT 认证与授权之后 | 请求准入 semaphore、request id 与 `RequestContext`、handler 期限、panic 边界、按路由的耗时直方图，以及认证时对服务端记录的复查 |
| 空闲 RSS 相对裸 Axum | Fabric membership 与 mesh、Task 存储连接池与调度器、Presence、Event 与 Resident 的预分配表、Prometheus recorder |
| Fabric 单在途往返吞吐相对裸 TCP | framing、信用、mailbox 与 handler 调度；加密后另加 Noise record 加密，64 B 上影响小，16 KiB 上的成本见 [已知问题](KNOWN-ISSUES.md) 的 `fabric-noise-large-payload` |

各 revision 的实测比例在对应的验收记录里：HTTP 对照来自 `kxed-gates --http-control`，空闲 RSS 来自 S20，往返吞吐来自 `kxed-gates --channel-control`。1 vCPU 上单实例 HTTP 的剩余差距登记在 [已知问题](KNOWN-ISSUES.md) 的 `http-1vcpu-fixed-cost`。

这些成本换来的是有界准入、可观测性、停机合同和多进程能力，每一项都对应 SPEC 里的一条合同；去掉其中任何一项都要同时放弃对应的保证。它们是每个请求或每个进程的固定成本，不随实例数放大，HTTP 在分机放置下 N=10 仍接近 10 倍。需要更高单实例吞吐的路由用 `App::axum_router` 挂入时同样经过准入层；固定成本的进一步下降按热点逐项做，前提是不削弱上述合同。

## 4. 功能门禁

性能数字不能替代行为证明。仓库各层测试必须证明的合同与命令入口见 [LAYOUT 第 10 节](LAYOUT.md#10-测试所有权)，真实应用进程上的故障与恢复场景见 [故障与恢复场景](RELIABILITY.md)。

## 5. 可重复运行命令

本节是 release 性能与多进程门禁的完整清单，维护每个 binary 覆盖的章节与成功标记，[贡献指南](../CONTRIBUTING.md) 与 bench-gate skill 都引用这里；构建与运行命令、环境变量和多机放置见 [benchmark README 的运行一节](../benchmark/README.md#运行)。

| binary | 覆盖 | 成功标记 |
| --- | --- | --- |
| `kxed-gates` | 第 3.1、3.2 节单进程与 framework 门禁，第 3.3 节容量 sweep | `GATES PASS` |
| `kxed-fabric-orchestrator` | 第 3.3、3.4 节容量与多进程 Fabric 门禁 | `ORCH PASS` |
| `kxed-resident-orchestrator` | 第 3.5 节 R0-R11（R10、R11 只在 docker 放置设置 `KXED_BENCH_DOCKER_NETFILTER_IMAGE`，或 ssh 放置设置 `KXED_BENCH_SSH_NETFILTER=1` 时运行）；`rolling` 子命令跑 R12 | `RESIDENT PASS` |
| `kxed-event-orchestrator` | 第 3.7 节 Event 门禁 | `EVENTS PASS` |
| `kxed-task-orchestrator` | 第 3.6 节持久 Task，PostgreSQL、MySQL、Redis、Valkey 各跑一次 | `DURABLE_TASKS PASS` |
| `kxed-saturate` | 第 2.1 节有界资源的超限 60s 稳定性 | `SATURATE PASS` |
| `kxed-surfaces` | 第 3.9 节 S1-S13、S15-S20、S23-S25；`all` 含只接受本机放置的 S20，ssh 放置下按编号列出 S20 以外的面；S12、S12b、S18 与 S23 需要的连接串见对应行与 [benchmark README](../benchmark/README.md) | `SURFACES PASS` |
| `kxed-surfaces soak` | 第 3.9 节 S21 两小时混合负载，主机由 `KXED_BENCH_SURFACES_SOAK_HOSTS` 给出 | `SURFACES PASS` |
| `kxed-livecell-browser` | 第 3.9 节 S22 browser runtime | `BROWSER PASS` |

`kxed-dispatch-orchestrator` 是 dispatch 与 Tokio 对照的诊断入口，输出 `DISPATCH PASS`，不替代上表任何门禁。

各 binary 失败时以非零退出码结束并输出 `FAIL` 诊断行；`kxed-gates` 的诊断行在 stdout，按第 3.10 节分为 `FAIL_RATE` 与 `FAIL_CONTRACT`。任何非零退出码都必须报告失败原因，不得只复制通过的指标。持久 Task 的四种数据源分别运行，每种都须输出 `DURABLE_TASKS PASS` 并返回 0，分别统计配置、全部 N 与测量轮次、资源和清理结果。

`cargo xtask verify-all` 的 `bench` 阶段在约 20 分钟内刷新上表中最有代表性的一组：完整 `kxed-gates`（第 3.1 至 3.3 节）、N=10 `kxed-fabric-orchestrator`（第 3.4 节）、N=1 的 S4、S6、S8、S9、S11、S13、S17、S19、S20、S24 与 3 次 `kxed-saturate L17 L49-search`，结果写进该 revision 的 verify-all 记录；第 3.5 至 3.7 节、需要测试服务的面（S12、S12b、S18、S23）、S22 与其余饱和边界不在其中，全量仍按 bench-gate skill 运行。L17 与 L49-search 的内存判定曾间歇失败，单次 PASS 证明不了稳定，按同一 revision 3 次都 PASS 判定。

本机放置下 `kxed-surfaces` 打印 `SURFACES THRESHOLDS UNKNOWN` 时，记录把这一步拆成两行：`kxed-surfaces N=1` 的 PASS 只覆盖正确性、过载恢复与预算，`kxed-surfaces N=1 floors` 记 UNKNOWN，verify-all 因此以非零退出。

### 5.1 基线记录与比较

固定下限只能发现大幅退化。`kxed-gates`、`kxed-task-orchestrator` 与 `kxed-surfaces` 还能把本次结果写成机器可读的记录，与上一次被接受的记录比较；写记录、读基线与离线比较的命令见 [benchmark README 的基线记录与比较](../benchmark/README.md#基线记录与比较)。

记录格式 `format = 1`：`tool`、`scope`（backend、轮询间隔、launcher 种类等改变测量含义的参数）、`revision`、`recorded_at_ms`、`host`（os、arch、cpus、product、launcher，ssh 放置另带 `workers` 远端画像）与 `metrics`（`name`、`unit`、`value`、`better`、`host_independent`）。

判定规则，运行时比较与 `cargo xtask bench-compare` 离线比较相同：

- `better = higher` 的指标在本次值低于基线的 `1 - 容差` 倍时 FAIL，`lower` 在高于 `1 + 容差` 倍时 FAIL，`info` 只打印。容差端点算通过。容差默认 `0.10`，只接受 `0.01` 至 `0.50`。
- `tool` 或 `scope` 不同直接报错，不做比较。
- `host` 画像不同时只判定 `host_independent` 的比值类指标，其余逐项记 `UNKNOWN`，并追加一条 `baseline host differs` 失败，提示在本机重新记录基线。
- 只比较两边都有的指标；基线有而本次没测的指标打印 INFO，子集运行合法。

每项输出一行 `BASELINE {json}`，字段为 metric、unit、current、baseline、ratio、better、verdict。`kxed-surfaces` 的绝对下限与 N=10 倍率只在参照画像（ssh 放置、aarch64、1 vCPU、c7gd.medium）上判定，其他画像逐面输出 `SURFACE_THRESHOLD ... UNKNOWN` 并在最后输出 `SURFACES THRESHOLDS UNKNOWN`；对照模式与 kxed 的比值（`S<n> N<n> <mode>/kxed`，越低越好）和 kxed 自身的 N 倍率与硬件无关，在任何机型上都经基线比较判定。离线比较只比较已有结果，不运行负载，也不进入日常 gate；绝对门槛仍由各 binary 在运行时判定。

## 6. 验收记录

运行结果不在本文和 [benchmark README](../benchmark/README.md) 维护。结果按 revision 保存在 [验收记录目录](verification/README.md)，记录中的机器和数据库配置、实例数、完成数量、吞吐、延迟、内存口径与代码身份只对该次运行有效。历史 PASS 不自动延续到当前工作树。

本文件只维护验收方法、预算和阈值。修改门槛需要明确产品依据，不能根据某次失败样本调低要求。

## 7. 结果记录格式

可用于产品判定的记录按验收记录的[记录必含字段](verification/README.md#记录必含字段)填写，结果一栏逐项写 B/F/C/O/R/D/E 的实测指标、门槛与 `PASS`、`FAIL` 或 `INFO`。

指标口径：

- `child/s` 包含业务计算、协调、持久写入与结果读取，不能当作 Redis 命令 QPS。
- 轻量任务用于测量调度容量，固定计算任务用于测量计算成本与扩容，两者使用独立结果表。
- 增加进程时同时记录 runtime 线程和数据源资源；固定总工作量的完成时间与持续负载的饱和吞吐分开测量。
- 缓冲扩大、批量增加和连接增加，都必须同时报告内存、尾延迟和背压行为。
- 持久接纳、至少一次执行、租约与 fencing、图并发及顺序窗口是与其他系统比较的前提；内存执行或异步持久化的数据不能证明相同合同的性能。

所有性能表以相同实现、后端、持久化策略、负载、窗口和每实例配置的 N=1 为基准，提供「相对 1 实例」列，计算为 N 实例指标 ÷ 1 实例指标。吞吐越高越好，耗时和资源成本越低越好。Event 发布吞吐与回调吞吐分别比较；不同代码版本的收益不当作实例扩容倍率。缺少匹配的单实例测量标为 `UNKNOWN`，没有单实例等价场景的故障恢复项标为 `SKIP`。

间歇失败的门禁必须记录重复运行次数与每次结果，不能用其中一次成功覆盖失败，也不能只写「偶发」。

没有这些字段的单个吞吐数字、截图、日志摘录或其他 revision 的结果不能证明当前工作树通过验收。
