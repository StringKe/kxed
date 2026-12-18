# 运行性能测试

本地回归先跑 `cargo xtask perf-smoke`。吞吐量和扩容测试要记录主机、构建和存储配置，再按[验收标准](docs/BENCH.md)判定。多机运行见 [AWS 脚本](aws/README.md)。

## 先选要回答的问题

- 查某次改动会不会让同机请求变慢，先跑下表的 `perf-smoke`。查看失败指标对应的负载和对照值。
- 查某条路径能否承受目标流量，按[运行命令](#运行)选对应二进制。分别记录预热、稳态、过载和恢复阶段，保留拒绝数和尾延迟。
- 已有两次运行的 JSON 文件时，直接[比较基线](#基线记录与比较)。有原始多机日志时用[离线汇总脚本](aws/README.md)重建表格，无需连接云主机。

## 本机最短路径

| 场景 | 执行命令 | 说明 |
| --- | --- | --- |
| 本机回归冒烟 | `cargo xtask perf-smoke` | 约 14 分钟，按同轮对照比值拦截性能回退，输出 `PERF_SMOKE PASS`、`FAIL` 或 `UNKNOWN`（见 [BENCH 第 3.10 节](docs/BENCH.md#310-perf-smoke)） |
| 单测指定性能面 | `cargo build --locked --release -p kxed-bench --bin kxed-surfaces && KXED_BENCH_SURFACES_N=1 ./target/release/kxed-surfaces S3 S4` | 单独验证指定面的正确性、2 倍过载与稳态恢复 |
| 确定性指令数对比 | `KXED_BENCH_DOCKER_IMAGE=kxed-perf-image:local cargo xtask perf-smoke --icount` | 统计每操作指令数与指令缓存缺失，不受宿主机负载波动影响（见[每请求指令数](#每请求指令数)） |

### 文本、错误响应与排行榜

运行 `cargo build --locked --release -p kxed-bench --bin kxed-micro-hotpaths`，然后执行以下命令。比较不同版本时使用同一份基准程序源码，交替执行两个版本。

- `./target/release/kxed-micro-hotpaths --messages` 测 32 字符预览和同一字段的多条错误解码。先预热一次，再取九次中位数。输入构造和解码后的内容核对不计入耗时。
- `./target/release/kxed-micro-hotpaths --batch` 测批量筛选，覆盖单值、短列表和一万项的文本与数组，分别核对首次出现顺序和去重后超限的首个计数。输入构造不计入耗时，预热后取九次中位数。
- `./target/release/kxed-micro-hotpaths --states` 测同时给 `BadgeColumn` 和 `TextEntry` 登记状态文案与颜色的耗时。输入覆盖 1 到 8,192 次登记，包含重复覆盖与全部不同两种分布，预热后取九次中位数。
- `./target/release/kxed-micro-hotpaths --sorted` 测 5,000 人的排行榜，分别统计写入、前十名、连续查名次、加分和加分后立即查名次。最后一项按每对操作计时。

### 流式授权与 RPC 入参

在同一台机器上，使用相同的测试代码交替运行待比较版本。两项都从进程内调用，不含网络耗时。

```bash
cargo test --locked --release -p kxed-runtime --features procedure-host,procedure-client,testing --lib bench_bound_subscription_rechecks -- --ignored --nocapture
cargo test --locked --release -p kxed-runtime --features procedure-host,procedure-client,testing --lib bench_session_value_dispatch -- --ignored --nocapture
```

- 第一项用暂停的 Tokio 时钟推进一个 15 秒周期，从 16 到 65,536 条订阅各绑定一条不同记录。用系统单调时钟测一轮复查，核对读取次数，再取五轮每条耗时的中位数。
- 第二项在请求已解码后调用 `Session::call`，传入 16 字节至 1 MiB 的字符串并检查返回长度。请求构造在计时外，每次调用的耗时取九轮中位数。

## 测试配置

正式多机扩容与绝对吞吐验收使用以下 AWS 参考环境，每个被测实例独占一台 1 vCPU 物理隔离主机：

| 项目 | 参考规格 |
| --- | --- |
| 区域与内网 | AWS `ap-south-1a`，同子网 `10.50.0.0/24` 纯内网互通 |
| 被测实例（10 台） | `c7gd.medium`（Graviton3 1 vCPU，1.8 GiB 可用内存，55 GiB 本地 NVMe XFS `/data`，`10.50.0.11..20`） |
| 控制与数据库机 | `c7gd.2xlarge`（8 vCPU，15 GiB 内存，441 GiB 本地 NVMe `/data`，`10.50.0.10`） |
| 编译目标 | Amazon Linux 2023 容器内构建 `aarch64-unknown-linux-gnu` release 二进制 |
| PostgreSQL / MySQL | PG 18.6（`fsync=on, synchronous_commit=on`）；MySQL 8.4.11（`innodb_flush_log_at_trx_commit=1, sync_binlog=1`） |
| Redis / Valkey / SQLite | Redis 8.10.1 与 Valkey 9.0.4（`appendfsync=always, noeviction`）；SQLite 独立 NVMe 文件（WAL，`synchronous=FULL`） |

## 运行

所有基准二进制强制要求 `--release` 构建，Linux 环境统一导出 `MALLOC_ARENA_MAX=2`。完整门禁按以下顺序串行执行（对应判据见 [BENCH 第 5 节](docs/BENCH.md#5-可重复运行命令)）：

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
./target/release/kxed-task-orchestrator
./target/release/kxed-event-orchestrator
./target/release/kxed-saturate all
./target/release/kxed-surfaces all
./target/release/kxed-surfaces soak
./target/release/kxed-livecell-browser
```

协议栈与调度开销对照命令单独串行执行，不与业务基准并发：

```bash
./target/release/kxed-gates --http-control
./target/release/kxed-gates --network-control
./target/release/kxed-gates --channel-control
./target/release/kxed-dispatch-orchestrator
```

各二进制入口职责如下：

| 入口 | 核心职责 | 判据文档 |
| --- | --- | --- |
| `cargo xtask perf-smoke` | 本机 14 分钟同轮比值冒烟（支持 `--one-vcpu` 单核容器与 `--icount` 指令计数） | [perf-smoke](docs/BENCH.md#310-perf-smoke) |
| `kxed-gates` | 单进程微基准、框架 SQLite/内存 Task 与多进程容量 sweep | [B/F/C 门禁](docs/BENCH.md#3-release-性能门禁) |
| `kxed-fabric-orchestrator` | 驱动 `kxed-fabric-node` 验证多节点汇合、流控、死节点摘除与 O7 超限保护 | [O 门禁](docs/BENCH.md#34-多进程-fabric-门禁) |
| `kxed-resident-orchestrator` | 驱动 `kxed-resident-node` 验证租约、冻结、崩溃接管、分区与 C1 账号连接 | [R 门禁](docs/BENCH.md#35-resident-多进程门禁)、[C1](../docs/maintainers/RELIABILITY.md#c1-账号长连接) |
| `kxed-task-orchestrator` | 四后端共享存储下的持久 Task 与 MapReduce 扩容及 `--[datasource-]partition` | [D 门禁](docs/BENCH.md#36-共享数据源的持久-task-门禁)、[T-DS](../docs/maintainers/RELIABILITY.md#t-ds-task-数据源分区) |
| `kxed-event-orchestrator` | 本机与跨节点 Event 回调吞吐、慢消费背压隔离、崩溃重入与排空 | [E 门禁](docs/BENCH.md#37-event-分发传播与监听者性能) |
| `kxed-dispatch-orchestrator` | 对照 Tokio、`#[dispatch]` 与 Ask 开销（`--local-breakdown`）及 `--faults` 故障注入 | [D-F](../docs/maintainers/RELIABILITY.md#d-f-dispatch-执行进程故障) |
| `kxed-saturate` | 有界资源超限持续施压 60s 的拒绝、内存、句柄与恢复验证 | [有界资源](docs/BENCH.md#21-有界资源) |
| `kxed-surfaces` / `kxed-livecell-browser` | 全协议与插件性能面、2 倍过载、进程成本、2h soak 及 Chrome 点击 morph 测量 | [性能面](docs/BENCH.md#39-性能面) |
| `kxed-bench-compare` | 离线对比两份 JSON 基线记录（由 `cargo xtask bench-compare` 调用） | [基线记录与比较](docs/BENCH.md#51-基线记录与比较) |

依赖外部数据库或检索引擎的用例需注入以下连接串（本机诊断可用 `cargo xtask services env` 生成，见 [贡献指南](../CONTRIBUTING.md#本地测试服务)）：

| 用例或工具 | 必需环境变量 |
| --- | --- |
| `kxed-surfaces` S12 / S26b | `KXED_BENCH_SURFACES_TASK_PG_URL`（S26b 共用）、`KXED_BENCH_SURFACES_TASK_MYSQL_URL`、`KXED_BENCH_SURFACES_TASK_VALKEY_URL` |
| `kxed-surfaces` S12b / S18 | `KXED_BENCH_SURFACES_TASK_TIDB_URL`（S12b）；`KXED_BENCH_SURFACES_REDIS_URL`（S18） |
| `kxed-surfaces` S23 | `KXED_BENCH_SURFACES_SEARCH_PG_URL` 及 `_MEILISEARCH_URL/_KEY`、`_TYPESENSE_URL/_KEY`、`_CLICKHOUSE_URL` |
| `kxed-saturate` L37 / L40 | `KXED_BENCH_SATURATE_REDIS_URL`（L37、L40-redis）；`KXED_BENCH_SATURATE_TASK_PG_URL`（L40-sql） |
| `kxed-task-orchestrator` | `KXED_BENCH_TASK_DATABASE_URL`，依次指向 PG、MySQL、Redis、Valkey 各跑一轮 |

## 实例放置

多进程编排通过 `KXED_BENCH_LAUNCHER` 切换三种放置后端。隔离放置统一占用集群端口 `7900`、gossip `7901`、HTTP `8080`、TCP `9000` 与 UDP `9001`：

| 取值 | 放置机制 | 核心配置变量 |
| --- | --- | --- |
| `local`（默认） | 本机多子进程加回环临时端口 | 无需额外变量；若残留 docker 或 ssh 变量则直接拒绝启动 |
| `docker` | 每实例独立容器、网络命名空间与绑核（控制进程共享 PID 命名空间） | 必填 `KXED_BENCH_DOCKER_{IMAGE,NETWORK,SUBNET,CPU_BASE}`；分区需 `_NETFILTER_IMAGE` |
| `ssh` | 实例 `i` 固定部署于第 `i` 台内网主机 | 必填 `KXED_BENCH_SSH_{HOSTS,BINARY_DIR}`；可选 `_USER`、`_NETFILTER=1`、`_QMP` 与 `KXED_BENCH_SHARED_DIR` |

SSH 多机放置执行约束：

- 启动前自动校验各机二进制 SHA-256、硬件画像一致性与共享目录可达性，并分配互不重叠的 `kernel.ns_last_pid`。
- 控制进程必须从不同于 `BINARY_DIR` 的目录启动，防止清理残留 worker 时误杀自身。
- 分发新二进制后、首轮测量前须全集群执行 `sync; echo 3 > /proc/sys/vm/drop_caches`（`aws/run.sh` 的 `push-bin` 已内置），消除页缓存直接执行的 iTLB 抖动。
- Apple Silicon 开发机可通过 `cargo xtask vm up / build / push / run` 拉起四台独立内核与 QMP 接口的 QEMU Linux 虚拟机模拟 SSH 放置。

```bash
export KXED_BENCH_LAUNCHER=ssh
export KXED_BENCH_SSH_HOSTS=10.50.0.11,10.50.0.12,10.50.0.13,10.50.0.14,10.50.0.15,10.50.0.16,10.50.0.17,10.50.0.18,10.50.0.19,10.50.0.20
export KXED_BENCH_SSH_USER=ec2-user KXED_BENCH_SSH_BINARY_DIR=/data/kxed-bin KXED_BENCH_SHARED_DIR=/data/kxed-shared
/data/kxed-ctl/kxed-gates
KXED_BENCH_FABRIC_N=10 KXED_BENCH_SSH_HOSTS=$KXED_BENCH_SSH_HOSTS,10.50.0.10 /data/kxed-ctl/kxed-fabric-orchestrator
```

## 锚点交替对照

排查某项比值变化或申请调整 `perf-smoke` 上限时，在同一空闲主机上交替运行 HEAD 与锚点提交（如 `0c223554` 或 `ce0ccf10`）：

1. 将锚点检出到独立 worktree 并分别构建 release 二进制：

   ```bash
   git worktree add .claude/worktrees/perf-anchor 0c223554
   cargo build --locked --release -p kxed-bench --bin kxed-gates --bin kxed-surfaces
   ```

2. 按奇偶轮次交替执行 HEAD 与锚点二进制（例如 6 轮交替跑 S9/S10，或 3 轮跑 S3/S4）。
3. HEAD 中位数慢 5% 以内记为测量噪声；超出 5% 时对照同轮 `S3` 区分公共 HTTP 路径与插件链成本，记录每轮比值与宿主机负载后移除临时 worktree。

## 1 vCPU 容器冒烟

使用 `benchmark/perf-image/Dockerfile` 构建本地镜像（`docker build -t kxed-perf-image:local benchmark/perf-image`）后，可在绑定单核的容器内复现 1 vCPU 竞争特征（见 [BENCH 第 3.10 节](docs/BENCH.md#1-vcpu-容器冒烟)）：

```bash
KXED_BENCH_DOCKER_IMAGE=kxed-perf-image:local cargo xtask perf-smoke --one-vcpu
```

### 每请求指令数

`--icount` 在容器内通过 Valgrind Cachegrind 对 4s 与 12s 双窗口做差分，精确统计每操作指令数（Ir）与 L1 指令缓存缺失（I1 miss），上限见 [BENCH 第 3.11 节](docs/BENCH.md#311-框架固定开销)：

```bash
KXED_BENCH_DOCKER_IMAGE=kxed-perf-image:local cargo xtask perf-smoke --icount
KXED_BENCH_DOCKER_IMAGE=kxed-perf-image:local cargo xtask perf-smoke --icount --tree .claude/worktrees/anchor --runs 2 --only S3/kxed,S4/kxed
KXED_BENCH_DOCKER_IMAGE=kxed-perf-image:local cargo xtask perf-smoke --icount --profile S4/kxed > /tmp/s4.callgrind
```

- 探针差分：`S3/kxed`、`S3/secured`、`S4/plain`、`S4/kxed`、`S4/secured` 自动扣除同树 `S3/axum`；`dispatch/kxed` 扣除 `dispatch/tokio`；`S16/kxed` 与 `S9/kxed` 报告全进程每操作指令数，并开启 `QUIET_BACKGROUND` 静默后台 SQLite 空闲轮询。
- 热点剖析：`--profile <探针>` 输出带请求计数的 Callgrind 统计；因 release 无符号下分配器存在调用环，热点归因以函数独占列为准。

## 基线记录与比较

先用相同的二进制入口、参数和机器记录基线，再切换到待测版本重新构建。第一条命令会写入指定文件。第二条读取该文件与新结果比较。若已经分别保存两份报告，只运行第三条，基线文件放在前面。

```bash
KXED_BENCH_RECORD=/tmp/kxed-gates-baseline.json ./target/release/kxed-gates --single-process
KXED_BENCH_BASELINE=/tmp/kxed-gates-baseline.json ./target/release/kxed-gates --single-process
cargo xtask bench-compare old.json new.json --tolerance 0.10
```

| 环境变量 | 作用 |
| --- | --- |
| `KXED_BENCH_RECORD` | 将本次测量结果写出为 JSON 基线文件 |
| `KXED_BENCH_BASELINE` | 读取指定基线文件，回退超出容差时判 `FAIL` |
| `KXED_BENCH_BASELINE_TOLERANCE` | 允许回退容差，默认 `0.10`（有效范围 `0.01..=0.50`） |
| `KXED_BENCH_REVISION` | 覆盖写入基线 JSON 的 commit 标识 |

[比较器](src/baseline/mod.rs)会拒绝工具名或测量范围不同的两份报告。越高越好的指标比较下界，越低越好的指标比较上界，正好落在容差边界可以通过。主机不同只判断标有 `host_independent` 的指标。缺测项只供参考，复测子集时另列出未覆盖的负载。详见[判定示例](docs/BENCH.md#51-基线记录与比较)。

## 编排与诊断

`benchmark/` 下所有环境变量统一按 `KXED_BENCH_<工具或域>_*` 命名（由 `code-shape` 强制核对）：

| 环境变量 | 作用 |
| --- | --- |
| `KXED_BENCH_FABRIC_N` / `KXED_BENCH_FABRIC_NODE_BIN` | Fabric 编排进程数（正式验收为 10）及节点二进制路径覆盖 |
| `KXED_BENCH_RESIDENT_NODE_BIN` / `KXED_BENCH_RESIDENT_READYZ` | Resident 节点二进制路径覆盖；设 `1` 额外核验 30s 降级就绪翻转 |
| `KXED_BENCH_TASK_DATABASE_URL` / `_SUSTAINED_MS` / `_EMIT` | 持久 Task 库地址、稳态窗口毫秒数（默认 3000）及逐条 `each` 对照模式 |
| `KXED_BENCH_TASK_NODES` / `KXED_BENCH_TASK_REPS` | 指定运行的进程数子集（逗号分隔）与重复轮数（默认 3） |
| `KXED_BENCH_EVENT_NODES` / `_REPS` / `_PAYLOADS` | 指定 Event 编排的进程数、重复轮数与载荷大小子集（64 / 1024 / 16384） |

排查辅助：

- `kxed-dispatch-orchestrator --local-breakdown` 拆分本机调用中 CBOR 编解码与框架调度的耗时占比。
- `kxed-resident-orchestrator` 失败时自动保留含节点 stderr 与实体存储目录的临时路径供事后诊断。
