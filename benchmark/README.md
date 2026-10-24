# benchmark

本目录是 kxed 的 release 性能、容量与多进程运行入口。所有 binary 属于根 Cargo workspace，使用根 `Cargo.lock`，链接产品实现；本文只写怎么跑，不保存运行结果。

判据与阈值见 [性能与容量验收](../docs/BENCH.md)，各 revision 的结果见 [验收记录](../docs/verification/README.md)，AWS 参考环境上的多机运行见 [AWS 运行脚本](aws/README.md)。

## 本机最短路径

只想知道本机改动有没有明显变慢时，按下面的顺序选一条：

1. `cargo xtask perf-smoke`：本机唯一能判定回退的守卫，约 14 分钟，用同一轮里的比值对照宽松上限，输出 `PERF_SMOKE PASS`、`FAIL` 或 `UNKNOWN`，判据见 [BENCH 第 3.10 节](../docs/BENCH.md#310-perf-smoke)。它也是 `cargo xtask release` 的最后一步。
2. 只看某几个面：`cargo build --locked --release -p kxed-bench --bin kxed-surfaces` 后运行 `KXED_BENCH_SURFACES_N=1 ./target/release/kxed-surfaces S3 S4`。本机放置能判定正确性、过载与恢复，N=1 下限只在 AWS 参照画像上判定，本机输出 `SURFACES THRESHOLDS UNKNOWN`。
3. 两份已保存的记录对比：`cargo xtask bench-compare <基线.json> <本次.json>`，见下文「基线记录与比较」。

绝对吞吐与多进程扩容要在 [测试配置](#测试配置) 的 AWS 参考环境上测，macOS 同一宿主的回环网络测不出扩容倍率。

## 测试配置

多机验收使用下列参考环境，每个实例独占一台测试机。每份验收记录写明该次运行的实际系统、编译器与数据库版本。

| 项目 | 配置 |
| --- | --- |
| 区域与网络 | AWS ap-south-1a，同一 VPC 子网 `10.50.0.0/24`，实例间只走内网 IP |
| 测试机 | 10 台 c7gd.medium：Graviton3 1 vCPU，1.8 GiB 可用内存，55 GiB 本地 NVMe 挂载于 `/data`（XFS），8 GiB EBS 根分区；内网 `10.50.0.11` 至 `10.50.0.20` |
| 数据库与控制机 | 1 台 c7gd.2xlarge：8 vCPU，15 GiB 内存，441 GiB 本地 NVMe 挂载于 `/data`；内网 `10.50.0.10` |
| 构建 | release build，目标 `aarch64-unknown-linux-gnu`，在 Amazon Linux 2023 容器内构建 |
| PostgreSQL | 18.6，`shared_buffers=128MB`，`max_connections=100`，`fsync=on`，`synchronous_commit=on` |
| MySQL | 8.4.11，InnoDB buffer pool 128 MiB，`max_connections=151`，`innodb_flush_log_at_trx_commit=1`，`sync_binlog=1`，binlog 开启 |
| Redis | 8.10.1，单主端点，AOF 开启，`appendfsync=always`，`maxmemory=512mb`，`maxmemory-policy=noeviction`，关闭 RDB 快照 |
| Valkey | 9.0.4，单主端点，AOF 开启，`appendfsync=always`，`maxmemory=512mb`，`maxmemory-policy=noeviction`，关闭 RDB 快照 |
| SQLite | 每轮独立文件，位于测试机 NVMe `/data`，WAL，`synchronous=FULL` |

测试机的本地 NVMe 有持续同步写带宽上限，`synchronous=FULL` 下 SQLite 持久路径的吞吐受它限制，实测见 [2026-09-24 AWS 记录](../docs/verification/2026-09-24-aws.md#归因sqlite-延迟-task)；部署 SQLite Task 存储时选同步写带宽足够的盘。

多进程编排使用 ssh 放置：实例 i 固定运行在第 i 台测试机，监听该机内网 IP。控制进程运行在数据库机或第 1 台测试机，数据库每次只运行一种，数据目录位于数据库机 NVMe。性能命令串行执行，测量期间没有构建或其他测试。每台测试机只有 1 个 vCPU，因此每个实例的 CPU 上限是 1 核，增加实例同时增加总 CPU。

## 运行

全部 binary 只接受 release 构建。直接运行的 binary 与部署模板一样设 `MALLOC_ARENA_MAX=2`，launcher 拉起的进程由它自己设置；macOS 不读这个变量。完整门禁按下面的顺序逐个运行，每个 binary 覆盖的章节与成功标记见 [BENCH 第 5 节](../docs/BENCH.md#5-可重复运行命令)：

```bash
cargo build --locked --release -p kxed-bench --bins
export MALLOC_ARENA_MAX=2
./target/release/kxed-gates
KXED_BENCH_FABRIC_N=10 ./target/release/kxed-fabric-orchestrator
KXED_BENCH_RESIDENT_READYZ=1 ./target/release/kxed-resident-orchestrator
./target/release/kxed-resident-orchestrator account
./target/release/kxed-resident-orchestrator rolling
./target/release/kxed-resident-orchestrator storm
./target/release/kxed-resident-orchestrator cold-start
./target/release/kxed-event-orchestrator
./target/release/kxed-task-orchestrator
./target/release/kxed-saturate all
./target/release/kxed-surfaces all
./target/release/kxed-surfaces soak
./target/release/kxed-livecell-browser
```

HTTP、网络与通道对照单独运行，不与其他性能命令并行：

```bash
./target/release/kxed-gates --http-control
./target/release/kxed-gates --network-control
./target/release/kxed-gates --channel-control
./target/release/kxed-dispatch-orchestrator
```

| 入口 | 用途 | 验收方法 |
|---|---|---|
| `cargo xtask perf-smoke` | 本机短时冒烟：3 次 `kxed-gates --single-process`、16KiB 通道对照与 N=1 的十二个性能面，按同轮比值判定；`--one-vcpu` 在限 1 个 CPU 的 Linux 容器里运行同一组测量 | [perf-smoke](../docs/BENCH.md#310-perf-smoke) |
| `kxed-gates` | 单进程、双端、framework 与 N=1/2/4/8/10 容量验证 | [B/F/C 门禁](../docs/BENCH.md#3-release-性能门禁) |
| `kxed-fabric-orchestrator` | 编排 `kxed-fabric-node`，验证 Fabric 的真实多进程行为 | [O 门禁](../docs/BENCH.md#34-多进程-fabric-门禁) |
| `kxed-resident-orchestrator` | 编排 `kxed-resident-node`，验证租约、接管、fence 和退出；`account` 子命令跑 C1，`rolling` 子命令跑 R12 | [R 门禁](../docs/BENCH.md#35-resident-多进程门禁)、[C1](../docs/RELIABILITY.md#c1-账号长连接) |
| `kxed-task-orchestrator` | 验证共享数据源下 Task 与 MapReduce 的完成吞吐和实例分担，`--partition` 与 `--datasource-partition` 注入分区 | [D 门禁](../docs/BENCH.md#36-共享数据源的持久-task-门禁)、[T-DS](../docs/RELIABILITY.md#t-ds-task-数据源分区) |
| `kxed-event-orchestrator` | 验证本机与跨进程的实际监听回调、过载、崩溃重入和排空 | [E 门禁](../docs/BENCH.md#37-event-分发传播与监听者性能) |
| `kxed-dispatch-orchestrator` | 对照原生 Tokio、dispatch、本机与指定 peer Ask 的计算、实例分担和线程利用；`--local-breakdown` 拆分本机轻量调用的每次调用成本；`--faults` 在调用途中 SIGKILL 与 SIGSTOP 执行进程 | 诊断入口；不替代 B/F/O/D/E 门禁；`--faults` 见 [D-F](../docs/RELIABILITY.md#d-f-dispatch-执行进程故障) |
| `kxed-saturate` | 有界资源在超限负载下持续 60s 的拒绝、内存、描述符与恢复 | [有界资源](../docs/BENCH.md#21-有界资源) |
| `kxed-surfaces` | 协议、Presence、Resident、Livecell 与插件各面的吞吐、分位延迟、外部对照、N 倍率与 2 倍过载，以及进程启动与空闲成本 | [性能面](../docs/BENCH.md#39-性能面) |
| `kxed-livecell-browser` | headless Chrome 中 Livecell 首连、runtime.js 体积、点击到 DOM 的延迟与 morph 耗时，WebSocket echo 对照 | [性能面](../docs/BENCH.md#39-性能面) |
| `kxed-bench-compare` | 离线比较两份基线记录，由 `cargo xtask bench-compare` 构建并运行 | [基线记录与比较](../docs/BENCH.md#51-基线记录与比较) |
| `kxed-fabric-node`、`kxed-resident-node` | 编排拉起的被测进程，不单独运行；默认从编排 binary 的同一目录解析 | 随对应编排判定 |

下面三段用到的专用数据源（`KXED_BENCH_SURFACES_*`、`KXED_BENCH_SATURATE_REDIS_URL`、`KXED_BENCH_SATURATE_TASK_PG_URL`、`KXED_BENCH_TASK_DATABASE_URL`）在本机诊断时由仓库根 `compose.yaml` 提供，变量由 `cargo xtask services env [--bench <pg|mysql|redis|valkey>]` 输出，见 [贡献指南](../CONTRIBUTING.md#本地测试服务)；正式验收仍使用上面的 AWS 参考环境。

`kxed-surfaces` 接受性能面编号（`S5 S7 ...`）或 `all`，`--list` 列出编号、面与对照模式。它逐轮输出 `SURFACE`，逐面输出 `SURFACE_SUMMARY` 与 `SURFACE_OVERLOAD`，全部通过时输出 `SURFACES PASS`。

- `KXED_BENCH_SURFACES_N`（默认 `1,10`）、`KXED_BENCH_SURFACES_SECS`（默认 3）与 `KXED_BENCH_SURFACES_REPS`（默认 3）分别覆盖档位、窗口与重复次数，实例放置同样由 `KXED_BENCH_LAUNCHER` 选择。
- 参照画像上另按 N=1 下限与 N=10 倍率下限判定，判定范围见 [BENCH 第 5.1 节](../docs/BENCH.md#51-基线记录与比较)；S24 另按每事件成本上限判定，逐项输出 `SURFACE_BUDGET`。
- S20 测进程启动、空闲与每连接成本，逐模式输出 `SURFACE_COST`，只接受本机放置。构建成本不由它测：在独立的 `CARGO_TARGET_DIR` 中冷编译 `kxed-example-hello` 的 release，再 touch 入口重编一次，报告两次墙钟耗时与二进制大小。

以下四个面需要专用数据源，`all` 包含这四个面，缺少对应变量时在 setup 失败：

| 面 | 变量 |
|---|---|
| S12 | `KXED_BENCH_SURFACES_TASK_PG_URL`、`KXED_BENCH_SURFACES_TASK_MYSQL_URL` 与 `KXED_BENCH_SURFACES_TASK_VALKEY_URL` 分别指向专用的 PostgreSQL、MySQL 与 Valkey（AOF `always`、`noeviction`） |
| S12b | `KXED_BENCH_SURFACES_TASK_TIDB_URL` 指向专用 TiDB |
| S18 | `KXED_BENCH_SURFACES_REDIS_URL` 设为专用单节点 Redis 或 Valkey |
| S23 | `KXED_BENCH_SURFACES_SEARCH_PG_URL`、`KXED_BENCH_SURFACES_SEARCH_MEILISEARCH_URL` 与 `_KEY`、`KXED_BENCH_SURFACES_SEARCH_TYPESENSE_URL` 与 `_KEY`、`KXED_BENCH_SURFACES_SEARCH_CLICKHOUSE_URL` |

`kxed-saturate` 接受边界编号（`L1 L5 ...`）或 `all`，`--list` 列出编号与边界。它逐项输出 `SAT <id> ...` 行，全部通过时输出 `SATURATE PASS`，否则退出码为 1。L37 需要把 `KXED_BENCH_SATURATE_REDIS_URL` 设为专用单节点 Redis 或 Valkey；L40-redis 同样读 `KXED_BENCH_SATURATE_REDIS_URL`，L40-sql 读 `KXED_BENCH_SATURATE_TASK_PG_URL`（专用 PostgreSQL，库里已有 Task 表），它们除 `SAT` 行外输出 `STORE` 行（存储占用与回收后的残留），判据见 [BENCH 第 2.1 节](../docs/BENCH.md#21-有界资源)；设置 `KXED_BENCH_SATURATE_TRACE=1` 后每秒向 stderr 打印一次采样。

持久 Task 门禁需要专用 PostgreSQL、MySQL、Redis 或 Valkey 测试数据源。将 `KXED_BENCH_TASK_DATABASE_URL` 依次设为 `postgres://`、`mysql://`、`redis://` 与 `valkey://` 连接串，每种各运行一次：

```bash
./target/release/kxed-task-orchestrator
```

四种数据源分别验收，每个 N 使用独立 namespace，进程退出后清理该 namespace 的记录或键，并检查剩余为 0。Redis/Valkey 端点使用 AOF `always`、512 MiB `maxmemory` 与 `noeviction`；异步复制故障切换的持久性限制见 [Redis/Valkey 存储合同](../capabilities/task/REDIS.md)。`--distribution-control` 固定 10 个 App，只让第 2 个 App 具备 scheduling 资格，用于验证 root 协调与 child 计算位于不同实例的场景；它没有 N=1 对照，不替代默认配置的扩容门禁。`--partition` 拉起 3 个 App，把进程 2 与另外两个进程之间的 Fabric 双向切断后各提交一批 Normal 与 MapReduce，判定任务全部完成、校验和一致且恢复后 Fabric 重新汇合；分区注入与 R10 相同，只在 docker 或 ssh 放置的 netfilter 下运行，本机放置输出 `TASK_PARTITION=SKIP`。

## 实例放置

多进程 binary 通过 `KXED_BENCH_LAUNCHER` 选择实例放置：

| 值 | 放置 | 变量 |
|---|---|---|
| `local`（默认） | 本机子进程，回环地址与临时端口 | 无；同时设置 docker 或 ssh 变量时拒绝启动 |
| `docker` | 每实例一个容器，独立网络命名空间、固定 IP 与专属 cpuset；控制进程须与容器共享 PID namespace | 必需 `KXED_BENCH_DOCKER_IMAGE`、`KXED_BENCH_DOCKER_NETWORK`、`KXED_BENCH_DOCKER_SUBNET`、`KXED_BENCH_DOCKER_CPU_BASE`；可选 `KXED_BENCH_DOCKER_CPUS_PER_NODE`（默认 1）、`KXED_BENCH_DOCKER_MEMORY`、`KXED_BENCH_DOCKER_VOLUMES`、`KXED_BENCH_DOCKER_BINARY_DIR`（默认 `/target/release`）、`KXED_BENCH_DOCKER_NETFILTER_IMAGE`（提供 `iptables-restore` 的本地镜像，设置后才能注入网络分区） |
| `ssh` | 实例 i 固定在 `KXED_BENCH_SSH_HOSTS` 的第 i 台机器，监听该机器的内网 IP | 必需 `KXED_BENCH_SSH_HOSTS`（逗号分隔、不重复的 IPv4）与 `KXED_BENCH_SSH_BINARY_DIR`；可选 `KXED_BENCH_SSH_USER`、`KXED_BENCH_SSH_NETFILTER`（设为 `1` 才能注入网络分区：经 ssh 在测试机上执行 `sudo -n iptables-restore`，整张 filter 表被替换，只用于除分区规则外没有防火墙规则的专用测试机） |

隔离模式使用固定端口：集群 7900、gossip 7901、HTTP 8080、业务 TCP 9000、UDP 9001、echo 7000。容器启动与 ssh 建连只推迟共同起跑时刻和启动超时，额外 5s，测量窗口不变。`KXED_BENCH_SHARED_DIR` 是控制进程与全部实例在同一路径可读写的目录；Resident 等需要共享工作目录的编排在隔离模式下必须设置，docker 模式下它必须位于可写的 `KXED_BENCH_DOCKER_VOLUMES` 挂载内。

ssh 模式的前提：

- 每台机器的 `KXED_BENCH_SSH_BINARY_DIR` 存放与控制进程同一构建的 binary。启动前逐台检查该目录与共享目录。
- 主机数不少于编排的实例位数：`kxed-fabric-orchestrator` 需要 N+1 台，其余编排需要各自的最大 N。
- 启动时按 binary 目录清理上次中断遗留的 worker。控制进程从该目录运行在任一目标机上时直接报错，否则会先杀掉自己。
- 信号按 worker 自报的 PID 发送。不同机器报告相同 PID 时直接失败，因此每次运行前给各机器设置不重叠的 PID 起点，Linux 上写 `kernel.ns_last_pid`。
- 跨机器延迟用各机器的墙钟计算，包含 NTP 偏差。接收端时钟慢于发送端时该次延迟记为 0，投递正确性只看 run、sequence 与 payload。
- binary 分发之后、第一项测量之前，在全部测试机与控制机上清一次页缓存（Linux 上 `sync; echo 3 > /proc/sys/vm/drop_caches`），之后各项不再清。刚写入磁盘的 binary 直接从页缓存执行时，c7gd.medium 上的 iTLB 缺失是重新读入后的 3 到 4 倍，同一 binary 的完成数相差约 2%（[HTTP 公共路径记录](../docs/verification/2026-10-08-aws-http-path.md#页缓存与-itlb)）。`aws/run.sh` 的 `push-bin` 结束时执行这一步。`d12a3841` 起的 ssh 放置记录按这一前提测量，此前的记录没有这一步，跨记录对比含这一差异。

ssh launcher 启动前逐台核对目录存在且承载被测进程的实例位硬件画像（`nproc`、`uname -m`、机型）一致；`kxed-fabric-orchestrator` 的第 N+1 个实例位只放 late process，它的画像可以不同，单独写进 `ORCH_CONFIG` 的 `launcher_settings.late_hosts_profile`。首次在某台机器上启动某个 binary 时，launcher 还核对其 SHA-256 与控制进程本地文件一致，不一致拒绝启动。多机运行把同一构建的 binary 复制到每台机器的同一目录，控制进程从另一目录启动：

```bash
export KXED_BENCH_LAUNCHER=ssh
export KXED_BENCH_SSH_HOSTS=10.50.0.11,10.50.0.12,10.50.0.13,10.50.0.14,10.50.0.15,10.50.0.16,10.50.0.17,10.50.0.18,10.50.0.19,10.50.0.20
export KXED_BENCH_SSH_USER=ec2-user KXED_BENCH_SSH_BINARY_DIR=/data/kxed-bin KXED_BENCH_SHARED_DIR=/data/kxed-shared
/data/kxed-ctl/kxed-gates
KXED_BENCH_FABRIC_N=10 KXED_BENCH_SSH_HOSTS=$KXED_BENCH_SSH_HOSTS,10.50.0.10 /data/kxed-ctl/kxed-fabric-orchestrator
```

单实例基线在每台测试机上同时运行 `kxed-gates --single-process`，SQLite 临时目录用 `TMPDIR` 指向本地磁盘。参考环境上的 ssh 授权、NFS 共享目录、binary 分发与摘要核对、PID 起点、数据库启停、ENA 采集与清理由 [AWS 运行脚本](aws/README.md) 完成。

## 锚点交替对照

perf-smoke 的上限要放宽、或者需要判断一项变慢是否来自代码时，在同一台机器上把 HEAD 与锚点 revision 交替运行同一组测量。本机对照在 [BENCH 第 3.10 节](../docs/BENCH.md#310-perf-smoke) 的校准画像主机上进行，工作区干净，或只含待提交改动（记录里写明实测的树与记录所命名提交的差异）；把锚点检出到独立 worktree，两个检出各用自己的默认 `target/` 构建，用完删除 worktree：

```bash
git worktree add .claude/worktrees/perf-anchor 0c223554
cargo build --locked --release -p kxed-bench --bin kxed-gates --bin kxed-surfaces   # 主检出与 worktree 各运行一次
```

每轮在两个检出目录里依次运行该检出的 binary，命令与 perf-smoke 同一口径；奇数轮先跑 HEAD，偶数轮先跑锚点。

S9 与 S10 用锚点 `0c223554`，共 6 轮：

```bash
./target/release/kxed-gates --single-process
KXED_BENCH_SURFACES_N=1 KXED_BENCH_SURFACES_SECS=2 KXED_BENCH_SURFACES_REPS=3 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S9 S10
```

- S10：取每轮 `SURFACE_SUMMARY` 中 S10 对照（`tokio`）一行的 `ratio_vs_kxed`，比较两侧 6 轮的中位数。
- S9：按同一轮 `kxed-gates` 的 `B0 host_round_trip` 除以 S9 kxed 一行的 `median_ops_per_second` 归一。单次 B0 受主机负载影响大，同时比较两侧 S9 kxed 吞吐的 6 轮中位数。

S4-plain 用锚点 `ce0ccf10`，两侧各 3 次：

```bash
KXED_BENCH_SURFACES_N=1 KXED_BENCH_SURFACES_SECS=2 KXED_BENCH_SURFACES_REPS=3 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S3 S4
```

S4-plain 取每轮 `SURFACE_SUMMARY` 中 S4 `plain` 一行的 `ratio_vs_kxed`，S3 取 axum 对照一行的 `ratio_vs_kxed`。HEAD 的 S4-plain 中位数比锚点高 5% 以内时记为测量波动；高过 5% 时看同轮 S3：S3 同步升高归属公共 HTTP 路径，否则归属鉴权链。

HEAD 比锚点慢不超过 5% 的项按 BENCH 第 3.10 节的重定规则处理；超过的项先在 [已知问题](../docs/KNOWN-ISSUES.md) 登记变慢与归属。结果写进以 revision 命名的记录并登记 [验收记录索引](../docs/verification/README.md)，记录写明每轮的原始比值、吞吐与运行前 1 分钟的 load average。

只在 AWS 1 vCPU 上出现的回退要在一台 c7gd.medium 上用 `aws/run.sh` 同机交替：两个 revision 各 `push-bin` 到独立目录，F1d、F3 用 `single one` 各 3 次，性能面用 `KXED_BENCH_SURFACES_N=1` 的 `multi <label> surfaces <面>` 各 3 次，写法见 [AWS 运行脚本的示例](aws/README.md#示例)。

perf-smoke 放宽判定的拦截能力在真实运行上复现时，在当前 HEAD 的独立 worktree 里改测量一侧注入回退，用该 worktree 的 `cargo xtask perf-smoke` 各跑一次，三次都应判 FAIL，结果写进以 revision 命名的记录：

- S16：在 `benchmark/src/bin/surfaces/sweep/mod.rs` 的 `budget_inputs` 里把 `cpu_us_per_op` 乘 1.4，校准主机上约 62µs 升到 86µs 以上；
- 过载恢复：在 `benchmark/src/bin/surfaces/sweep/overload.rs` 里把读到的恢复完成数乘 0.7；
- F2：在 `benchmark/src/bin/gates/framework/jobs.rs` 的 cancel 循环里每次 `cancel` 前加 1.1ms 的 `std::thread::sleep`，cancel 稳定低于 1,000/s。

回退区间的旧 binary 不能直接拿来跑：S16 的 `SURFACE_BUDGET` 输出在 `46379d72` 才加入，更早的 `kxed-surfaces` 只会因缺行判 FAIL。

## 1 vCPU 容器冒烟

`cargo xtask perf-smoke --one-vcpu` 在限 1 个 CPU 的 Linux 容器里运行与本机冒烟相同的测量，用于在不跑 AWS 的轮次里提前发现只在 1 vCPU 上出现的回退，判定与校准见 [BENCH 第 3.10 节](../docs/BENCH.md#1-vcpu-容器冒烟)：

```bash
KXED_BENCH_DOCKER_IMAGE=<本地 Linux 镜像> cargo xtask perf-smoke --one-vcpu
```

- 前置：Docker 或 OrbStack，`KXED_BENCH_DOCKER_IMAGE` 指向本地已有的 Linux 镜像（与 docker 放置同一个变量），镜像里有 rustup 与 `rust-toolchain.toml` 固定的 rustc；缺变量或镜像不在本地时直接失败。
- 构建：macOS 产物不能在 Linux 容器里运行，xtask 先起一个不限核的容器，把仓库挂到 `/src`，在 named volume `kxed-perf-smoke-target`（`CARGO_TARGET_DIR=/target`）与 `kxed-perf-smoke-cargo`（`CARGO_HOME=/cargo`）里构建 `kxed-gates` 与 `kxed-surfaces`，不碰本机 `target/`。
- 测量：每个 bench 进程在 `docker run --cpus 1 --cpuset-cpus 1` 的容器里运行，客户端、被测进程与对照实现共用这一个 CPU；运行内容与本机冒烟相同（3 次 `kxed-gates --single-process`、通道对照与同一组 N=1 性能面），环境变量经 `docker run -e` 传入。

## 基线记录与比较

`kxed-gates`、`kxed-task-orchestrator` 与 `kxed-surfaces` 能把本次结果写成机器可读的记录，并与上一次被接受的记录比较；记录格式与判定规则见 [BENCH 第 5.1 节](../docs/BENCH.md#51-基线记录与比较)：

```bash
KXED_BENCH_RECORD=/tmp/kxed-gates-baseline.json ./target/release/kxed-gates --single-process
KXED_BENCH_BASELINE=/tmp/kxed-gates-baseline.json ./target/release/kxed-gates --single-process
```

| 环境变量 | 用途 |
|---|---|
| `KXED_BENCH_RECORD` | 把本次结果写成 JSON 记录 |
| `KXED_BENCH_BASELINE` | 读取基线记录并逐项比较，回退并入本次失败 |
| `KXED_BENCH_BASELINE_TOLERANCE` | 容差，默认 `0.10`，只接受 `0.01` 至 `0.50`，越界或非数字直接失败 |
| `KXED_BENCH_REVISION` | 写进记录的 revision，缺省为 null |

两份已保存的记录可以离线比较，不启动任何负载：

```bash
cargo xtask bench-compare /tmp/kxed-gates-baseline.json /tmp/kxed-gates.json
cargo xtask bench-compare old.json new.json --tolerance 0.2
```

第一个参数是基线，第二个是本次记录。它构建并运行 `kxed-bench-compare`，`--tolerance` 的取值范围与 `KXED_BENCH_BASELINE_TOLERANCE` 相同。逐项输出 `BASELINE {json}`，每个失败项另起一行 `FAIL ...`，最后一行是 `BENCH_COMPARE PASS` 或 `BENCH_COMPARE FAIL`；有失败项、文件读不了或不是 `format = 1` 的记录时非零退出。仓库不保存基线文件；运行者在一次被接受的验收运行之后自行保存记录，记录时把 `KXED_BENCH_REVISION` 设为该次运行的 commit。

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

`kxed-dispatch-orchestrator --local-breakdown` 只起 1 个 1 线程 App，对 8,192 次轻量调用交替运行 5 轮四种方式：Tokio 直接执行、Tokio 加参数与应答各一次业务载荷编解码往返（与 `#[dispatch]` 同一编码函数，当前为 CBOR）、完整 `#[dispatch]`、参数与应答都是 `u64` 的 `#[dispatch]`。它逐轮输出 `DISPATCH_SAMPLE`，最后输出 `DISPATCH_BREAKDOWN`：各方式的吞吐与每次调用 App CPU 中位数，以及按差值拆出的编解码往返（`payload_codec`）、其余 dispatch 路径（`dispatch_without_codec`）与结构体参数（`struct_arguments`）的份额。1 vCPU 上每个样本的窗口只有十几毫秒，拆分出的小份额可信度低，比较时多跑几次。

`kxed-surfaces` 的单元测试对每个不依赖外部服务的面、每个模式各起一次服务端并调用 3 次，驱动自带的结果校验随 gate 的 `test` 步运行；依赖外部服务的 S12、S12b、S18、S23 只在 bench 环境运行。

Resident 编排失败会保留并打印临时目录。`node-<index>-<generation>.log` 保存进程 stderr，`store/` 保存带 fence 的实体状态。Fabric 编排失败时，错误信息附带退出进程 stderr 的最后几行。`kxed-gates` 与各节点进程把框架 warn 以上日志写到 stderr，`RUST_LOG` 可覆盖级别；F1d 至 F3 出现存储错误时，错误类别只在这些日志里。Event 诊断可用 `--nodes 1` 或 `--nodes 2` 单独复现，单个 N 的结果不能替代完整矩阵。网络分区由 Resident 编排的 R10（对称切分）、R11（owner 与一个进程互不可达、第三个进程两边都通）与 `kxed-task-orchestrator --partition` 在 docker 或 ssh 放置下注入，本机放置输出 `R10 partition=SKIP`、`R11 partition=SKIP` 与 `TASK_PARTITION=SKIP`。

新增 benchmark 必须调用产品公开或稳定的内部实现，使用 release build，以退出码和 PASS/FAIL 输出判定结果。本机临时日志不是阅读结果的前提。
