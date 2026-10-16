# benchmark

本目录提供 kxed 的 release 性能、容量和多进程行为验证。所有 binary 属于根 Cargo workspace，使用根 `Cargo.lock`，链接产品实现。本文只说明测试配置与运行方法，不保存运行结果。

阈值、负载与判定见 [性能与容量验收](../docs/BENCH.md)。结果按 revision 保存在 [验收记录](../docs/verification/README.md)，记录写明代码身份、binary 摘要、环境、门禁结果与历史对比。核心通道、数据库查询和扩容限制的归因见 [性能分析](ANALYSIS.md)。

外部系统的调度、连接、背压和数据路径见 [架构对照](ARCHITECTURE.md)。Fabric 的源码诊断、重构建议和采用条件见 [Fabric 重构评估](FABRIC-REVIEW.md)。

## 测试配置

多机验收使用下列参考环境，每个实例独占一台测试机。每份验收记录写明该次运行的实际系统、编译器与数据库版本。

| 项目 | 配置 |
| --- | --- |
| 区域与网络 | AWS ap-south-1a，同一 VPC 子网 `10.50.0.0/24`，实例间只走内网 IP |
| 测试机 | 10 台 c7gd.medium：Graviton3 1 vCPU，1.8 GiB 可用内存，55 GiB 本地 NVMe 挂载于 `/data`（XFS，同步写持续上限约 39 MB/s，空闲后短时可到约 73 MB/s），8 GiB EBS 根分区；内网 `10.50.0.11` 至 `10.50.0.20` |
| 数据库与控制机 | 1 台 c7gd.2xlarge：8 vCPU，15 GiB 内存，441 GiB 本地 NVMe 挂载于 `/data`；内网 `10.50.0.10` |
| 构建 | release build，目标 `aarch64-unknown-linux-gnu`，在 Amazon Linux 2023 容器内构建 |
| PostgreSQL | 18.6，`shared_buffers=128MB`，`max_connections=100`，`fsync=on`，`synchronous_commit=on` |
| MySQL | 8.4.11，InnoDB buffer pool 128 MiB，`max_connections=151`，`innodb_flush_log_at_trx_commit=1`，`sync_binlog=1`，binlog 开启 |
| Redis | 8.10.1，单主端点，AOF 开启，`appendfsync=always`，`maxmemory=512mb`，`maxmemory-policy=noeviction`，关闭 RDB 快照 |
| Valkey | 9.0.4，单主端点，AOF 开启，`appendfsync=always`，`maxmemory=512mb`，`maxmemory-policy=noeviction`，关闭 RDB 快照 |
| SQLite | 每轮独立文件，位于测试机 NVMe `/data`，WAL，`synchronous=FULL` |

多进程编排使用 ssh 放置：实例 i 固定运行在第 i 台测试机，监听该机内网 IP。控制进程运行在数据库机或第 1 台测试机，数据库每次只运行一种，数据目录位于数据库机 NVMe。性能命令串行执行，测量期间没有构建或其他测试。每台测试机只有 1 个 vCPU，因此每个实例的 CPU 上限是 1 核，增加实例同时增加总 CPU。

