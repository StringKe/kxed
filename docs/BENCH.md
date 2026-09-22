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
| Task scheduled | 默认 4096 items 且上限 4096、encoded payload 精确合计 128MiB；horizon 默认 30d 且上限 365d；admission timeout 默认 1s 且上限 60s | `tasks.scheduled.*`、`tasks.admission_timeout` |
| Task graph | 每 root child 默认 1024、per-root in-flight 默认 32、per-root bytes 64MiB；全 Runtime child 默认 4096、graph 合计 256MiB、reorder window 64 | `tasks.map.*` |
| Task 执行 deadline | 绝对 deadline 与 execution timeout 互斥；execution timeout 与单 attempt timeout 上限各 24h | `capabilities/task/src/options.rs` |
| Task result ownership | 默认 4096 items、encoded result 精确合计 128MiB、TTL 默认 5m 且最大 24h；Task admission先预留result item与声明的最大result bytes，terminal publish后缩减为实际bytes | `tasks.results.*` |
| Task Cron schedule 和 occurrence | active schedule 1024、accepted occurrence 1024、每schedule Seen 8、单轮scan/catch-up/transfer各32 | `tasks.cron.*` 与 public type maximum |
| Task 远端执行 payload | 声明的 `MAX_ENCODED_INPUT_BYTES` 与 `MAX_ENCODED_RESULT_BYTES` 必须落在 1..=64512 bytes，registry 校验越界即失败 | `capabilities/task/src/adapter.rs`、`capabilities/task/src/registry.rs` |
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

B0 是宿主基线探针：它测量本机把一个任务唤醒并拿回应答的最短往返，用来区分「框架回归」与「宿主唤醒延迟塌了」。F1 与 B2 都是单条在途的往返型指标，实测约为 B0 的 0.4 到 0.6 倍；三者同步下降一个数量级说明宿主降级，只有 F1/B2 相对 B0 的比值变差才指向代码。

只有 binary 输出 `GATES PASS` 且退出码为 0 才算通过。单条指标满足但容量 sweep 失败时，整个 binary 仍是 `FAIL`。

### 3.2 Framework 门禁

`kxed-gates` 启动 facade 私有默认 assembly，`tasks.concurrency` 为 16，装载 SecurityPlugin、SessionPlugin 与 AuthPlugin，通过公开 `TaskService` 与 `MapReduce` API 测量 Normal 与 MapReduce 路径，并从公开 `/metrics` 复核 outcome counter 与 gauge 收敛。

| ID | 固定负载 | PASS 条件 |
|---|---|---|
| F0 | 真实 `App` 验证 typed config cache、未知嵌套字段拒绝、release 合同 config 值、完整 Plugin lifecycle、Security response header、memory Session cookie 属性与 bounded record 重载、JWT identity 与无凭证 fail closed | lifecycle 为 `Ready`，SecurityPlugin、SessionPlugin、AuthPlugin 全部 ready 且 failure count 为 0；HTTP 与 identity 断言全部通过 |
| F1 | 8192 个 `Normal + Now` Task，16 worker，逐个 submit 并等待 `TaskHandle` result，按 sequence 校验 checksum | 全部完成且 checksum 正确；吞吐 ≥ 20,000 Task/s |
| F2 | admission 512 个 `Normal + After(60s)` Task 并逐个 cancel，重复 cancel 已 cancel 的 handle，再运行一个 `After(10ms)` Task | admission 与 cancel 各 ≥ 1,000 Task/s；重复 cancel 稳定返回 `Cancelled`；被 cancel 的 Task 未执行；due latency ≤ 250,000us |
| F3 | 并行运行 2 个 `MapReduce` root，每 root 256 partitions、root 内 `max_in_flight` 8，随后运行第 3 个 root 并在 20ms 后主动 cancel | 两个 root 的 ordered reduce checksum 正确；吞吐 ≥ 200 partitions/s；观测的全局 max inflight 在 9..=12；本地 partition value 的 serialize 调用为 0；cancel 返回 `MapReduceError::Cancelled` 并报告 completed 数，结束后无 mapper 残留 |

测量结束后从 `/metrics` 复核：delayed admitted ≥ 513、delayed cancelled ≥ 512、delayed due ≥ 1、MapReduce success ≥ 2、MapReduce cancelled ≥ 1、partition route local ≥ 512 且 remote = 0、admission reject = 0，且 `kxed_map_reduce_operations` 与 `kxed_map_reduce_partitions_inflight` 两个 gauge 收敛为 0。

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

## 4. 功能门禁

性能数字不能替代以下行为证明：

