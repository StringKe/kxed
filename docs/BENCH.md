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
| Fabric 成员上限 | 32 个进程 | `crates/fabric/src/types.rs` |
| WS/TCP owned connection | 4096 个 | `crates/kxed/src/runtime/admission.rs` |
| UDP Presence idle | 默认 30s，范围大于 0 且不超过 1h；binding 总数 4096 | `crates/kxed/src/runtime/config.rs`、`crates/kxed/src/runtime/udp_bindings.rs` |
| 每个 WS/TCP/UDP destination outbound | 256 项，retained bytes 1MiB | `crates/presence/src/types.rs`、`crates/kxed/src/outbound.rs` |
| 进程 outbound retained bytes | 64MiB | `crates/kxed/src/outbound.rs` |
| Event subscriber | 256 项且 1MiB；进程合计 64MiB | `crates/kxed/src/event_fanout.rs` |
| Task ready | 4096 items、encoded payload 精确合计 64MiB；Normal concurrency 默认 256、范围 1..=4096 | `tasks.ready.*`、`tasks.concurrency` |
| Task scheduled | 4096 items、encoded payload 精确合计 64MiB；horizon 最多 365d；admission timeout 最多 60s | `tasks.scheduled.*`、`tasks.admission_timeout` |
| Task graph | root 默认 128、每 root pending child 默认 32 且最大 64、全 Runtime child 默认 512 且最大 4096；deadline 默认 5s、最大 60s | `tasks.roots`、`tasks.map.*`、`tasks.deadline` |
| Task result ownership | 默认 4096 items、encoded result 精确合计 64MiB、TTL 默认 5m 且最大 24h；Task admission先预留result item与声明的最大result bytes，terminal publish后缩减为实际bytes | `tasks.results.*` |
| Task Cron schedule 和 occurrence | active schedule 1024、accepted occurrence 1024、每schedule Seen 8、单轮scan/catch-up/transfer各32 | `tasks.scheduling.*` 与 public type maximum |
| Presence route | 262144 条且 uid bytes 64MiB | `crates/fabric/src/session/presence.rs` |
| Topic membership | 每连接 256、每进程 65536、key bytes 16MiB | `crates/kxed/src/topic.rs` |
| Plugin managed task | 每 plugin 同时最多 1024 项，name 最多 256 bytes | `crates/core/src/plugin/task_group.rs` |
| Process blocking pool | 1..=32 worker，global queue 1024 项，满载同步拒绝 | `crates/core/src/plugin/task_group/blocking.rs` |
| Security request | body 最多 1GiB；可信转发 header 合计最多 2048 bytes；rate key bucket 最多 65536 | `plugins/security/src/config.rs`、`plugins/security/src/rate.rs` |
| Session | record 最多 1MiB；memory store 最多 1000000 条；两者组合逻辑 payload 最多 256MiB | `plugins/session/src/config.rs` |
| Auth password | 最多 32 并发；组合 memory 最多 524288KiB；组合 work 最多 4194304KiB-passes | `plugins/auth/src/config.rs` |
| Authorization | decision cache 最多 65536；policy 和 grouping 各最多 8192 条 | `plugins/authz/src/config.rs` |
| Local cache | weighted bytes `1..=1GiB`；entry `1..=1048576`；最小 weight 同时执行两种上限 | `plugins/cache/src/config.rs` |
| Redis | URL 最多 8192 bytes；pool 最多 256；总 command buffer 最多 1048576 | `plugins/redis/src/config.rs` |
| SeaORM | URL 最多 8192 bytes；pool 最多 256 connections | `plugins/seaorm/src/config.rs` |

这些预算必须在 admission 前检查，并通过 permit 或等价 ownership 覆盖 queue 中与正在写出的 retained bytes。容量不足返回 bounded error，不能用无界 channel、静默丢弃错误或无界 task spawn 绕过预算。

### 2.2 生命周期预算

| 阶段 | 固定预算 | 判定 |
|---|---:|---|
| Plugin drain 和 shutdown 总 deadline | 12s | async task 超时必须失败、abort 并 join；blocking 排队项取消，运行中 closure 停止观察 |
| Fabric final shutdown | PluginManager lifecycle cleanup 后独立 3s | 超时必须返回错误；drop 无 runtime 时 emergency stop |
| Task graph drain | Plugin 12s 绝对 deadline 内 | 先关 external root/Cron gate，已接纳 graph 保留 internal child gate；deadline 到达后关 internal gate、cancel graph、跳过未开始 reduce、abort 并 join |
| 单连接正常 FIFO drain | 最多 1s，且不得越过更早的全局 deadline | deadline 后释放连接和 byte permit |

