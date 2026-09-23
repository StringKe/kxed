# 性能、容量和行为门禁

`benchmark/` 是 kxed 唯一的性能与容量资产。它属于根 Cargo workspace，使用根 `Cargo.lock`，并直接链接当前 `kxed`、`kxed-fabric` 和 `kxed-presence` 实现。它不保存替代 transport、替代 runtime 或生成代码。

Fabric 是 plugin 系统下方的执行底座，不是 plugin。这里直接测量 Fabric、Task、Presence 和 facade 私有默认 assembly，既约束框架内部传输、背压和多进程行为，也证明能力 crate 可以独立依赖；应用不被强制绑定到 `kxed` facade。

## 1. 证据语义

本文件把四类信息分开：

- 产品预算：代码必须持续满足的固定容量、内存和 deadline；
- 功能门禁：验证生命周期、错误语义和业务表面是否正确；
- 性能门禁：必须用 release binary 在实际运行时达到的阈值；
- 当前证据：只记录已对当前工作树实际执行的命令，未执行或缺少原始输出的项目标为 `UNKNOWN`。

状态含义：

| 状态 | 含义 |
|---|---|
| `PASS` | 当前证据完整且满足对应门槛 |
| `FAIL` | 当前证据完整且未满足对应门槛 |
| `UNKNOWN` | 没有与当前工作树绑定的运行证据，不能推断通过或失败 |
| `INFO` | 输出用于诊断和趋势比较，不参与通过判定 |

`tell` 返回 `Ok` 表示消息已在信用窗口内进入发送侧 session queue，不表示远端业务 handler 已执行。`tell_acked` 等待远端 exact-route admission 和 Fabric inbound queue 接纳，不等待异步业务消费。`ask` 等待 handler reply、明确错误或 deadline。吞吐、接收增量和业务完成数不得互相替代。

## 2. 产品预算

### 2.1 有界资源

| 边界 | 固定预算 | 合同或实现来源 |
|---|---:|---|
| Fabric payload | 64KiB | `crates/fabric/src/types.rs` |
| 本机 Fabric mailbox | 4096 条，payload 合计 16MiB | `crates/fabric/src/handle/bootstrap.rs`、`crates/fabric/src/types.rs` |
| 每 session 应用 inbound/outbound | 各 256 条，应用 frame 各 8MiB | `crates/fabric/src/types.rs` |
| 每 peer 初始信用 | 256 条 | `crates/fabric/src/types.rs` |
| ask 和 ack 等待槽 | 各 1024 | `crates/fabric/src/types.rs` |
| 每 Session remote Ask registry 与 cancel queue | registry 1024，control queue固定有界 | `crates/fabric/src/session/remote_cancel.rs`、`crates/fabric/src/session.rs` |
| Reply queue | 1024 条 | `crates/fabric/src/types.rs` |
| Fabric 成员上限 | 32 个进程；超限只让放置面 degraded，连接面与本机 Task 继续服务 | `crates/fabric/src/types.rs`、`crates/fabric/src/handle/mesh/members.rs` |
| WS/TCP owned connection | 4096 个 | `crates/kxed/src/runtime/admission.rs` |
| UDP Presence idle | 默认 30s，范围大于 0 且不超过 1h；binding 总数 4096 | `crates/kxed/src/runtime/config.rs`、`crates/kxed/src/runtime/udp_bindings.rs` |
| 每个 WS/TCP/UDP destination outbound | 256 项，retained bytes 1MiB | `capabilities/presence/src/types.rs`、`crates/kxed/src/outbound.rs` |
| 进程 outbound retained bytes | 64MiB | `crates/kxed/src/outbound.rs` |
| Event subscriber | 256 项且 1MiB；进程合计 64MiB | `capabilities/event/src/fanout.rs` |
| Task ready | 默认 1024 items、encoded payload 精确合计 64MiB；Normal concurrency 默认 64、范围 1..=4096 | `tasks.ready.*`、`tasks.concurrency` |
| Task 内存 scheduled | 默认 4096 items 且上限 4096、encoded payload 精确合计 128MiB；horizon 默认 30d 且上限 365d；admission timeout 默认 1s 且上限 60s | `tasks.scheduled.*`、`tasks.admission_timeout` |
| Task graph | 每 root child 默认 1024、per-root in-flight 默认 32、per-root bytes 64MiB；全 Runtime child 默认 4096、graph 合计 256MiB、reorder window 64 | `tasks.map.*` |
| Task 执行 deadline | 绝对 deadline 与 execution timeout 互斥；execution timeout 与单 attempt timeout 上限各 24h | `capabilities/task/src/options.rs` |
| Task 内存 result ownership | 默认 4096 items、encoded result 精确合计 128MiB、TTL 默认 5m 且最大 24h；接纳先预留 result item 与声明的最大 result bytes，发布终态后缩减为实际 bytes | `tasks.results.*` |
| Task 内存 Cron schedule 和 occurrence | active schedule 1024、accepted occurrence 1024、每 schedule Seen 8、单轮 scan/catch-up/transfer 各 32 | `tasks.cron.*` 与 public type maximum |
| Task 远端执行 payload | 输入至少 1 byte，上限为 `MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD`；结果至少 64 bytes，上限为 `MAX_REMOTE_ENCODED_BYTES - REPLY_ENVELOPE_OVERHEAD` | `capabilities/task/src/adapter.rs`、`capabilities/task/src/registry.rs` |
| Presence route | 262144 条且 uid bytes 64MiB | `crates/fabric/src/session/presence.rs` |
| Topic membership | 每连接 256、每进程 65536、key bytes 16MiB | `crates/kxed/src/topic.rs` |
| Plugin managed task | 每 plugin 同时最多 1024 项，name 最多 256 bytes | `crates/core/src/plugin/task_group.rs` |
| Resident 每进程激活实体 | `residents.capacity.instances`，默认 16384、上限 262144 | `capabilities/resident/src/settings.rs` |
| Resident 差分 sweep | 每轮 256 个 slot，整轮 O(n)；轮内快照最多 `residents.capacity.instances` 个 key | `capabilities/resident/src/table.rs`、`capabilities/resident/src/placement/watch.rs` |
| Resident 接管握手并发 | 单个 key 同时探测的前任数 `residents.placement.claim_concurrency`，默认 4、上限 64 | `capabilities/resident/src/placement/claim.rs` |
| Resident 调用重试 | `residents.call_retry.attempts` 默认 3、上限 16；退避 `initial_backoff` 默认 50ms、`max_backoff` 默认 400ms | `capabilities/resident/src/settings.rs` |
| Task 放置亲和 key | namespace 与 key 各最多 256 bytes，key 必须非空且是合法 UTF-8 | `capabilities/task/src/affinity.rs` |
| Process blocking pool | 1..=32 worker，global queue 1024 项，满载同步拒绝 | `crates/core/src/plugin/task_group/blocking.rs` |
| Security request | body 最多 1GiB；可信转发 header 合计最多 2048 bytes；rate key bucket 最多 65536 | `plugins/security/src/config.rs`、`plugins/security/src/rate.rs` |
| Session | record 最多 1MiB；memory store 最多 1000000 条；两者组合逻辑 payload 最多 256MiB | `plugins/session/src/config.rs` |
| Auth password | 最多 32 并发；组合 memory 最多 524288KiB；组合 work 最多 4194304KiB-passes | `plugins/auth/src/config.rs` |
| Authorization | decision cache 最多 65536；policy 和 grouping 各最多 8192 条 | `plugins/authz/src/config.rs` |
| Local cache | weighted bytes `1..=1GiB`；entry `1..=1048576`；最小 weight 同时执行两种上限 | `plugins/cache/src/config.rs` |
| Redis | URL 最多 8192 bytes；pool 最多 256；总 command buffer 最多 1048576 | `plugins/redis/src/config.rs` |
| SeaORM | URL 最多 8192 bytes；pool 最多 256 connections | `plugins/seaorm/src/config.rs` |