## 运行

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_BENCH_FABRIC_N=10 ./target/release/kxed-fabric-orchestrator
KXED_BENCH_RESIDENT_READYZ=1 ./target/release/kxed-resident-orchestrator
./target/release/kxed-resident-orchestrator account
./target/release/kxed-resident-orchestrator rolling
./target/release/kxed-event-orchestrator
```

HTTP、网络与通道对照单独运行，不与其他性能命令并行：

```bash
./target/release/kxed-gates --http-control
./target/release/kxed-gates --network-control
./target/release/kxed-gates --channel-control
./target/release/kxed-dispatch-orchestrator
```

多机运行把同一构建的 binary 复制到每台机器的同一目录，控制进程从另一目录启动，并在每次运行前为各机器设置不重叠的 PID 起点。ssh launcher 启动前逐台核对目录存在且承载被测进程的实例位硬件画像（`nproc`、`uname -m`、机型）一致；`kxed-fabric-orchestrator` 的第 N+1 个实例位只放 late process，它的画像可以不同，单独写进 `ORCH_CONFIG` 的 `launcher_settings.late_hosts_profile`。首次在某台机器上启动某个 binary 时，launcher 还核对其 SHA-256 与控制进程本地文件一致，不一致拒绝启动。变量与前提见 [实例放置](../docs/BENCH.md#38-实例放置与单实例基线)：

```bash
export KXED_BENCH_LAUNCHER=ssh
export KXED_BENCH_SSH_HOSTS=10.50.0.11,10.50.0.12,10.50.0.13,10.50.0.14,10.50.0.15,10.50.0.16,10.50.0.17,10.50.0.18,10.50.0.19,10.50.0.20
export KXED_BENCH_SSH_USER=ec2-user KXED_BENCH_SSH_BINARY_DIR=/data/kxed-bin KXED_BENCH_SHARED_DIR=/data/kxed-shared
/data/kxed-ctl/kxed-gates
KXED_BENCH_FABRIC_N=10 KXED_BENCH_SSH_HOSTS=$KXED_BENCH_SSH_HOSTS,10.50.0.10 /data/kxed-ctl/kxed-fabric-orchestrator
```

单实例基线在每台测试机上同时运行 `kxed-gates --single-process`，SQLite 临时目录用 `TMPDIR` 指向本地磁盘。

参考环境上的准备、binary 分发、数据库启停、各门禁的运行、日志汇总与清理由 [AWS 运行脚本](aws/README.md) 完成。

| 入口 | 用途 | 验收方法 |
|---|---|---|
| `kxed-gates` | 单进程、双端、framework 与 N=1/2/4/8/10 容量验证 | [B/F/C 门禁](../docs/BENCH.md#3-release-性能门禁) |
| `kxed-fabric-orchestrator` | 编排 `kxed-fabric-node`，验证 Fabric 的真实多进程行为 | [O 门禁](../docs/BENCH.md#34-多进程-fabric-门禁) |
| `kxed-resident-orchestrator` | 编排 `kxed-resident-node`，验证租约、接管、fence 和退出 | [R 门禁](../docs/BENCH.md#35-resident-多进程门禁) |
| `kxed-task-orchestrator` | 验证共享数据源下 Task 与 MapReduce 的完成吞吐和实例分担 | [D 门禁](../docs/BENCH.md#36-共享数据源的持久-task-门禁) |
| `kxed-event-orchestrator` | 验证本机与跨进程的实际监听回调、过载、崩溃重入和排空 | [E 门禁](../docs/BENCH.md#37-event-分发传播与监听者性能) |
| `kxed-dispatch-orchestrator` | 对照原生 Tokio、dispatch、本机与指定 peer Ask 的计算、实例分担和线程利用；`--local-breakdown` 拆分本机轻量调用的每次调用成本 | 诊断入口；不替代 B/F/O/D/E 门禁 |
| `kxed-saturate` | 有界资源在超限负载下持续 60s 的拒绝、内存、描述符与恢复 | [有界资源](../docs/BENCH.md#21-有界资源) |
| `kxed-surfaces` | 协议、Presence、Resident、Livecell 与插件各面的吞吐、分位延迟、外部对照、N 倍率与 2 倍过载，以及进程启动与空闲成本 | [性能面](../docs/BENCH.md#39-性能面) |
| `kxed-livecell-browser` | headless Chrome 中 Livecell 首连、runtime.js 体积、点击到 DOM 的延迟与 morph 耗时，WebSocket echo 对照 | [性能面](../docs/BENCH.md#39-性能面) |

下面三段用到的专用数据源（`KXED_BENCH_SURFACES_*`、`KXED_BENCH_SATURATE_REDIS_URL`、`KXED_BENCH_TASK_DATABASE_URL`）在本机诊断时由仓库根 `compose.yaml` 提供，变量由 `cargo xtask services env [--bench <pg|mysql|redis|valkey>]` 输出，见 [贡献指南](../CONTRIBUTING.md#本地测试服务)；正式验收仍使用上面的 AWS 参考环境。

`kxed-surfaces` 接受性能面编号（`S5 S7 ...`）或 `all`，`--list` 列出编号、面与对照模式。它逐轮输出 `SURFACE`，逐面输出 `SURFACE_SUMMARY` 与 `SURFACE_OVERLOAD`，全部通过时输出 `SURFACES PASS`。

- `KXED_BENCH_SURFACES_N`（默认 `1,10`）、`KXED_BENCH_SURFACES_SECS`（默认 3）与 `KXED_BENCH_SURFACES_REPS`（默认 3）分别覆盖档位、窗口与重复次数，实例放置同样由 `KXED_BENCH_LAUNCHER` 选择。
- 参照画像上另按 BENCH 第 3.9 节的 N=1 下限与 N=10 倍率下限判定，见下文「基线记录与比较」；S24 另按同节的每事件成本上限判定，逐项输出 `SURFACE_BUDGET`。
- S20 测进程启动、空闲与每连接成本，逐模式输出 `SURFACE_COST`，只接受本机放置。

以下四个面需要专用数据源，`all` 包含这四个面，缺少对应变量时在 setup 失败：

| 面 | 变量 |
|---|---|
| S12 | `KXED_BENCH_SURFACES_TASK_PG_URL`、`KXED_BENCH_SURFACES_TASK_MYSQL_URL` 与 `KXED_BENCH_SURFACES_TASK_VALKEY_URL` 分别指向专用的 PostgreSQL、MySQL 与 Valkey（AOF `always`、`noeviction`） |
| S12b | `KXED_BENCH_SURFACES_TASK_TIDB_URL` 指向专用 TiDB |
| S18 | `KXED_BENCH_SURFACES_REDIS_URL` 设为专用单节点 Redis 或 Valkey |
| S23 | `KXED_BENCH_SURFACES_SEARCH_PG_URL`、`KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_URL` 与 `_KEY`、`KXED_BENCH_SURFACES_SEARCH_TYPESENSE_URL` 与 `_KEY`、`KXED_BENCH_SURFACES_SEARCH_CLICKHOUSE_URL` |

`kxed-saturate` 接受边界编号（`L1 L5 ...`）或 `all`，`--list` 列出编号与边界。它逐项输出 `SAT <id> ...` 行，全部通过时输出 `SATURATE PASS`，否则退出码为 1。L37 需要把 `KXED_BENCH_SATURATE_REDIS_URL` 设为专用单节点 Redis 或 Valkey；设置 `KXED_BENCH_SATURATE_TRACE=1` 后每秒向 stderr 打印一次采样。

持久 Task 门禁需要专用 PostgreSQL、MySQL、Redis 或 Valkey 测试数据源。将 `KXED_BENCH_TASK_DATABASE_URL` 设为 `postgres://`、`mysql://`、`redis://` 或 `valkey://` 连接串后运行：