部署示例的退出窗口是 20s，比 12 秒 Plugin lifecycle 加 3 秒 Fabric deadline 保留 5 秒余量。Fabric 必须在 PluginManager cleanup 后关闭；正常退出、plugin 启动失败回滚和 `Running` drop 都不能反转 manager ownership 顺序。已经开始的 `spawn_blocking` closure 无法抢占，可以越过这 15 秒；operation 的输入、计算量和最长耗时必须有独立硬上限，且不能依赖 App、Fabric 或 plugin shutdown hook 才结束。

## 3. Release 性能门禁

### 3.1 单进程和双端门禁

`kxed-gates` 的基础样本使用 64B payload，每个吞吐阶段测量 400ms。

| ID | 测量 | PASS 条件 |
|---|---|---|
| B1 | `Dest::Local` bounded mailbox tell | 有限值且 ≥ 1,000,000 tell/s |
| B2 | local handler 加 oneshot ask | 有限正数，作为功能吞吐门禁 |
| B3 | localhost TCP pair tell | 有限值且 ≥ 100,000 tell/s |
| B4 | 暂停对端消费后耗尽 credit | 恰好接纳 256 条，下一条 `Busy` latency ≤ 1000us |
| B4b | 双向 ask 先各占一个 credit，再填满剩余窗口 | 两个 ask 都在 2s 内通过独立 Reply lane 完成 |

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

R3 直接覆盖两类曾经存在的双 owner 路径：恢复进程复用陈旧内存实例，以及恢复进程凭「视图没变」跳过接管握手。网络分区不在本门禁内，见 `RESIDENT.md` 第 7 节。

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
| Livewire 集群表面 | Pinned 归址、跨节点消息代理、三段式上传落共享存储、节点宕机 remount 恢复与指标 | `cargo xtask livewire-cluster-smoke` |
| 资源与退出 | queue full、item/精确byte/TTL budget、panic、deadline、async abort/join、blocking 不可抢占边界、PluginManager 先于 Fabric cleanup | workspace behavior tests |
| 仓库形状 | 每个代码文件 ≤350 行，连续注释块 ≤3 行 | `cargo test --locked -p xtask`、`cargo xtask code-shape` |

测试必须调用公开行为或稳定的内部 API。检查源文件文本是否包含某段代码、某个注释或某个字符串，不是产品行为证据。

`tests/deploy/static.sh` 是 deployment example QA，只检查 Compose、EC2、Kustomize、入口隔离和退出窗口示例是否自洽。其结果不进入 framework PASS，也不证明任意实际集群或生产环境可用。

## 5. 可重复运行命令

从仓库根目录运行功能门禁：

```bash
cargo fmt --all -- --check
cargo test --locked -p xtask
cargo xtask code-shape
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets --all-features
RUSTDOCFLAGS='-D warnings' cargo doc --locked --workspace --all-features --no-deps
cargo xtask default-process-smoke
cargo xtask livewire-cluster-smoke
cargo xtask package
```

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

## 6. 当前证据

当前证据日期为 2026-09-01。已确认本机工具链为 `rustc 1.98.0 (88d9e12ae 2026-08-18)`、`cargo 1.98.0 (797e8a9bc 2026-08-05)`、`Darwin arm64`；这不是产品门禁结果。本表绑定 `700561d` 的完成证据复跑；工作树仍含无关未提交的 deploy / `.github` 改动，那些文件未纳入本表判定。