这些预算必须在 admission 前检查，并通过 permit 或等价 ownership 覆盖 queue 中与正在写出的 retained bytes。容量不足返回 bounded error，不能用无界 channel、静默丢弃错误或无界 task spawn 绕过预算。

配置键与取值范围以 [`SPEC.md`](SPEC.md) 第 11 节的配置表为准，本表只列固定预算与它们的实现来源。表中出现的 `tasks.*` 默认值与 `capabilities/task/src/settings.rs` 的 `TaskSettings::default` 一致。

持久 Task 的待执行记录、Cron 计划和已提交结果由数据源配额与保留期约束。每进程领取的 Normal 记录数受 `running_concurrency`、`ready_items` 和 `result_items` 的最小值限制；这些本机容量不限制共享数据库的积压总量。完整边界见 [`Task 存储协议`](../capabilities/task/STORAGE.md)。

### 2.2 生命周期预算

| 阶段 | 固定预算 | 判定 |
|---|---:|---|
| Plugin drain 和 shutdown 总 deadline | 12s | async task 超时必须失败、abort 并 join；blocking 排队项取消，运行中 closure 停止观察 |
| `begin_drain` 轮 | 进入该轮时剩余时间的 25%，按本轮 plugin 数均分成单体上限 | 整轮返回后才执行第一个 `drain`；卡死的 `begin_drain` 不得吃掉 drain 窗口 |
| Resident 停用屏障 | `min(deactivate_timeout + PluginDrain::slice(0.1, 250ms), remaining())` | 预算耗尽写 warn 并放行，不挡住退出 |
| Fabric final shutdown | PluginManager lifecycle cleanup 后独立 3s | 超时必须返回错误；drop 无 runtime 时 emergency stop |
| Task graph drain | Plugin 12s 绝对 deadline 内 | 先关 external root/Cron gate，已接纳 graph 保留 internal child gate；deadline 到达后关 internal gate、cancel graph、跳过未开始 reduce、abort 并 join |
| Presence drain 与 shutdown | 各取 `min(lifecycle 剩余预算, 1s)` | 持续 Busy 的对端不能吃掉 12 秒全局预算 |
| 单连接正常 FIFO drain | 最多 1s，且不得越过更早的全局 deadline | deadline 后释放连接和 byte permit |

下游子预算一律从 `PluginDrain`/`PluginShutdown` 的 `total_budget()` 与 `slice(fraction, floor)` 派生，不写死常量：`shutdown_timeout` 调小时子预算随之缩小，测试 harness 也能把整个退出压到几百毫秒。`tasks.control_timeout`（默认 1s）只约束无参的 `TaskService::drain`/`shutdown`，不截断 lifecycle 给 Task graph 的 12 秒绝对窗口。部署示例的退出窗口是 20s，比 12 秒 Plugin lifecycle 加 3 秒 Fabric deadline 保留 5 秒余量。Fabric 必须在 PluginManager cleanup 后关闭；正常退出、plugin 启动失败回滚和 `Running` drop 都不能反转 manager ownership 顺序。已经开始的 `spawn_blocking` closure 无法抢占，可以越过这 15 秒；operation 的输入、计算量和最长耗时必须有独立硬上限，且不能依赖 App、Fabric 或 plugin shutdown hook 才结束。

## 3. Release 性能门禁

### 3.1 单进程和双端门禁

`kxed-gates` 的基础样本使用 64B payload，每个吞吐阶段测量 400ms。

| ID | 测量 | PASS 条件 |
|---|---|---|
| B0 | 不含任何 kxed 代码的 tokio `mpsc` 加 `oneshot` 串行往返 | `INFO`，没有门槛，不参与通过判定 |
| B1 | `Dest::Local` bounded mailbox tell | 有限值且 ≥ 1,000,000 tell/s |
| B2 | local handler 加 oneshot ask | 有限正数，作为功能吞吐门禁 |
| B3 | localhost TCP pair tell | 有限值且 ≥ 100,000 tell/s |
| B4 | 暂停对端消费后耗尽 credit | 恰好接纳 256 条，下一条 `Busy` latency ≤ 1000us |
| B4b | 双向 ask 先各占一个 credit，再填满剩余窗口 | 两个 ask 都在 2s 内通过独立 Reply lane 完成 |

B0 测量本机唤醒任务并取回应答的往返能力，用来辅助判断 B2 的变化是否来自宿主调度。F1d 包含 SQL 持久接纳和结果提交，不能用 B0 的固定比例解释其吞吐。

只有 binary 输出 `GATES PASS` 且退出码为 0 才算通过。单条指标满足但容量 sweep 失败时，整个 binary 仍是 `FAIL`。

### 3.2 Framework 门禁

`kxed-gates` 先以显式内存 `TaskService` 运行 F1，再启动 facade 默认 assembly，`tasks.concurrency` 为 16，装载 SecurityPlugin、SessionPlugin 与 AuthPlugin。两种模式复用同一个 Normal handler、提交、结果读取和 checksum 校验，分别计算完成吞吐。内存服务在测量后关闭，不与持久负载并行。

持久路径每轮使用独立临时目录内的 SQLite 文件，WAL 与 `synchronous=FULL`，从持久化结果计算 Normal 与 `MapReduceTask` 完成吞吐。两条路径的测量窗口上限各为 120s，结束后关闭服务并清理本轮数据。默认 assembly 的公开 `/metrics` 用于复核持久路径的本机执行、取消和存储错误。

| ID | 固定负载 | PASS 条件 |
|---|---|---|
| F0 | 真实 `App` 验证 typed config cache、未知嵌套字段拒绝、release 合同 config 值、完整 Plugin lifecycle、Security response header、memory Session cookie 属性与 bounded record 重载、JWT identity 与无凭证 fail closed | lifecycle 为 `Ready`，SecurityPlugin、SessionPlugin、AuthPlugin 全部 ready 且 failure count 为 0；HTTP 与 identity 断言全部通过 |
| F1 | 显式内存 TaskService；8192 个 `Normal + Now` Task，16 worker，最多 32 个提交与结果等待在途 | 每个结果均为 `Succeeded`，完成总数和 sequence checksum 正确；吞吐 ≥ 20,000 Task/s |
| F1d | 默认 SQLite WAL/FULL 持久化；与 F1 使用相同 handler、任务数和并发配置 | 每个持久结果均为 `Succeeded`，完成总数和 sequence checksum 正确；吞吐 ≥ 1,000 Task/s |
| F2 | admission 512 个 `Normal + After(60s)` Task 并逐个 cancel，重复 cancel 已 cancel 的 handle，再运行一个 `After(10ms)` Task | admission 与 cancel 各 ≥ 1,000 Task/s；重复 cancel 稳定返回 `Cancelled`；被 cancel 的 Task 未执行；due latency ≤ 250,000us |
| F3 | 并行运行 2 个 `MapReduceTask` root，每 root 256 children、`tasks.map.per_root_in_flight=8`，随后运行第 3 个 root 并在实际 child 执行后 cancel | 两个 root 的有序结果和 checksum 正确；吞吐 ≥ 200 children/s；全局 child 并发在 2..=16，每 root 不超过 8；取消后重新 lookup 得到持久 `Cancelled`，结束后无 child handler 残留 |