| 范围 | 必须证明 | 命令入口 |
|---|---|---|
| Benchmark 驱动 | protocol round-trip、trailing field reject、percentile、容量判定和 bounded ask driver | `cargo test --locked -p kxed-bench` |
| Framework 与 plugin | dependency/capability graph、typed state、lifecycle rollback、async abort/join、blocking queued cancel 与有界返回、health 和 request pipeline | `cargo test --locked --workspace --all-targets --all-features` |
| Package consumers | facade私有默认assembly与直接`kxed-core`/`kxed-task`/官方plugin依赖都从真实archive编译运行；两条路径使用同一`TaskPlugin`合同 | `cargo xtask package` |
| Task modes与trigger | Normal、Map、MapReduce恰好三种mode；Now、At、After、Cron恰好四种trigger；过去At立即、After(0)非法；Map只产生Normal child并以固定计数MapReport区分all-success与Children failure；MapReduce复用同一map流程后对mixed child outcomes只做一次ordered bounded streaming reduce | workspace tests、`cargo xtask default-process-smoke` |
| Task typed API与result | opaque TaskId的typed lookup与type mismatch；一次Task返回`TaskHandle<T>`，一次Cron schedule返回`CronHandle<T>`；handle result为共享`Arc<TaskOutcome<T>>`；公开status含Lost；ResultExpired仅为ResultReadError；result TTL与无持久化边界 | workspace Task contract tests |
| Task options与Cron | TaskOptions execution deadline、retry、idempotency和linked cancellation；UTC 5/6/7 Cron normalization与timezone/local-time拒绝；schedule/occurrence一对多cardinality、typed lookup、稳定occurrence id和schedule cancel边界 | workspace Task contract tests、controlled-clock tests |
| Task竞态与ownership | cancel/deadline/shutdown与最后result/reducer、stale/duplicate settlement、external/internal gate drain、admission预留result ownership、pending非TTL eviction、graph pin、所有terminal与rollback路径permit release、exact byte accounting、input一次encode为Bytes、N=1/N>1 O(1) clone | workspace deterministic race tests、N=2 behavior tests |
| Task capability | `tasks.execution.enabled`与`tasks.scheduling.enabled`独立；execution-only、scheduling-only、全开和全关保持同一TaskPlugin、typed client、lookup、health与metrics合同 | workspace config matrix tests、N=2 behavior tests |
| Task metrics family | 公开`/metrics`的Task指标只使用`kxed_task_*` family，至少覆盖ready/scheduled items和bytes、running、roots、children、result items/bytes/reserved bytes、Cron schedules/occurrences、mode/trigger start、terminal status、reject、attempt、ignored settlement、route、cancel、result read、Cron occurrence/migration与duration，不得用分散任务指标或应用counter代替 | workspace Task contract tests |
| 真实进程产品表面 | HTTP、WS、TCP、UDP、Task、MapReduce、Cron、Event、Presence 和 SIGTERM | `cargo xtask default-process-smoke` |
| Livecell 集群表面 | Pinned 归址、跨节点消息代理、三段式上传落共享存储、owner SIGKILL 后 gone 信号携带 `event_id`、带 store 快照的真实重挂与同 `event_id` 重放幂等、48 hex token 换节点与转发指标 | `cargo xtask livecell-cluster-smoke` |
| Task 集群控制面 | 非 coordinator 的 lookup/status/result/cancel、owner SIGKILL 后只回 503/404 不伪造终态、Cron 跨进程取消跨过 30 秒重宣告不复活与同内容重建新代次 | `cargo xtask task-cluster-smoke` |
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
./target/release/kxed-gates | tee benchmark-results/gates.txt
KXED_N=10 ./target/release/kxed-orchestrator | tee benchmark-results/orchestrator.txt
./target/release/kxed-resident-orchestrator | tee benchmark-results/resident.txt
```

三个 binary 的成功标记分别是 `GATES PASS`、`ORCH PASS` 与 `RESIDENT PASS`；失败时以非零退出码结束并输出 `FAIL` 诊断行。

`kxed-orchestrator` 默认从同目录解析 `kxed-node`，`kxed-resident-orchestrator` 默认从同目录解析 `kxed-resident-node`。需要指定已构建 binary 时分别设置 `KXED_NODE_BIN` 或 `KXED_RESIDENT_NODE_BIN` 为真实文件路径。`kxed-resident-orchestrator` 失败时保留临时目录并打印路径，其中 `node-*.log` 是进程侧 stderr，`store/` 是 Resident 的文件存储。任何非零退出码都必须保留为失败证据，不得只复制最后一行输出。

GitHub Actions 的 `.github/workflows/bench.yml` 是手工 release benchmark 入口：

```bash
gh workflow run bench.yml -f nodes=10
```

workflow 构建全部 release binary，运行三组门禁，并把 `benchmark-results/` 上传为保留 30 天的 artifact。artifact 必须与 commit SHA、runner、Rust toolchain 和 workflow run 对应后，才能作为该 revision 的证据。

## 6. 已记录证据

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
- `gates.txt` 和 `orchestrator.txt` 原始输出；
- B/F/C/O 每个指标的阈值与 `PASS`、`FAIL` 或 `INFO`；
- runner contention、CPU governor、container/VM 限额等会影响比较的环境条件。

间歇失败的门禁必须记录重复运行次数与每次结果，不能用其中一次成功覆盖失败，也不能只写「偶发」。

没有这些字段的单个吞吐数字、截图、日志摘录或其他 revision 的结果不能覆盖第 6 节状态。