```bash
./target/release/kxed-task-orchestrator
```

四种数据源分别验收，每个 N 使用独立 namespace，进程退出后清理该 namespace 的记录或键，并检查剩余为 0。Redis/Valkey 须使用测试配置表的 AOF 与淘汰配置；异步复制故障切换的持久性限制见 [Redis/Valkey 存储合同](../capabilities/task/REDIS.md)。`--distribution-control` 固定 10 个 App，只让第 2 个 App 具备 scheduling 资格，用于验证 root 协调与 child 计算位于不同实例的场景；它没有 N=1 对照，不替代默认配置的扩容门禁。`--partition` 拉起 3 个 App，把进程 2 与另外两个进程之间的 Fabric 双向切断后各提交一批 Normal 与 MapReduce，判定任务全部完成、校验和一致且恢复后 Fabric 重新汇合；分区注入与 R10 相同，只在 docker 或 ssh 放置的 netfilter 下运行，本机放置输出 `TASK_PARTITION=SKIP`。

## 基线记录与比较

固定下限只能发现大幅退化。`kxed-gates`、`kxed-task-orchestrator` 与 `kxed-surfaces` 还能把本次结果写成机器可读的记录，并与上一次被接受的记录比较：

```bash
KXED_BENCH_RECORD=benchmark/baselines/local-macos-arm64/kxed-gates.json ./target/release/kxed-gates --single-process
KXED_BENCH_BASELINE=benchmark/baselines/local-macos-arm64/kxed-gates.json ./target/release/kxed-gates --single-process
```