测量结束后从 `/metrics` 复核：After started ≥ 1、成功取消答复 ≥ 514、Normal success ≥ 8193、MapReduce started ≥ 3 且 success = 2、Task local route ≥ 8705 且 remote = 0、closed admission 与全部 storage error counter 为 0。ready、running、roots、children gauge 收敛为 0。取消和结果的正确性还由持久句柄验证，指标缺失直接失败。

F0-F3 只覆盖 Normal Now、Normal After 与 MapReduce 的 release 性能路径。`At` trigger、Map 模式、Cron schedule、result TTL、idempotency、retry、linked cancellation、typed lookup 与 `tasks.execution.enabled`/`tasks.scheduling.enabled` 矩阵等框架合同不在本 binary 内，由 workspace tests 证明，见第 4 节对应行。

### 3.3 N=1/2/4/8/10 容量门禁

每档启动独立 OS 子进程，每档运行 3 次并取聚合计数中位数。每个子进程都必须在 tell、ask、CPU 和 HTTP 阶段产生正计数，父进程必须观察到恰好 N 个不同 PID。

固定阶段：

```text
共同起跑预留 750ms
tell 700ms -> 100ms -> ask 400ms -> 100ms -> CPU 700ms -> 100ms -> HTTP 700ms
```

HTTP 阶段启动完整 `kxed::App`，通过同一条 keep-alive TCP connection 串行请求 `/capacity`；每次 request 必须在 1s 内得到 `200` 和 `ok` body。

| 档位 | tell | CPU | HTTP | ask |
|---|---|---|---|---|
| N=2 | 聚合 ≥ N=1 | 聚合 ≥ N=1 | 聚合 ≥ N=1 | 每进程完成，比例 `INFO` |
| N=4/8/10 | 聚合 ≥ N=1 的 90% | 聚合 ≥ N=1 的 90% | 每进程完成，比例 `INFO` | 每进程完成，比例 `INFO` |

该门禁测量负载分配到多个执行面后的主机总容量，不把对同一 mailbox 的并发竞争当作扩进程收益，也不承诺线性扩展公式。

### 3.4 多进程 Fabric 门禁

`kxed-orchestrator` 默认启动 10 个真实 OS 进程，允许 `KXED_N=10..31`，并在过程中追加一个 late process，始终不超过 Fabric 的 32 进程上限。

| ID | 行为 | PASS 条件 |
|---|---|---|
| O1/O1b | 初始进程全部汇合并建立 full mesh | ≤ 2000ms，每进程 session 数为 N-1 |
| O2 | 所有初始进程运行 500ms mesh tell | `ok>0`、`received_delta>0`、`errors=0`、最大 `Busy` ≤ 10000us |
| O3 | 健康源以 32 bounded in-flight 运行 500ms mesh ask | `ok>0`、`busy=0`、`errors=0`、localhost p99 < 1000us |
| O1c | late process 加入并形成新 full mesh | ≤ 2000ms |
| O4/O4u | kill Presence owner，等待 membership 与 user route 收敛 | ≤ 6000ms；kill 前投递成功，kill 后精确 `NoRoute` |
| O5 | 剩余进程重新运行 300ms mesh tell | `ok>0`、新 `received_delta>0`、`errors=0` |
| O4b | 持续 6s tell 时 SIGSTOP 一个进程 | phi removal ≤ 10000ms，负载期间 `ok>0` |
| O6 | 向剩余进程发 stop 并等待退出 | ≤ 2000ms，全部退出码为 0 |

TCP EOF 后 session teardown 只作为 `INFO` 输出，不能替代 O4 的 membership death 证据。`received_delta` 必须来自本次命令前后的新差值，历史累计量不能通过 O2 或 O5。

O1-O6 跑 plain 握手。PSK 下的 32 节点上限行为与全新节点 late join 因此没有多进程运行证据，见第 6 节。

### 3.5 Resident 多进程门禁

`kxed-resident-orchestrator` 启动 3 个真实 `kxed-resident-node` 进程（普通 `kxed::App`，声明一个以文件为存储的 `Counter` Resident，`fabric.placement.quorum = 2`，`lease_tick 100ms`、`lease_ttl 500ms`、`claim_grace 200ms`），通过每个进程的 `POST /counter/room-1` 驱动同一实体。全局账本要求每次成功调用恰好加一：结果未知（504/502）的调用允许后续值最多跳过等量个数，任何回退、重复或跳号都是 FAIL。

| ID | 行为 | PASS 条件 |
|---|---|---|
| R0 | 3 进程汇合，`kxed_fabric_live_nodes = 3` 且 `kxed_placement_degraded = 0` | ≤ 15000ms |
| R1 | 每个进程各发 5 轮调用 | 全部由同一个 pid 执行，计数严格连续 |
| R2 | SIGSTOP owner，其余进程继续调用 | 接管在 20s 内完成，新 owner 唯一，冻结进程不回答任何调用 |
| R3 | SIGCONT 旧 owner，等待其 `kxed_placement_lease_teardown_total ≥ 1` 与 `kxed_resident_deactivate_total{reason="relocated"} ≥ 1`，随后 3s 内向全部进程持续调用 | 计数不回退、不重复；恢复进程必须先回收残留实例再重新参与 |
| R4 | SIGKILL 当前 owner，其余进程调用 6 次 | 接管在 20s 内完成，新 owner 唯一，计数延续 |
| R5 | 向存活进程发 SIGTERM | 20s 内全部退出码为 0 |
| R6 | 冻结 3 进程中的 2 个，存活者是当前 owner | 探针 TTL 3s 之后、8s 判定窗口内 `kxed_placement_degraded = 1` 且 `kxed_placement_degraded_reason{reason="quorum"} = 1`；已激活 key 与冷 key 的调用都为 503；`lease_ttl` 后 `kxed_placement_lease_teardown_total` 与 `kxed_resident_deactivate_total{reason="relocated"}` 各 +1；SIGCONT 一个进程后 degraded 归 0 且计数从存储值延续 |
| R7 | owner 在一次长 handler 中被 SIGSTOP，接任者写入 6 次后 SIGCONT | 恢复后只有已在执行的调用可以跑完（`/probe` 的 `entered` 增量恰为 1），排队 envelope 回 `Unavailable` 不执行 handler；迟到写入被 fence CAS 拒（`rejected` 增量 ≥ 1）；存储 value 与 fence 都不回退；实体以 `Relocated` 停用 |
| R8 | 用同一 `fabric.node_id`、`generation + 1` 重启 R4 里被 SIGKILL 的进程 | 30s 内收敛回 3 live 且非 degraded；`kxed_placement_unstable_identity = 0`；HRW 只按 NodeId 打分，该进程重新赢回同一 key；`kxed_placement_claim_total{outcome="released"|"absent"} ≥ 1` 且 `{outcome="skipped"} = 0`；全集群 `kxed_resident_active` 求和恒为 1；fence 严格递增，计数连续 |
| R9 | SIGTERM owner 期间持续调用同一 key | 接任者 `claim_total{released|absent}` 增量 ≥ 1；旧进程 20s 内退出码 0；调用方只看到 200 或 503，`Timeout`/`Interrupted`（504/502）合计 ≤ 4，出现其他错误类型即 FAIL |

执行顺序是 R0-R3、R6、R7、R4、R8、R9、R5。全局账本另外断言 fence 单调：同一 key 的每次接管必须给出严格大于前一次的 fence，否则是 FAIL。R0-R9 设置 `KXED__FABRIC__PSK` 运行，并显式给定 `fabric.node_id` 与 `fabric.generation`，因此它同时是 PSK 下 mesh 形成、owner 冻结恢复、SIGKILL 接管与同身份重启的唯一多进程证据。