| 范围 | 当前结果 | 证据 |
|---|---|---|
| 旧 Task 表面 | `PASS` | `crates/job` 与 `crates/cron` 目录不存在；产品根 `rg` 对 `JobPlugin`/`CronPlugin`/`MapReducePlugin`/`#[job]`/`#[cron]`/`defer`/`dispatch_job` 零命中（排除 Livewire） |
| ROLE 与 jobs.executor | `PASS` | `jobs.executor.enabled` 零命中；`ROLE=all\|gateway\|worker` 仅 `docs/MODEL.md:98` 禁止项，不是 live config |
| xtask unit tests | `PASS` | `cargo test --locked -p xtask`：27 passed，退出码 0 |
| 仓库 code-shape | `PASS` | `cargo xtask code-shape`：800 个代码文件，退出码 0 |
| 触及 crate 的 Clippy | `PASS` | `cargo clippy --locked -p kxed --lib -- -D warnings` 与 `cargo clippy --locked -p kxed-task --lib -- -D warnings` 均退出码 0 |
| kxed-task 合同测试 | `PASS` | `cargo test --locked -p kxed-task` 全部 binary 退出码 0，含 Map/MapReduce/Cron 与 remote_execute 4 passed |
| facade TaskPlugin 与 `/metrics` | `PASS` | `cargo test --locked -p kxed --test task_plugin` 两次均为 4 passed；真实 App GET `/metrics` 含 SPEC 第 14 节 `kxed_task_*` family，Normal Now 成功后 `started_total{mode="normal",trigger="now"}` 与 `terminal_total{mode="normal",status="succeeded"}` 各加 1 |
| full-backend | `PASS` | `cargo check --locked -p kxed-example-full-backend` 两次退出码 0；源码以 `#[task]` 覆盖 Normal/Map/MapReduce，并用 `submit`/`submit_at`/`submit_after`/`schedule_cron` |
| 非 Livewire workspace tests | `PASS` | `cargo test --locked --workspace --all-targets --exclude kxed-livewire --exclude kxed-example-livewire-foundation` 退出码 0 |
| 非 Livewire rustdoc | `PASS` | `RUSTDOCFLAGS='-D warnings' cargo doc --locked --workspace --all-features --no-deps --exclude kxed-livewire --exclude kxed-example-livewire-foundation` 退出码 0 |
| Process smoke | `PASS` | `cargo xtask default-process-smoke`：full-backend 与 hello 默认端口、公开协议、Task/MapReduce、SIGTERM exit 0 |
| Benchmark package unit tests | `PASS` | `cargo test --locked -p kxed-bench` 退出码 0 |
| Release build | `PASS` | `cargo build --locked --release -p kxed-bench --bins` 退出码 0 |
| cargo audit | `PASS` | `cargo audit --ignore RUSTSEC-2026-0235` 退出码 0；仅允许 `smartstring` unmaintained 警告 |
| rkyv ignore 仍无 active path | `PASS` | `cargo tree --workspace --all-features --target all -i rkyv@0.7.46` 输出 `nothing to print` |
| Workspace fmt | `FAIL` | `cargo fmt --all -- --check` 退出码 1；失败文件全部位于 `plugins/livewire` 与 `examples/livewire-foundation`。解除 SPEC 原命令 PASS 的条件：格式化 Livewire 路径 |
| 全量 Clippy `--all-features` | `FAIL` | 已执行 `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`，退出码 101；错误全部在 `kxed-livewire`。解除条件：Livewire Clippy `-D warnings` 通过 |
| 全量 workspace tests `--all-features` | `UNKNOWN` | 未执行无 exclude 的 `cargo test --locked --workspace --all-targets --all-features`。解除条件：在包含 Livewire 的干净工作树上跑通同一命令 |
| 全量 rustdoc `--all-features` | `UNKNOWN` | 未执行无 exclude 的 `RUSTDOCFLAGS='-D warnings' cargo doc --locked --workspace --all-features --no-deps`。解除条件：同上，且 Livewire rustdoc `-D warnings` 通过 |
| Package consumers | `UNKNOWN` | 已执行 `cargo xtask package`，退出码 1；`kxed-presence`/`kxed-event` 打包已通过，失败在 `tests/repo/fixtures/direct-plugin-consumer` 对 Livewire `ClientMessage`/`Effect::morph_html` 的编译。本线不修改 Livewire consumer。解除条件：该 fixture 与已打包 `kxed-livewire` 公开 API 一致后同一命令退出码 0 |
| B1-B4b 与容量 sweep | `UNKNOWN` | 没有本次 `kxed-gates` 原始输出和退出码。解除条件：用当前 release binary 跑完 gates 并保存 `gates.txt` |
| F0-F3 Framework 门禁 | `UNKNOWN` | 没有本次 `kxed-gates` framework gate 原始输出。解除条件：用当前 release binary 跑完 gates 并保存 `gates.txt` |
| O1-O6 多进程运行 | `UNKNOWN` | 没有本次 `kxed-orchestrator` 原始输出和退出码。解除条件：N>=10 真实 OS 进程编排 |
| GitHub benchmark run | `UNKNOWN` | 未取得与当前工作树对应的 workflow artifact |

SPEC 第 15 节原命令里，`cargo fmt --all -- --check` 与 `clippy --workspace --all-features` 因 Livewire 失败；`cargo xtask package` 因 Livewire consumer 失败，按本线隔离记为 `UNKNOWN`。无 exclude 的 workspace tests/rustdoc、release gates 与 N>=10 orchestrator 未在本轮复跑或未运行，不得写成 PASS。

## 7. 结果记录格式

每次可用于产品判定的记录必须包含：

- commit SHA，以及工作树是否包含未提交改动；
- OS、architecture、CPU、logical CPU、memory、`rustc -Vv` 和 `cargo -V`；
- 完整构建和运行命令、环境变量、开始时间与退出码；
- `gates.txt` 和 `orchestrator.txt` 原始输出；
- B/F/C/O 每个指标的阈值与 `PASS`、`FAIL` 或 `INFO`；
- runner contention、CPU governor、container/VM 限额等会影响比较的环境条件。

没有这些字段的单个吞吐数字、截图、日志摘录或其他 revision 的结果不能覆盖第 6 节状态。