| 环境变量 | 用途 |
|---|---|
| `KXED_BENCH_RECORD` | 把本次结果写成 JSON 记录 |
| `KXED_BENCH_BASELINE` | 读取基线记录并逐项比较，回退并入本次失败 |
| `KXED_BENCH_BASELINE_TOLERANCE` | 容差，默认 `0.10`，只接受 `0.01` 至 `0.50`，越界或非数字直接失败 |
| `KXED_BENCH_REVISION` | 写进记录的 revision，缺省为 null |

记录格式 `format = 1`：`tool`、`scope`（backend、轮询间隔、launcher 种类等改变测量含义的参数）、`revision`、`recorded_at_ms`、`host`（os、arch、cpus、product、launcher，ssh 放置另带 `workers` 远端画像）与 `metrics`（`name`、`unit`、`value`、`better`、`host_independent`）。

判定规则：

- `better = higher` 的指标在本次值低于基线的 `1 - 容差` 倍时 FAIL，`lower` 在高于 `1 + 容差` 倍时 FAIL，`info` 只打印。容差端点算通过。
- `tool` 或 `scope` 不同直接报错，不做比较。
- `host` 画像不同时只判定 `host_independent` 的比值类指标，其余逐项记 `UNKNOWN`，并追加一条 `baseline host differs` 失败，提示在本机重新记录基线。
- 只比较两边都有的指标；基线有而本次没测的指标打印 INFO，子集运行合法。

每项输出一行 `BASELINE {json}`，字段为 metric、unit、current、baseline、ratio、better、verdict。

两份已保存的记录可以离线比较，不启动任何负载：

```bash
cargo xtask bench-compare benchmark/baselines/local-macos-arm64/kxed-gates.json /tmp/kxed-gates.json
cargo xtask bench-compare old.json new.json --tolerance 0.2
```

第一个参数是基线，第二个是本次记录。它构建并运行 `kxed-bench-compare`，判定规则与上面的运行时比较相同，`--tolerance` 的取值范围与 `KXED_BENCH_BASELINE_TOLERANCE` 相同。逐项输出 `BASELINE {json}`，每个失败项另起一行 `FAIL ...`，最后一行是 `BENCH_COMPARE PASS` 或 `BENCH_COMPARE FAIL`；有失败项、文件读不了或不是 `format = 1` 的记录时非零退出。

基线文件放在 `benchmark/baselines/<host-label>/<tool>[-<backend>].json`，只在一次被接受的验收运行之后提交，提交时把 `KXED_BENCH_REVISION` 设为该次运行的 commit。

`kxed-surfaces` 的绝对下限与 N=10 倍率只在参照画像（ssh 放置、aarch64、1 vCPU、c7gd.medium）上判定，其他画像逐面输出 `SURFACE_THRESHOLD ... UNKNOWN` 并在最后输出 `SURFACES THRESHOLDS UNKNOWN`。对照模式与 kxed 的比值（`S<n> N<n> <mode>/kxed`，越低越好）和 kxed 自身的 N 倍率与硬件无关，在任何机型上都经基线比较判定。

## 编排与诊断