R3 覆盖恢复进程复用陈旧内存实例这条双 owner 路径；「凭视图没变跳过接管握手」的路径在本 harness 的 1s window 下结构上不可达，由 `capabilities/resident` 的单元测试覆盖。R7 覆盖另一类：旧 owner 恢复后迟到的写入。它是 [`RESIDENT.md`](RESIDENT.md) 第 7 节「存储层的 compare-and-set 加 fence() 是防止旧实例晚到写入的最后一道防线」的唯一多进程证据：node 的存储按 `fence >= 已记录 fence` 做 CAS，接管方写过之后旧 owner 的写入被拒绝并计数。

本 harness 的 takeover window 是 1s（`lease_ttl 500ms + claim_grace 200ms`，取 1s 下限），短于 `PLACEMENT_PROBE_TTL` 加一个探针推送间隔，因此集群进程的冷激活不会走零 RTT 捷径。R8 的 `claim_total{outcome="skipped"} = 0` 是这条配置不变式的回归保护，不是门控本身的证据。

R6 的 `/readyz` 30s 翻转是可选断言：`PLACEMENT_DEGRADED_GRACE` 固定 30 秒且没有环境变量可以缩短，默认跳过并打印 `R6 readyz=SKIP`，置 `KXED_RESIDENT_READYZ=1` 才执行。网络分区不在本门禁内，见 [`RESIDENT.md`](RESIDENT.md) 第 7 节。

### 3.6 共享数据源的持久 Task 门禁

`kxed-task-orchestrator` 要求 `KXED_TASK_BENCH_DATABASE_URL` 指向专用 PostgreSQL 或 MySQL 测试库。两种后端分别运行。控制进程启动同一 binary 的 N 个普通 `kxed::App`，其中一个同时提交和执行任务。所有 N 使用相同 handler、Task API、数据源和单实例配置，先等待 Fabric 汇合，再预热和测量。

| 项目 | 固定负载和资源 | 通过条件 |
|---|---|---|
| D1 Normal | N=1/2/4/8/10；每轮 512 个 Task，每个执行 4,000,000 次整数计算；提交与结果等待最多 128 个在途 | 每个持久结果成功，sequence、总数和 checksum 正确，每个新增 App 都贡献结果 |
| D2 MapReduce | 每轮 16 个 root，每个产生 32 个相同 CPU 子任务；每个 root 全局在途上限为 8 | 子结果按提交顺序完整读取，所有 root 的持久结果成功，总数、checksum 和执行进程与 D1 满足相同要求 |
| D3 扩容收益 | 每个 N 预热后各测 3 轮；每个 App 使用 1 个 Tokio runtime thread、8 个 Task 执行槽和默认 100ms 存储轮询间隔 | 每个 N>1 的 Normal 与 MapReduce 中位完成吞吐分别高于 N=1 |
| D4 资源与退出 | 每轮前后读取各 App 的 CPU、进程峰值 RSS 和 Task 指标 | 存储错误为 0，执行队列、running、root 和 child gauge 归零，全部 App 正常退出并回收 |
| D5 数据清理 | 每个 N 生成独立 namespace；成功和失败都先退出全部进程 | 在事务中清理该 namespace 的五张 Task 表记录，并查询确认剩余记录为 0 |

`TASK_CLUSTER` 保存全部 App PID 和提交实例。`TASK_SAMPLE` 保存每轮的完成吞吐、结果延迟、checksum、执行进程的贡献和全部 App 的资源样本。N=1 必须由唯一 App 完成全部任务；N>1 的每个新增 App 必须贡献结果，提交实例承担接纳和结果读取，某轮可以没有完成 handler。Normal 的 p50/p95 是单个任务从提交到持久结果的延迟；MapReduce 按 root 统计。`TASK_SCALE` 保存中位吞吐与 N=1 的比值。进程 CPU 样本包含框架和业务活动，RSS 是各 App 生命周期的高水位；控制进程和数据库资源另行记录。所有 App 共享宿主，N 增加同时增加 runtime 线程总数，D3 的比值用于这一固定配置与负载。