基准变量都写 `KXED_BENCH_<工具或域>_*`，同一个二进制的变量共用一个前缀（`kxed-surfaces` 用 `KXED_BENCH_SURFACES_*`，`kxed-gates` 的子进程用 `KXED_BENCH_GATES_*`），`cargo xtask code-shape` 拦截 `benchmark/` 下其他前缀的单下划线变量；规则见 [命名规范](../docs/NAMING.md#5-配置键环境变量与-feature)。

| 环境变量 | 用途 |
|---|---|
| `KXED_BENCH_FABRIC_N` | Fabric 编排的进程数，正式容量验收使用 10 |
| `KXED_BENCH_FABRIC_NODE_BIN` | 覆盖 Fabric 节点 binary 路径，默认与 orchestrator 同目录 |
| `KXED_BENCH_RESIDENT_NODE_BIN` | 覆盖 Resident 节点 binary 路径，默认与 orchestrator 同目录 |
| `KXED_BENCH_RESIDENT_READYZ` | 设为 `1` 时增加 quorum 降级后的 readiness 检查 |
| `KXED_BENCH_TASK_DATABASE_URL` | 持久 Task 专用测试库连接串 |
| `KXED_BENCH_TASK_SUSTAINED_MS` | 稳态模式的测量窗口，500 至 600000ms，默认 3000ms |
| `KXED_BENCH_TASK_EMIT` | 设为 `each` 时 mapper 逐个 `emit_child`，用于对照默认的 `emit_children` |
| `KXED_BENCH_TASK_NODES` | 只跑列出的进程数（逗号分隔，1 至 32，多于一个值时必须含 1），用于单面短时复测；只给一个值时不做扩容倍率判定，输出 `DURABLE_TASKS UNKNOWN single N=<n>` |
| `KXED_BENCH_TASK_REPS` | 每档轮数，1 至 100，默认 3；与 `KXED_BENCH_TASK_NODES` 任一被设置时写入基线 scope，不与默认基线比较 |
| `KXED_BENCH_EVENT_NODES` | `kxed-event-orchestrator` 只跑列出的进程数（逗号分隔，1 至 32，不要求含 1），未设置时跑 1、2、4、8、10 |
| `KXED_BENCH_EVENT_REPS` | `kxed-event-orchestrator` 每档轮数，1 至 100，默认 3，各档报中位数（偶数轮取较低的中间值） |
| `KXED_BENCH_EVENT_PAYLOADS` | `kxed-event-orchestrator` 只跑列出载荷的健康轮次（逗号分隔，可取 64、1024、16384），跳过计算与故障阶段，最后仍跑 drain，供配对对照使用 |

`kxed-dispatch-orchestrator --local-breakdown` 只起 1 个 1 线程 App，对 8,192 次轻量调用交替运行 5 轮四种方式：Tokio 直接执行、Tokio 加参数与应答各一次业务载荷编解码往返（与 `#[dispatch]` 同一编码函数，当前为 CBOR）、完整 `#[dispatch]`、参数与应答都是 `u64` 的 `#[dispatch]`。它逐轮输出 `DISPATCH_SAMPLE`，最后输出 `DISPATCH_BREAKDOWN`：各方式的吞吐与每次调用 App CPU 中位数，以及按差值拆出的编解码往返（`payload_codec`）、其余 dispatch 路径（`dispatch_without_codec`）与结构体参数（`struct_arguments`）的份额。

`kxed-surfaces` 的单元测试对每个不依赖外部服务的面、每个模式各起一次服务端并调用 3 次，驱动自带的结果校验随 gate 的 `test` 步运行；依赖外部服务的 S12、S12b、S18、S23 只在 bench 环境运行。

Resident 编排失败会保留并打印临时目录。`node-<index>-<generation>.log` 保存进程 stderr，`store/` 保存带 fence 的实体状态。Fabric 编排失败时，错误信息附带退出进程 stderr 的最后几行。`kxed-gates` 与各节点进程把框架 warn 以上日志写到 stderr，`RUST_LOG` 可覆盖级别；F1d 至 F3 出现存储错误时，错误类别只在这些日志里。网络分区由 Resident 编排的 R10（对称切分）、R11（owner 与一个进程互不可达、第三个进程两边都通）与 `kxed-task-orchestrator --partition` 在 docker 或 ssh 放置下注入，本机放置输出 `R10 partition=SKIP`、`R11 partition=SKIP` 与 `TASK_PARTITION=SKIP`。

阈值、负载、资源统计范围与输出格式由 [性能与容量验收](../docs/BENCH.md) 维护，[验收记录](../docs/verification/README.md) 保存各 revision 的结果。本机临时日志不是阅读结果的前提。新增 benchmark 必须调用产品公开或稳定的内部实现，使用 release build，以退出码和 PASS/FAIL 输出判定结果。