资源读取使用 `getrusage(RUSAGE_SELF)`。macOS 的 RSS 单位为 byte，Linux 的 KiB 转换为 byte；单位通过 gh_grep 核对 [XNU 的 rusage 实现](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_resource.c)、[Mach 类型定义](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/task_info.h)和 [Linux getrusage 文档](https://github.com/mkerrisk/man-pages/blob/master/man2/getrusage.2)。

## 4. 功能门禁

性能数字不能替代以下行为证明：

| 范围 | 必须证明 | 命令入口 |
|---|---|---|
| Benchmark 驱动 | protocol round-trip、trailing field reject、percentile、容量判定和 bounded ask driver | `cargo test --locked -p kxed-bench` |
| Framework 与 plugin | dependency/capability graph、typed state、lifecycle rollback、async abort/join、blocking queued cancel 与有界返回、health 和 request pipeline | `cargo test --locked --workspace --all-targets --all-features` |
| Package consumers | facade私有默认assembly与直接`kxed-core`/`kxed-task`/官方plugin依赖都从真实archive编译运行；两条路径使用同一`TaskPlugin`合同 | `cargo xtask package` |
| Task modes与trigger | Normal、Map、MapReduce恰好三种mode；Now、At、After、Cron恰好四种trigger；过去At立即、After(0)非法；Map只产生Normal child并以固定计数MapReport区分all-success与Children failure；MapReduce复用同一map流程后对mixed child outcomes只做一次ordered bounded streaming reduce | workspace tests、`cargo xtask default-process-smoke` |
| Task typed API与result | opaque TaskId的typed lookup与type mismatch；一次Task返回`TaskHandle<T>`，一次Cron schedule返回`CronHandle<T>`；handle result为共享`Arc<TaskOutcome<T>>`；公开status含Lost；ResultExpired仅为ResultReadError；持久结果、TTL、租约接管与声明版本隔离 | workspace Task contract tests、SQL storage tests |
| Task options与Cron | TaskOptions execution deadline、retry、idempotency和linked cancellation；UTC 5/6/7 Cron normalization与timezone/local-time拒绝；schedule/occurrence一对多cardinality、typed lookup、稳定occurrence id和schedule cancel边界 | workspace Task contract tests、controlled-clock tests |
| Task竞态与ownership | cancel/deadline/shutdown与最后result/reducer、stale/duplicate settlement、external/internal gate drain、admission预留result ownership、pending非TTL eviction、graph pin、所有terminal与rollback路径permit release、exact byte accounting、input一次encode为Bytes、N=1/N>1 O(1) clone | workspace deterministic race tests、N=2 behavior tests |
| Task capability | `tasks.execution.enabled`与`tasks.scheduling.enabled`独立；execution-only、scheduling-only、全开和全关保持同一TaskPlugin、typed client、lookup、health与metrics合同 | workspace config matrix tests、N=2 behavior tests |
| Task metrics family | 公开`/metrics`的Task指标只使用`kxed_task_*` family，至少覆盖ready/scheduled items和bytes、running、roots、children、result items/bytes/reserved bytes、Cron schedules/occurrences、mode/trigger start、terminal status、reject、attempt、ignored settlement、route、cancel、result read、Cron occurrence/migration与duration，不得用分散任务指标或应用counter代替 | workspace Task contract tests |
| 真实进程产品表面 | HTTP、WS、TCP、UDP、Task、MapReduce、Cron、Event、Presence 和 SIGTERM | `cargo xtask default-process-smoke` |
| Livecell 集群表面 | Pinned 归址、跨节点消息代理、三段式上传落共享存储、owner SIGKILL 后 gone 信号携带 `event_id`、带 store 快照的真实重挂与同 `event_id` 重放幂等、48 hex token 换节点与转发指标 | `cargo xtask livecell-cluster-smoke` |
| Task 集群控制面 | 共享持久存储的跨进程 lookup/status/result/cancel、实际执行进程 SIGKILL 后的租约接管与结果、存活进程继续运行及取消 Cron、同内容重建新代次 | `cargo xtask task-cluster-smoke` |
| 资源与退出 | queue full、item/精确byte/TTL budget、panic、deadline、async abort/join、blocking 不可抢占边界、PluginManager 先于 Fabric cleanup | workspace behavior tests |
| Livecell browser runtime | `browser/index.ts` 单入口产出的 `assets/runtime.js` 与 source map 可复现且与仓库内产物逐字节一致 | `cd plugins/livecell/engine && vp check && vp test && vp run bundle && git diff --exit-code assets/` |
| 部署资产自洽 | Compose、EC2、Kustomize 契约，含运维端口隔离、PSK 只经引用注入、滚动策略与 quorum 的静态不变量 | `deploy/compose/validate.sh`、`tests/deploy/static.sh` |
| 仓库形状 | 每个代码文件 ≤350 行，连续注释块 ≤3 行 | `cargo test --locked -p xtask`、`cargo xtask code-shape` |

测试必须调用公开行为或稳定的内部 API。检查源文件文本是否包含某段代码、某个注释或某个字符串，不是产品行为证据。

`tests/deploy/static.sh` 是 deployment example QA，只检查 Compose、EC2、Kustomize、入口隔离和退出窗口示例是否自洽。其结果不进入 framework PASS，也不证明任意实际集群或生产环境可用。

## 5. 可重复运行命令

从仓库根目录运行功能门禁：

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

顺序与 [`CONTRIBUTING.md`](../CONTRIBUTING.md) 一致，首个失败处停止并报告。

需要维护 deployment examples 时单独运行 `tests/deploy/static.sh`。本机 Kubernetes server-side dry-run 只允许显式 `--context orbstack`，不能访问或切换其他 context。

运行 release 性能与多进程门禁，并保留原始输出：

```bash
set -o pipefail
mkdir -p benchmark-results
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates 2>&1 | tee benchmark-results/gates.txt
KXED_N=10 ./target/release/kxed-orchestrator 2>&1 | tee benchmark-results/orchestrator.txt
./target/release/kxed-resident-orchestrator 2>&1 | tee benchmark-results/resident.txt
```

三个 binary 的成功标记分别是 `GATES PASS`、`ORCH PASS` 与 `RESIDENT PASS`；失败时以非零退出码结束并输出 `FAIL` 诊断行。

将 `KXED_TASK_BENCH_DATABASE_URL` 设置为专用 PostgreSQL 测试库连接串后运行：

```bash
./target/release/kxed-task-orchestrator 2>&1 | tee benchmark-results/task-postgres.txt
```

再将该变量设置为专用 MySQL 测试库连接串，并单独保存结果：

```bash
./target/release/kxed-task-orchestrator 2>&1 | tee benchmark-results/task-mysql.txt
```

两次都必须输出 `DURABLE_TASKS PASS` 并返回 0。每次保存的输出包含配置、全部 N 与测量轮次、资源和清理结果。

`kxed-orchestrator` 默认从同目录解析 `kxed-node`，`kxed-resident-orchestrator` 默认从同目录解析 `kxed-resident-node`。需要指定已构建 binary 时分别设置 `KXED_NODE_BIN` 或 `KXED_RESIDENT_NODE_BIN` 为真实文件路径。`kxed-resident-orchestrator` 失败时保留临时目录并打印路径，其中 `node-*.log` 是进程侧 stderr，`store/` 是 Resident 的文件存储。任何非零退出码都必须保留为失败证据，不得只复制最后一行输出。

GitHub Actions 的 `.github/workflows/bench.yml` 是手工 release benchmark 入口：

```bash
gh workflow run bench.yml -f nodes=10
```

workflow 的 `bench` job 构建全部 release binary 并运行 B/F/C/O/R 门禁。独立的 `task-bench` job 使用固定 image digest 的 PostgreSQL 和 MySQL 执行 D1-D5，保存环境、两种后端的原始输出和清理结果。两个 job 分别上传保留 30 天的 artifact。artifact 必须与 commit SHA、runner、Rust toolchain 和 workflow run 对应后，才能作为该 revision 的证据。

## 6. 已记录证据

### 2026-09-23

本节记录默认持久 Task、Cron 与 Map/MapReduce 的本机验收，运行时代码与 Cargo.lock 对应 commit `a9ae5cdd4916981b3d744e535d5853948727c009`。测量时基于 `ad9bc3f3de469aa1977309cdcb6a3092d94786d3` 的工作树，`git diff HEAD --binary` 的 SHA-256 为 `baa92e680a25589267bdee73bf7e9c353be227ffc9b8f0b2ab675d45641085c5`，未跟踪文件逐项摘要的汇总 SHA-256 为 `195e664719e2963e858d09ef74c762bcc82bbf96f0ef24e1b437b5a0e1bbf864`。下列 binary 摘要用于区分运行时代码、门禁配置与 Markdown 证据。

环境为 macOS 27.0 build 26A428、Apple M5 Max、arm64、18 个逻辑 CPU、128GiB 内存，`rustc 1.98.0 (88d9e12ae 2026-08-18)`、`cargo 1.98.0 (797e8a9bc 2026-08-05)`。数据库运行于 Docker 29.4.0 的 OrbStack VM，aarch64、18 CPU、37838925824 bytes 内存，kernel `7.0.14-orbstack-00380-ga7e0a2dc9535`。数据库容器未另设 CPU 或内存限额。宿主未隔离其他交互式应用，测量结束时 load average 为 6.09/6.00/5.10；这些数据不代表独占机器或生产容量。

PostgreSQL 18.6-alpine 使用 `postgres@sha256:6c538e7206ea40ff740ef27883529390a690b6ead6ba96b44c67a9f7c638e8fd`，MySQL 8.4.11 使用 `mysql@sha256:b3b90af2a6552ae30c266fdb7d5dd55f3afb72404bb78d37fe8a23eb857fd3fb`。两者的公开 registry index 都包含 linux/amd64 和 linux/arm64，已通过匿名 Registry API 核对；本机 Docker Hub 登录的 manifest 查询返回 401，不影响已运行的本地镜像证据。

构建命令为 `cargo build --locked --release -p kxed-bench --bins`，03:51:10 UTC 开始，15.43s 完成，退出码 0。运行命令从仓库根目录执行，release 测量串行进行，没有并发编译或容器构建。数据库连接串通过 `KXED_TASK_BENCH_DATABASE_URL` 注入专用本机数据库。

| 命令 | 开始 UTC | 观察到完成 UTC | 退出码 | 原始输出 |
| --- | --- | --- | ---: | --- |
| `./target/release/kxed-gates` | 03:51:42 | 03:53:06 | 0 | `gates-refill.txt` |
| `KXED_N=10 ./target/release/kxed-orchestrator` | 03:46:05 | 03:46:38 | 0 | `orchestrator-current.txt` |
| `KXED_RESIDENT_READYZ=1 ./target/release/kxed-resident-orchestrator` | 03:56:25 | 03:57:36 | 0 | `resident-refill.txt` |
| `./target/release/kxed-task-orchestrator`，PostgreSQL | 03:53:22 | 03:54:44 | 0 | `task-postgres-refill.txt` |
| `./target/release/kxed-task-orchestrator`，MySQL | 03:54:45 | 03:56:24 | 0 | `task-mysql-refill.txt` |
| `KXED_DEPLOY_DOCKER=1 cargo run --locked --quiet -p xtask -- gate` | 03:57:38 | 04:45:37 | 0 | `gate-current.txt` |

完成时间是采集进程结果的时间，不用于计算吞吐。吞吐由 binary 内的测量窗口计算。Fabric 命令在本次 Task 调度优化前运行；重新构建后的 controller 与 node 摘要均未变化，因此该项对应相同执行文件。

| Binary | SHA-256 |
| --- | --- |
| `kxed-gates` | `e4acc4368d4ffe15a5c6937442aafb505fd612d4f54d841ddcc3a359ce5583d6` |
| `kxed-orchestrator` | `142c4a6d4b4403f58bd19feecf074d794173ae1719c9f05f90bd4d7597919824` |
| `kxed-node` | `e2c2535c87dd1d193833a6f87bcf85c21d2b3c4d140cdc52d590bdf170e6b429` |
| `kxed-resident-orchestrator` | `b86b5d34dfee0172ae3c0038ae4133dea29fb518bcb23e4b029b22ca93a138a7` |
| `kxed-resident-node` | `48ee8e24d1bf0f0c8cd29a94cffb6c37c7eff390e3e5ea7c426de8acf4ef8c85` |
| `kxed-task-orchestrator` | `b712463b1c99b81ee7c220aee8b0c52156daa74a96d1f640003ee2ddac7f02b5` |

| 门禁 | 结果 | 运行证据 |
| --- | --- | --- |
| B0-B4b | `PASS` | B0 141100 round trips/s、7.1us，`INFO`；B1 3887000 tell/s，B2 107700 ask/s，B3 1954000 tell/s；B4 接纳 256 条且 Busy 0.1us，B4b 双向 reply 完成 |
| F0-F3 | `PASS` | F0 有 10 个 plugin ready；F1 内存 261600 Task/s，F1d SQLite WAL/FULL 1798 Task/s；F2 admit 3719/s、cancel 4829/s、due 103123.3us；F3 218.2 partitions/s，全局 child 最大并发 14，每 root 为 8/8/7，持久结果、有序 checksum、取消与资源归零检查通过 |
| N=1/2/4/8/10 容量 | `PASS` | N=2 HTTP/tell/CPU 比值 1.495/1.948/1.948；N=4 tell/CPU 为 3.676/3.810，N=8 为 5.356/7.621，N=10 为 7.430/9.536；全部实例都有完成计数 |
| O1-O6 Fabric | `PASS` | O1 1994ms、每进程 9 条 session；O2 accepted 与 received_delta 均为 1539814，errors=0、Busy 最大 36us；O3 p50=65us、p99=183us；late join 1545ms，SIGKILL 收敛 3849ms，SIGSTOP 摘除 3879ms，SIGTERM 21ms |
| R0-R9 Resident | `PASS` | R0 1573ms，SIGSTOP 接管 2947ms，quorum degraded 1422ms；R6 30s 后 readiness=0 且 HTTP 503；R7 拒绝 1 次陈旧 CAS；SIGKILL 接管 2746ms，同 NodeId 重启 1155ms；R9 交接 3415ms、unknown=1，R5 全部正常退出、计数 590 且 fence 单调 |
| PostgreSQL 存储合同 | `PASS` | `cargo test --locked -p kxed-task --all-features --lib --test storage_sql`，45 unit 与 109 SQL/进程测试通过，耗时 5.66s + 21.08s |
| MySQL 存储合同 | `PASS` | 相同命令与 feature，45 unit 与 109 SQL/进程测试通过，耗时 5.56s + 19.03s |
| 完整 18 步门禁 | `PASS` | gate 内部计时 1981s；Clippy 164s、全部 Rust tests 960s、rustdoc 181s、七个 example 207s；三个真实进程 smoke、18 个发布包与外部 consumer、浏览器检查与测试、bundle 一致性、Compose 和部署静态检查全部退出 0；SQLite 的 109 项 SQL/进程测试通过 |
| 部署静态与告警语义 | `PASS` | 11 个 Kustomize overlay 通过合同和 kubeconform；五种 Compose 模型通过，UID 10001 可读挂载配置；Prometheus 23 条规则和两组规则测试通过；shellcheck、yamllint、NGINX 与 Caddy 配置检查通过 |
| 当前 Docker image 与本机部署 | `PASS` | arm64 Linux image 重新构建，hadolint 退出 0；container smoke、EC2 本机 NGINX/Caddy 代理与 n1/nginx/caddy/split/full-stack 五种 Compose smoke 全部通过 HTTP、WebSocket、TCP、UDP、即时/延迟 Task、MapReduce、Event、Presence 与 SIGTERM 退出校验；测试容器和卷已清理 |
| 依赖 advisory | `PASS` | `cargo tree --locked --workspace --all-features --target all -i rkyv@0.7.46` 没有活动依赖路径；`cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235` 扫描 546 个依赖后退出 0，仍报告 `smartstring 1.0.1` 的 `RUSTSEC-2026-0249` unmaintained 告警 |
| 规则与 CI 静态检查 | `PASS` | `stdagent status` 的四个启用目标均为 drift=0、missing=0；`stdagent budget --rendered` 退出 0，Codex AGENTS.md 13937 bytes 超过 8000 bytes 软建议；四个变更 workflow 的 actionlint 退出 0 |

共享数据库的 D1-D4 均为 `PASS`。以下为 3 轮中位完成吞吐。每个新增 App 都贡献执行结果，所有持久结果和 checksum 正确，最终执行 gauge 与 storage error 为 0；两种后端各有 5 个测试 namespace，全部在停止 App 后删除 4736 行并复核剩余 0 行。

| N | PostgreSQL Normal/s | PostgreSQL MapReduce partitions/s | MySQL Normal/s | MySQL MapReduce partitions/s |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 161.04 | 96.29 | 147.72 | 120.49 |
| 2 | 276.55 | 159.77 | 259.12 | 194.89 |
| 4 | 462.07 | 182.13 | 436.79 | 246.87 |
| 8 | 604.32 | 185.44 | 547.06 | 275.38 |
| 10 | 579.17 | 189.33 | 566.35 | 278.29 |

N=10 的 PostgreSQL Normal/MapReduce 比值为 3.596/1.966，MySQL 为 3.834/2.310。PostgreSQL Normal 从 N=8 到 N=10 下降，不能据此声称吞吐随实例数线性增长。N 增加同时增加 App 的 runtime 线程总数；这些比值表示该宿主、数据库和固定负载下相对单实例的收益。

| N=10 样本 | App CPU 秒中位数 | 结果延迟 p50/p95 中位数，us | 全部 App 峰值 RSS 之和的最大值，bytes |
| --- | ---: | ---: | ---: |
| PostgreSQL Normal | 3.431316 | 193265 / 310548 | 215875584 |
| PostgreSQL MapReduce | 4.829128 | 2623248 / 2704198 | 216383488 |
| MySQL Normal | 3.516482 | 197242 / 312502 | 225722368 |
| MySQL MapReduce | 4.483068 | 1723122 / 1839631 | 226230272 |

资源统计包括全部 N 个 App，未计入控制进程和数据库。RSS 是各进程生命周期高水位之和，不是同时刻内存峰值。数据库的峰值 CPU/RSS 未持续采样，保持 `UNKNOWN`。

部署验证使用本机 image `kxed-full-backend:task-complete-20260923`，index 为 `sha256:97404b7afc1a524e5441c76f5ac7438f2b2cd0797d95edb477ee0dca0a75849c`，linux/arm64 manifest 为 `sha256:60e593d99d84bb7835f667355ca1ce5ef68d9c86e0ea3ede98d5ce192819a575`。`docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:task-complete-20260923 .` 于 04:45:10 UTC 开始，04:47:00 UTC 观察到退出 0。五种 Compose 验证于 04:48:14 至 04:49:59 UTC 串行执行，使用独立 project 和 28080/29443/29444/29090 端口；原始输出为 `compose-<topology>-current.txt`，构建、container 和 EC2 代理分别为 `docker-build-current.txt`、`container-current.txt`、`ec2-proxy-current.txt`，命令与 image 身份见 `deployment-current.json`。该 image 未推送到 registry。

本轮保留了失败与中间实现的证据。图执行监控等待连接时停止轮询 mapper，单连接测试曾失败；并发轮询修复后通过。PostgreSQL 候选查询曾因重复扫描超过默认控制 deadline，执行计划由约 4393ms 降为约 69ms；初始窗口短路在同一 fixture 上由 59.988ms 降为 24.018ms。图子任务按父图批量提交后，F3 从 193.9/s 提升到 211.6/s，但后续一次仍为 196.9/s、`FAIL`。部分领取补位测试先失败，修复 dispatcher 空闲执行槽等待下一轮 poll 后通过；上表为修复后的 F3 218.2/s。

F1 与 F1d 分离前，SQLite 持久路径使用 20000/s 门槛的两次运行分别为 1715/s、1670/s，均为 `FAIL`。第一次分离运行因内存 settings 的图并发超过 worker 数失败，修复配置后由公开 API 测试覆盖。PostgreSQL 的首个 D3 测量曾在 N=10 MapReduce 得到 0.981 倍、`FAIL`；窗口、批量领取和空闲槽位修复后的结果分别留档。Fabric 较早一次 O3 p99=3914us、`FAIL`，本节同 binary 的诊断复测为 183us；未降低 1000us 门槛，失败原因仍为 `UNKNOWN`，不能只采用通过样本描述其稳定性。

原始输出、执行计划与回归测试前后记录保存在本机 `.local/verification/task-20260923/`。目录受 Git 忽略，不随 package 发布。当前 release 主要输出的 SHA-256：

| 文件 | SHA-256 |
| --- | --- |
| `gates-refill.txt` | `920d93097d51cfa36802e16cbd6705ae06bd53cb81b8740228a7a2c58b7a462e` |
| `task-postgres-refill.txt` | `13068b90ff819b19b0841cc6de0e9aa74007fe59b6cfcef2212470fce0c352c2` |
| `task-mysql-refill.txt` | `3a8bfa27a454f8301a846783b94e5eb2885b31ef64171f01c175267e3342d1a0` |
| `orchestrator-current.txt` | `2b51a422800756680e4bbba701dab7afd5a30bfc2e44da85903476c30af87e35` |
| `resident-refill.txt` | `78835755f7cd46ba2acfd2e7eb41fa3aa26ff9e93805288c0a3eac933361cd06` |
| `gate-current.txt` | `a0220fb5e360cdcd081476af33f45c48942f992caa4896ab5a70c7e273940710` |

网络分区、PSK 下 32 节点容量、真实 Kubernetes ingress/gateway/controller 与托管 CI 运行保持 `UNKNOWN`。本机 OrbStack 集群没有所需 ingress/gateway controller；静态 manifest 与真实 controller 的路由行为分别验收。本机未安装 `systemd-analyze`，unit 解析检查为 `SKIP`，EC2 env 与本机代理验证不能替代真实 systemd service 运行证据。

### 2026-09-06

以下记录仅证明对应 revision 的行为。命令、输出和产品名称保留执行时的原文，不代表当前工作树已通过验证。

本节记录的是与 commit `5e90a8d` 绑定的完整取证。该 commit 是本轮验收代码身份：全部门禁与 release 门禁在与它代码内容逐字节一致的工作树上运行，运行之后只剩 `docs/` 下的 Markdown 未提交，随后作为紧接其后的文档 commit 提交。证据日期 2026-09-06。运行环境为 macOS 27.0（`Darwin 27.0.0 arm64`）、Apple M5 Max、18 逻辑核、128GiB 内存、`rustc 1.98.0 (88d9e12ae 2026-08-18)` 与 `cargo 1.98.0 (797e8a9bc 2026-08-05)`。全部命令从仓库根目录执行，`cargo xtask gate` 由单一执行者按第 5 节顺序跑完 18 步，release 门禁在 gate 结束之后串行运行，与其他 cargo 进程不并发；运行期间机器 load average 约 12，来自本机其他交互式应用。

`cargo xtask gate` 首轮在第 4 步 `clippy` 以 3 处 lint 失败停止（`same_item_push`、`bool_assert_comparison`、`trim_split_whitespace`）。修复之后单独复跑 `cargo fmt --all -- --check`、`cargo test --locked -p xtask` 与 `cargo xtask code-shape` 全部 `PASS`，再用 `cargo xtask gate --from clippy` 续跑第 4 到第 18 步全部 `PASS`。下表的每一行都取自修复之后的运行。

| 门禁 | 结果 | 证据 |
|---|---|---|
| Workspace fmt | `PASS` | `cargo fmt --all -- --check` 退出码 0 |
| xtask 单元测试 | `PASS` | `cargo test --locked -p xtask`：51 passed、0 failed、0 ignored，退出码 0 |
| 仓库 code-shape | `PASS` | `cargo xtask code-shape`：`PASS: 1532 code files are <= 350 lines and comment blocks are <= 3 lines`，退出码 0 |
| 全量 Clippy `--all-features` | `PASS` | `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` 退出码 0，零 warning，183s |
| 全量 workspace tests `--all-features` | `PASS` | `cargo test --locked --workspace --all-targets --all-features` 退出码 0：155 个测试 binary 合计 1897 passed、0 failed、0 ignored，无 `test result: FAILED`，498s |
| 全量 rustdoc `--all-features` | `PASS` | `RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --all-features --no-deps` 退出码 0，29 个 crate 文档，生成 `kxed/index.html` 与另外 34 个文件，136s |
| example 编译 | `PASS` | `cargo check --locked` 覆盖第 5 节列出的全部 7 个 example package，退出码 0，225s |
| plugin-stack 集成 | `PASS` | `cargo test --locked -p kxed-example-plugin-stack` 退出码 0，http 1 passed、stack 2 passed |
| 真实进程 smoke | `PASS` | `cargo xtask default-process-smoke` 退出码 0，四项全部 `PASS`：协议 smoke、full-backend 默认值与 N=1 Fabric 与 Resident tick 与 SIGTERM 退出码 0、hello 默认 HTTP 与 SIGTERM 退出码 0、零环境进程 smoke |
| Livewire 集群 smoke | `PASS` | `cargo xtask livewire-cluster-smoke` 退出码 0，两个真实进程完成 Pinned 转发、共享存储上传，以及 owner SIGKILL 后带 `event_id` 的 gone 信号、带 store 快照的重挂 POST、表单值恢复与同 `event_id` 重放幂等 |
| Task 集群控制面 smoke | `PASS` | `cargo xtask task-cluster-smoke` 退出码 0，47s：两个真实进程互为 seed 且 `placement.quorum=2`；非 coordinator 进程读到非终态 status、发起的 cancel 在 owner 上落地且重复 cancel 幂等、读到 owner 的真实 result、对已成功 Task 的 cancel 回 `too_late` 并带真实终态、未知 id 回 404；Cron 跨进程取消跨过一整个 30 秒重宣告周期后计数不再增长、同内容重建命中同一 id 且新代次真正触发、重复取消不 5xx；owner SIGKILL 后剩余进程只回 503 或 404，不伪造终态 |
| Package archive 与 consumer | `PASS` | `cargo xtask package` 退出码 0：`PASS: packaged 18 crates and ran facade and direct consumers`，另含 `packaged kxed default assembly lifecycle`、`direct core, official cache, and consumer plugin lifecycle`、`direct official plugin composition and fail-closed startup`、`direct core, cache, Livewire, and consumer plugin composition`、`renamed kxed facade macros execute all capability bridges` 与 `kxed-core only plugin served HTTP and WebSocket routes through one lifecycle` |
| Livewire browser toolchain | `PASS` | `vp check` 82 个文件格式正确且 76 个文件零 warning 零 lint error；`vp test` 27 个文件 76 tests passed；`vp run bundle` 产出 `assets/runtime.js` 66.72 kB 与 `assets/runtime.js.map` 219.49 kB；`git diff --exit-code assets/` 退出码 0，提交的 bundle 与当前 `browser/` 源码一致 |
| Compose 契约 | `PASS` | `deploy/compose/validate.sh` 退出码 0，n1、nginx、caddy、split、full-stack 五个归一化模型全部满足契约，full-stack 挂载的 TOML 配置对非 root UID 10001 可读 |
| 部署静态检查 | `PASS` | `tests/deploy/static.sh` 退出码 0，35 条 `PASS`：11 个 Kustomize overlay、5 个 Compose 模型、7 个 EC2 env preset、Action commit pin 与 Dependabot、systemd 与容器安全合同、无明文 PSK、shellcheck、yamllint 与 Caddyfile。promtool、kubeconform、systemd-analyze 与 NGINX 因本机缺少工具或容器 runtime 未运行标 `SKIP` |
| cargo audit | `PASS` | `cargo audit --file Cargo.lock --ignore RUSTSEC-2026-0235` 扫描 542 个依赖，退出码 0，唯一告警是 `smartstring 1.0.1` 的 `RUSTSEC-2026-0249` unmaintained |
| rkyv ignore 仍无 active path | `PASS` | `cargo tree --workspace --all-features --target all -i rkyv@0.7.46` 标准输出为空（stderr 为 `warning: nothing to print.`），`RUSTSEC-2026-0235` 的 ignore 前提成立 |
| Release build | `PASS` | `cargo build --locked --release -p kxed-bench --bins` 退出码 0 |
| B0-B4b 与 F0-F3、N=1/2/4/8/10 容量 sweep | `PASS` | `./target/release/kxed-gates` 输出 `GATES PASS` 且退出码 0。B1 = 3.682e6 tell/s，B2 = 1.139e5 ask/s，B3 = 2.289e6 tell/s，B4 恰好接纳 256 条且下一条 `Busy` 延迟 0.1us，B4b 为 `true`。F0 lifecycle ready 且 10 个 plugin 就绪，F1 = 9.002e4 Task/s（门槛 2e4），F2 admit = 1.119e6 且 cancel = 1.373e6 Task/s、due latency = 10976.3us（门槛 250000us），F3 = 9.236e2 partitions/s、max_inflight = 12、`serialize_calls = 0`；`/metrics` 复核 delayed_admitted = 513、delayed_cancelled = 513、map_remote = 0。容量 sweep 的 N=2 HTTP/tell/CPU 比值为 1.508/2.060/1.919，N=4 tell/CPU 为 4.342/3.651，N=8 为 8.007/4.997，N=10 为 7.104/8.968，全部满足比值要求。B0 为 1.301e5 次往返每秒、7.7us，`INFO` |
| O1-O6 多进程运行 | `PASS` | `KXED_N=10 ./target/release/kxed-orchestrator` 退出码 0 并输出 `ORCH PASS`：O1 汇合 1903ms、O1b 每进程 9 条 session、O2 ok=1425000 且 errors=0 且 max_busy=78us、O3 ok=175390 且 busy=0 且 p50=70us 且 p99=142us、O1c late join 1548ms、O4s 23ms、O4 收敛 3936ms、O4u kill 前投递成功且 kill 后精确 `NoRoute` 且 routes_after=0、O5 ok=919691 且 errors=0、O4b SIGSTOP 后 phi 摘除 3760ms、O6 停机 10ms |
| R0-R9 Resident 迁移、隔离、fence 与重启 | `PASS` | `./target/release/kxed-resident-orchestrator` 运行两次均退出码 0 并输出 `RESIDENT PASS`。默认运行：R0 汇合 1580ms、R1 单 owner 15 次连续计数、R2 SIGSTOP 接管 2846ms、R3 SIGCONT 后残留回收且计数到 454、R6 冻结两个进程后 899ms 内 degraded 且 reason=quorum 且两类 key 都 503（`readyz=SKIP`）、R7 SIGSTOP 中的长 handler 恢复后 `entered` 增量 1 且 fence CAS 拒绝 1 次迟到写入且排队调用回 503、R4 SIGKILL 接管 2869ms、R8 同 `node_id` 与 `generation + 1` 重启 1174ms 内收敛且 `claim_total{absent}=2` 且 `{skipped}=0`、R9 SIGTERM 期间接任 3974ms 且旧进程退出码 0 且调用只见 200 与 503（`unknown=0`）、R5 全部退出码 0 且最终计数 482 且 fence 单调至 7682371838730567680。第二次以 `KXED_RESIDENT_READYZ=1` 运行：R6 在 30s 后 `/readyz` 返回 503 且 readiness=0，R9 `unknown=1`（门槛合计 ≤ 4），R5 最终计数 503 且 fence 单调至 7682372178032984064。R0-R9 全程启用 `KXED__FABRIC__PSK`，PSK 握手与 gossip kv 认证在 3 进程规模上有真实运行证据 |
| PSK 下的 32 节点上限与全新节点 late join | `UNKNOWN` | `kxed-orchestrator` 跑 plain 握手，`kxed-resident-orchestrator` 只用 3 个 PSK 进程；没有 PSK 下逼近 `MAX_NODES` 与 late join 的多进程运行证据 |
| 网络分区 | `UNKNOWN` | 现有门禁只覆盖 SIGSTOP、SIGCONT、SIGKILL 与 SIGTERM，不制造真实网络分区 |
| Prometheus 规则语义 | `UNKNOWN` | 本机未安装 promtool 且容器 runtime 未运行，`prometheus-rules.yaml` 与 `prometheus-rules.test.yaml` 只通过 yamllint 与 YAML 解析，告警 expr 与单测断言未经 `promtool check rules` 与 `promtool test rules` 验证 |
| 容器与镜像运行时验证 | `UNKNOWN` | 本机容器 runtime 未运行，`deploy/compose/smoke.sh`、`tests/deploy/container-smoke.sh`、`tests/deploy/ec2-proxy-smoke.sh` 与 `KXED_DEPLOY_DOCKER=1` 路径未执行；`docker compose config` 属客户端渲染，不需要 daemon，因此归一化模型契约仍是真实 `PASS` |
| GitHub benchmark workflow | `UNKNOWN` | 未取得与 `5e90a8d` 对应的 `bench.yml` artifact |

## 7. 结果记录格式

每次可用于产品判定的记录必须包含：

- commit SHA，以及工作树是否包含未提交改动；
- OS、architecture、CPU、logical CPU、memory、`rustc -Vv` 和 `cargo -V`；
- 完整构建和运行命令、环境变量、开始时间与退出码；
- `gates.txt`、`orchestrator.txt`、`resident.txt` 和持久 Task 两种后端的原始输出；
- B/F/C/O 每个指标的阈值与 `PASS`、`FAIL` 或 `INFO`；
- runner contention、CPU governor、container/VM 限额等会影响比较的环境条件。

间歇失败的门禁必须记录重复运行次数与每次结果，不能用其中一次成功覆盖失败，也不能只写「偶发」。

没有这些字段的单个吞吐数字、截图、日志摘录或其他 revision 的结果不能覆盖第 6 节状态。
