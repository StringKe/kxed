# 已知问题

本文分两部分：「影响应用的已知问题」列出应用在运行中会遇到的未修复缺陷与缺少验证证据的行为，「仓库验证缺口」列出仓库自己的测试与验证轮次还欠的运行记录，后者不改变应用可观察的行为。修复或补齐证据后从这里删除，变化记进 [CHANGELOG](../CHANGELOG.md)。性能与容量的证据边界另见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)。

## 影响应用的已知问题

### 未修复缺陷

| 编号 | 现象 | 影响范围 | 规避方法 |
|---|---|---|---|
| task-result-404-after-redis-stop | TiDB 存储、Redis 刚恢复时，一个状态已是 `succeeded` 的 Task 读结果返回过一次 404 `task_not_found`；候选修复 `e075af9e` 是否消除它仍 UNKNOWN，[细节](#task-result-404-after-redis-stop) | 只观察到一次，Task 存储为 TiDB 且同进程依赖的 Redis 刚恢复；其他后端与 N=3 没有出现 | 读结果得到 404 而状态已是 `succeeded` 时短暂退避后再读。解除条件：包含 `e075af9e` 的 revision 上 TiDB 格连续 20 次没有 404 且 `read_not_found` 为 0，计数规则见细节 |
| fabric-noise-large-payload | Fabric 加密后，本机配对测量的 16KiB 往返为加密前 `629ed117` 的 0.56 至 0.64 倍（窗口 32 与 256），16KiB Event 在 N=8 与 N=10 为 0.76 至 0.83 倍，N=2 不降（1.04 至 1.14 倍），64B 不变。差异来自 Noise record 层对大载荷的加密成本，单发布者向 N-1 个对端各加密一次，N 越大发布端越重。AWS 参考环境的 1 vCPU 测试机上，16KiB 窗口 32 的 Fabric / 裸 TCP 往返比从加密前 `cb9cede9` 的 0.708 降到 `e3868034` 的 0.364，16KiB 往返为加密前的 0.51 至 0.54 倍，加密与收发共用一个核，见 [2026-10-07 AWS 记录](verification/2026-10-07-aws-e386.md#容量与对照) | 载荷接近 16KiB 的 Fabric 往返与 Event 扇出，N 较大时更明显 | 大载荷走对象存储，Event 与 Task 只传引用；容量规划不使用 `cb9cede9` 的 16KiB 数字。数字与运行方式见 [2026-10-06 本机 `3d7190e5`](verification/2026-10-06-d841b260-perf-local.md) |
| task-mysql-group-commit-throughput | MySQL group commit 每 Task 的 redo fsync 降到基线的 0.54 至 0.62 倍，但 Normal N=1 吞吐只有基线的 0.65 至 0.76 倍：批次至多占连接池的一半（默认 4 条连接用 2 条通道，`capabilities/task/src/storage/sql/group/mod.rs`），同一批次内的语句在一条连接上依次执行，本机上限制 N=1 的是按批次串行的往返而不是提交 fsync。记录见 [2026-10-06 本机 `3d7190e5`](verification/2026-10-06-d841b260-perf-local.md)。AWS 参考环境的 `e3868034` 上 N>1 的情况：Normal N=1 与 N=10 与 `cb9cede9` 持平，不受限；MapReduce N=4 与 N=10 降到 `cb9cede9` 的 0.70 与 0.74 倍，同时行锁等待减少（461 个采样中 37 个有等待、合计 52 行，上次 140 至 148 行），瓶颈是否为批次通道排队没有逐批计时证据，UNKNOWN，见 [2026-10-07 AWS 记录](verification/2026-10-07-aws-e386.md#mysql-group-commit-后的-n1-与-n10) | MySQL 后端的 N=1 Task 提交吞吐（本机）与 N>1 的 MapReduce 吞吐 | 增大连接池让批次通道随之增加。解除 MapReduce 归因的条件：在同一 MySQL 实例上用增大连接池的配置交替运行 MapReduce N=4 与 N=10，并记录逐批计时 |
| livecell-s16-residual-cost | S16（Livecell 事件往返）在 `cc4cbfa9` 修复后每操作指令仍比 `bcbec996` 多 9.8%，AWS 参考环境 ssh 放置的 S16 N=1 仍低于 21,000/s 下限，[细节](#livecell-s16-residual-cost) | Livecell 每个 WebSocket 事件的服务端 CPU；perf-smoke 的 S16 预算拦不住 `4a0a9df6` 的 71.1µs 一级（[BENCH 第 3.9 节](BENCH.md#39-性能面)） | 无需规避，合同与回执字节不变。解除条件：在 AWS 参考环境按 ANALYSIS 的流程复测 S16 N=1 并达到下限；仍低于下限且剩余部分只剩功能补齐与 UNKNOWN 段时，以该次实测重定下限后删除本行 |
| dispatch-1vcpu-regression | AWS 参考环境 c7gd.medium（1 vCPU）上 1 线程 App 的轻量 `#[dispatch]` 调用低于 `cb9cede9`：`d12a3841` 的 N=1 为 228,239 次/s，是 `cb9cede9` 302,796 次/s 的 0.754 倍，N=10 为 0.769 倍，同轮 Tokio 对照为 0.992 倍，主机本身没有变慢；`e3868034` 起各次复测都在 0.71 至 0.75 倍之间，见 [2026-10-08 AWS 记录](verification/2026-10-08-aws-d12a.md#dispatch)。OrbStack 容器限 1 个 CPU 的同机二分只测到 0.93 倍，来源没有定位（[ANALYSIS](../benchmark/ANALYSIS.md#相对-cb9cede9-的-1-vcpu-单实例回退)）；AWS 上多出的部分是否与 S4 同样来自 Graviton3 的前端停顿为 UNKNOWN | 1 vCPU 主机上的本机 dispatch 调用吞吐；多核主机上 dispatch 相对 Tokio 的倍数只有 postcard 时期（`812f7512`）的测量，CBOR 下待重测，见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的 dispatch 一行与「结构重构后业务载荷编码改为 CBOR」一行。perf-smoke 的 S15（Tokio / dispatch）上限 4.049 按本机多核校准，拦不住这一级 | 无需规避，合同不变；计算量远大于每次约 2us 调用开销的任务不受影响。解除条件：在 c7gd.medium 上用 `benchmark/aws/run.sh` 同机交替运行 `cb9cede9` 与 HEAD 的 `multi <label> dispatch --local-breakdown` 各 3 次并采 PMU 计数，定位并修复后 AWS 轻量 dispatch N=1 回到 `cb9cede9` 的 0.95 倍以上；或在 ANALYSIS 写明来源属于已接受的功能补齐后删除本行 |
| http-1vcpu-fixed-cost | AWS 参考环境 1 vCPU 上单实例 HTTP 的固定成本仍高于 `cb9cede9`：`d12a3841` 的 `--http-control` 中 kxed 为 Axum 的 76.3% 与 75.2%（1 与 16 连接，`cb9cede9` 为 81.4% 与 79.1%），kxed 单实例 QPS 是 `cb9cede9` 的 0.953 与 0.957 倍，S3 N=1 是 0.977 倍，见 [2026-10-08 AWS 记录](verification/2026-10-08-aws-d12a.md#http-对照)。`c32bea97` 收回了大部分下降，剩余差距在前端停顿与 iTLB 缺失（S3 每请求用户态 iTLB 缺失 104 对 84 次），归属见 [ANALYSIS](../benchmark/ANALYSIS.md#相对-cb9cede9-的-1-vcpu-单实例回退)。`d12a3841` 之后 `f44105c8`（提交说明见 `3f9ce0ca`）、`c558e69b` 与 `7bda5753` 给每个请求与响应加了工作，改后只有本机 S3、S25 与 S4-plain 的同轮比值（`87ebe624` 校准），AWS 参考环境的 `--http-control`、S3 与 S4 为 UNKNOWN，见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的 S4 一行 | 1 vCPU 主机上单实例 HTTP 的吞吐上限；N=10 倍率不受影响（10.044 与 10.071 倍） | 容量规划按 `d12a3841` 的单实例数字，不使用 `cb9cede9` 的数字。解除条件：AWS 参考环境 `--http-control` 的 kxed 单实例回到 `cb9cede9` 的 0.98 倍以上（同轮 Axum 对照与 `cb9cede9` 相差 2% 以内）；或在 ANALYSIS「框架开销的取舍」写明剩余部分来自已接受的功能补齐并给出逐项归属后删除本行 |
| durable-handler-missing-at-startup | durable 订阅者改了函数名而没有写 `name` 或 `aliases` 时，启动不告警：指向旧名的在途投递与死信要等投递时才发现，表现为每进程每 10 秒一条 warn，重试用完后以 `RetryExhausted { last: HandlerMissing }` 进死信 | 改了 durable 订阅者名字的滚动发布 | 上线前用新旧 binary 各跑一次 `KXED_CONFIG_CHECK=1` 并对比 `identity:` 段的 `durable` 行；改名时按 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) 写 `name = ".."` 或 `aliases`。解除条件：Task 存储提供按名字列举未结束记录（含输入）的 API，durable 投递在 TaskPlugin 就绪后扫描在途与死信，都找不回订阅者时按组告警 |

#### task-result-404-after-redis-stop

`cargo xtask db-outage` 的 TiDB N=1「Redis stop」格：Redis 恢复后，一个状态已读为 `succeeded` 的 Task 在 4ms 后读结果返回 404 `task_not_found`；同一格复跑 PASS，`read_not_found`、`reply_mismatch` 与时钟跳变计数都是 0。Task 记录在 TiDB，Redis 只承担限流与 session，与 [B645 记录](verification/2026-10-04-b645-task-storage.md)中 Valkey 后端的瞬时 404 形状相同，见 [2026-10-06 本机记录](verification/2026-10-06-29290e3b-local.md#第-35-节-c4cargo-xtask-db-outage)。

候选修复 `e075af9e`：SQL 存储的结果检查原先分多条语句读快照、过期时刻与存储时钟，语句可能落到池里不同连接，现改为一条语句读出，读到行之后结论只在 `Found` 与 `Expired` 之间；Redis 与 Valkey 的检查路径没有改动。合同用例 `store_contract::retention::a_record_crossing_its_retention_never_reads_as_absent` 在 SQLite、PostgreSQL、MySQL、TiDB、Redis 与 Valkey 上守住「跨过保留期的记录不读成 `Absent`」，但单机时钟下复现不了原现象，修复是否消除这次 404 仍 UNKNOWN。

复现：`KXED_DB_OUTAGE_NETFILTER_IMAGE=kxed-test-netfilter:local cargo xtask db-outage tidb` 循环运行。原现象只出现一次且同格复跑即 PASS，单次 PASS 不能证明修复。

解除条件：在包含 `e075af9e` 的 revision 上，TiDB 格连续 20 次运行都没有 404，且每次存档的 `read_not_found` 为 0。上面的命令单跑或 `cargo xtask reliability` 的 db-outage 步各计一次，任一次出现 404 或 `read_not_found` 非 0 即清零重计。达到后把运行记录存档到 `docs/verification/`，删除本条，并在 CHANGELOG 记修复。[`3ec6ce33`](verification/2026-10-07-3ec6ce33-linux-reliability.md) 与 [`d12a3841`](verification/2026-10-08-d12a3841-linux-reliability.md) 的 Linux reliability 中 db-outage 全部格子 PASS，但没有逐格存档 `read_not_found`，不计入。仍出现时保留该 Task 的 TiDB 记录与结果读路径日志定位根因。

#### livecell-s16-residual-cost

已定位的剩余来源：`crates/core/src/plugin/task_group/` 每事件两次加锁与并发下的锁让出、`crates/core/src/transport/ws/pump.rs` 读泵的每帧 mpsc 往返、`plugins/livecell/engine/src/runtime/dispatch/` 等锁与执行各一层 `timeout_at`（两层期限已合并为一个截止时刻）；另有约 25k 条每操作的两段没有定位。前三项是 drain、ping/close 应答与按结局区分超时所需的功能补齐，保留。

engine 里响应侧的重复计长、`finalize_command_response` 成功路径的重复校验与去重环的整条响应克隆已改为同一次编码共享；请求侧解码后的第二次字段校验与对整条命令的两次计长已改为复用 `LivecellRuntime::decode_command` 的一次校验与原始长度；`kxed-plugin-livecell` 的 HTTP、WebSocket 与跨节点转发经 `LivecellRuntime::handle_decoded` 直接发送那份响应字节。这些改动之后本机只有一次 `cpu_us_per_op` 对照，差距在噪声内，AWS 数字 UNKNOWN。

perf-smoke 的 S16 预算（取值见 [BENCH 第 3.9 节](BENCH.md#39-性能面)）拦得住 86.6µs 一级。AWS 参考环境 ssh 放置的 S16 N=1 最近一次实测与历次数字只记在 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的「S16 下限」一行；剩余部分是每事件代码量带来的前端停顿，见 [2026-10-08 AWS S4 与 S16 profile](verification/2026-10-08-aws-s4-s16-profile.md#s16)。归属表、逐项结论、暂不调整下限的理由与重定下限的流程见 [ANALYSIS](../benchmark/ANALYSIS.md#s16-livecell-事件往返的回退)，本机 perf-smoke 不能代替 AWS 实测。

### 缺少验证证据

下列行为由代码与合同定义，但缺少真实环境的运行证据，状态记 UNKNOWN。UNKNOWN 不等于 FAIL，也不能当作 PASS 使用。

| 项目 | 状态 | 已有证据 | 缺少的条件 | 解除方法 |
|---|---|---|---|---|
| S24 在 AWS 1 vCPU 上的服务端耗时 | UNKNOWN | AWS 参考环境 c7gd.medium 上 `e3868034` 的 S24 N=1：排序服务端耗时 3 次为 20,166、6,957、20,169us，同一 binary 在约 7ms 与约 20ms 两档之间跳变，翻页中位数 6,970us，筛选中位数 16,866us；回执字节在上限内，见 [2026-10-07 AWS 记录](verification/2026-10-07-aws-e386.md#性能面)。本机 macOS 上同一指标约 5.2ms，见 [BENCH 第 3.9 节](BENCH.md#39-性能面)。S24 的耗时上限只在本机放置的校准画像（`Mac17,6`，18 逻辑核，BENCH 第 3.9 节）上判定，AWS 与其他机型上记 UNKNOWN | 两档的来源（16 条客户端排队等 CPU、分配高峰或 CPU 频率）没有 profile 或 PMU 证据；Fly 列表页在 1 vCPU 上的事件时延可能是本机的约 4 倍 | 在 c7gd.medium 本机放置下用 `benchmark/aws/run.sh` 连续运行 `KXED_SURFACES_N=1` 的 S24 至少 5 次，同时采 PMU 计数或 `perf record`，判断双峰来源并写进以 revision 命名的记录；来源属于测量环境时在 BENCH 第 3.9 节写明后删除本行，来源在代码里时转入「未修复缺陷」 |
| Kubernetes Ingress 与 Gateway API 的真实 controller 运行 | UNKNOWN | `cargo test --locked -p xtask` 的 kustomize 契约测试通过，kubeconform 由 `cargo xtask release` 的 deploy-static 运行；`deploy/k8s/app` 在 kind 上的滚动发布见 [305083b7 记录](verification/2026-10-08-305083b7-k8s-rolling.md)，PASS；`tests/deploy/gateway-api-runtime.sh` 与 `tests/deploy/ingress-runtime.sh` 没有运行存档，其中包括 `deploy/k8s/forwarded-headers` 把 8080 收窄到带 `kxed.io/http-ingress=true` 标签的 namespace 之后，入口 controller 仍能转发 HTTP 与 WebSocket 这一项 | 本机 docker 与 kind，另装固定版本的 Envoy Gateway v1.9.0（Gateway API v1.6.1）与 ingress-nginx v1.15.1；本机直连 Docker Hub 拉取返回 `authentication required`：`kindest/node` 可经 `KXED_SERVICES_REGISTRY` 镜像源取得，但 `examples/full-backend/Dockerfile` 按 digest 固定的基础镜像仍从 Docker Hub 解析（`rust:1.98.1-bookworm` 同样返回该错误），构建不了 `kxed-full-backend:local`；需要配好 Docker Hub 认证，或让构建经镜像源解析这两个基础镜像 | 按 [deploy/k8s/README.md](../deploy/k8s/README.md) 在 kind 上运行两个脚本，各自按 revision 存档到 `docs/verification/` 并登记索引后删除本行 |
| Livecell 非 owner WebSocket 代理的跨进程 push | UNKNOWN | `cargo xtask fly-cluster` C3 的 `kill_owner`（`tools/xtask/src/fly_cluster/recovery.rs`）在真实多进程下验证了 WebSocket 连在节点 2、page 归节点 0 时，经代理发出的命令得到保存结果，SIGKILL 节点 0 后同一条代理连接收到 gone 信号，见 [`d12a3841` Linux reliability](verification/2026-10-08-d12a3841-linux-reliability.md) | owner 产生的 push 经非 owner 代理送达浏览器，没有跨进程断言 | 在 `kill_owner` 里 SIGKILL 之前让 owner 产生一次 push，断言代理连接收到；运行 `cargo xtask fly-cluster` 存档后删除本行，同时删掉 [LIVECELL](LIVECELL.md) 与 [livecell-cluster 示例](../examples/livecell-cluster/README.md) 指向这里的 UNKNOWN 句 |
| Search 的 TiDB Cloud Lake 引擎（`search-lake`） | UNKNOWN | 已实现，合同见 [Search 的 TiDB Cloud Lake 一节](../plugins/search/README.md#tidb-cloud-lake)；本地 stub 上的协议与解码测试通过，真实服务没有运行过 | TiDB Cloud Lake 的连接串 | 设 `KXED_TEST_SEARCH_LAKE_URL` 运行 `cargo test --locked -p kxed-plugin-search --features lake --test search lake -- --include-ignored` |
| TiDB Cloud 上的 Task 存储、SeaORM、Auth 与 Fly（TLS、连接与事务限额、乐观事务默认行为） | UNKNOWN | 已实现，连接串与 TiDB 限制见 [SeaORM plugin 的后端一节](../plugins/seaorm/README.md#后端) 与 [Task 存储协议](../capabilities/task/STORAGE.md)；自建 TiDB v8.5.6 上 `cargo xtask services rounds --sql tidb` 的 task-sql、auth、fly 等轮次通过，TiDB Cloud 本身没有运行过 | TiDB Cloud 集群的连接串 | 设 `KXED_TEST_TASK_DATABASE_URL` 运行 storage_sql、auth、fly 套件与 `cargo xtask db-outage` 的 TiDB 可执行部分 |
| TiDB server 时钟跳变下的 Task 租约 | UNKNOWN | PostgreSQL 与 MySQL 的 `task-sql-clock` 轮次用 faketime 镜像覆盖存储时钟跳变；领取租期取 TiDB server 的时钟，合同见 [Task 存储协议](../capabilities/task/STORAGE.md) | 可以注入时钟偏移的 TiDB 镜像，`task-sql-clock` 目前只在 PostgreSQL 与 MySQL 上运行 | 给 TiDB 补 faketime 镜像并把 `task-sql-clock` 扩到 `--sql tidb`；部署上多个 TiDB server 须由 NTP 同步 |
| 网络分区下 MySQL、TiDB、Redis 与 Valkey 后端的多进程持久 Task | UNKNOWN | `cargo xtask reliability` 的 Task 分区步骤只在 PostgreSQL 上运行过，见 [2026-10-04 Linux 记录](verification/2026-10-04-65070a3a-linux.md)；该步骤只读一个 `KXED_TASK_BENCH_DATABASE_URL`，不按后端分轮 | Linux root 主机与各后端的专用数据源 | 在 Linux root 上把 `KXED_TASK_BENCH_DATABASE_URL` 依次指向专用的 MySQL、TiDB、Redis 与 Valkey，各运行一次 `cargo xtask reliability --only task-partition`，按 revision 记录结果 |
| Redis 服务器墙钟跳变下的 Task 租约 | UNKNOWN | `task-kv` 轮次的墙钟前跳用例 `capabilities/task/tests/storage_redis/clock_jump.rs` 无论 `--kv redis` 还是 `--kv valkey` 都起 `kxed-test-valkey-faketime:local` 容器，只证明 Valkey；合同见 [Redis 存储](../capabilities/task/REDIS.md) | 带 libfaketime 的 Redis 镜像 | 给 compose 的 tools profile 补 `redis-faketime` 镜像，让 `--kv redis` 轮次的 clock_jump 用例使用它 |
| SQL 服务器侧慢盘下的持久 Task | UNKNOWN | `cargo xtask slow-disk`（C5）只冻结 SQLite 本地文件所在的卷；PostgreSQL、MySQL 与 TiDB 只有 `cargo xtask db-outage` 的 pause 与连接黑洞近似，没有服务器数据目录的 fsfreeze | 可冻结数据库服务器数据卷的专用容器或主机 | 给 C5 增加以专用 PostgreSQL、MySQL 与 TiDB（TiKV 数据卷）容器为对象的场景，冻结其数据卷后按 [BENCH 第 3.5 节](BENCH.md) 的 C5 判据判定 |
| Redis 与 Valkey 服务器侧慢盘（AOF `always` 的 fsync 阻塞）下的持久 Task | UNKNOWN | `cargo xtask slow-disk`（C5）只冻结 SQLite 本地文件所在的卷；Redis 与 Valkey 只有 `cargo xtask db-outage` 的 stop、pause 与连接黑洞近似，三者都不让 fsync 阻塞而连接保持可用 | 数据目录放在可 fsfreeze 卷上的专用 Redis 与 Valkey 容器（AOF `always`、`noeviction`），Linux root | 给 C5 增加以这两个容器为对象的场景：冻结 AOF 所在卷期间提交在 C5 的期限内有界失败、`/healthz` 为 200，解冻后不重启即恢复，504 按原键重提只落一个 Task |
| 非 SQLite 后端数据卷写满下的持久 Task | UNKNOWN | `cargo xtask disk-full`（C5b）只写满 SQLite Task 库所在的卷；PostgreSQL、MySQL、TiDB、Redis 与 Valkey 的写满（SQL 提交返回磁盘满错误，Redis 在 AOF 写失败后拒绝写命令）没有运行过，`db-outage` 的 pause 与黑洞不产生这类错误 | 数据目录放在可写满的小容量卷上的各后端专用容器 | 给 C5b 增加以这些容器为对象的场景：写满后提交在 2s 内以 503 或带 TaskId 的 504 失败、存储错误计数增加、`/readyz` 按推导上限转换，释放空间后不重启即恢复，504 按原键重提只落一个 Task |
| HTTP 在途请求体预算满额时的进程内存 | UNKNOWN | 满额拒绝（503）与预算归还由 `crates/kxed/tests/integration/http_body_budget.rs` 在真实进程上证明；预算定义见 [BENCH 第 2.1 节](BENCH.md#21-有界资源)的「HTTP 在途请求体」一行 | `kxed-saturate` 没有以 `max_body_bytes` 大小的请求体超额并发施压的驱动，满额持续施压下内存是否稳定没有记录 | 给 `kxed-saturate` 加这个驱动，按 BENCH 第 2.1 节的判据（接纳与有界拒绝并存、内存四分位不持续增长、描述符回落、恢复探针）运行，结果写进以 revision 命名的记录后删除本行 |
| 持久终态记录宽限期下的存储与 Redis 内存峰值 | UNKNOWN | 宽限期让物理留存最长约 2×`tasks.results.ttl`，合同见 [Task 存储协议](../capabilities/task/STORAGE.md) 与 [Redis 存储](../capabilities/task/REDIS.md)；`kxed-saturate` 的 `result_ownership` 驱动使用内存 TaskService，不受宽限期影响 | 持久后端在持续写入下的存储占用与 Redis 内存峰值没有测量记录，容量规划只能按约 2 倍估算 | 在 Redis 与 SQL 后端各跑一轮持续写入超过 2×result_ttl 的持久 Task 负载，记录存储占用与 Redis 内存峰值，写进以 revision 命名的记录后删除本行 |
| topic 成员查询满额时 Resident 调用不受挤占 | UNKNOWN | 成员查询的对端 ask 合计至多 64 个，`capabilities/presence/src/members.rs` 的编译期断言保证它不超过全进程 `ASK_SLOTS` 的 1/16；两个进程内 Fabric 组网的用例证明名额不足时成员查询同步返回 `Busy`，单进程用例证明没有对端的查询不会 `Busy`，预算见 [BENCH 第 2.1 节](BENCH.md#21-有界资源)的「集群级 topic 成员查询」一行 | 没有多进程运行证明成员查询占满自己的 64 个名额时，同一进程发往对端的 Resident 调用不返回 `Overloaded` | 写一个 N≥3 的真实进程用例：持续发起成员查询直到返回 `Busy`，同时发 Resident `ask`，断言 Resident 全部成功且没有 `Overloaded`；运行通过后删除本行 |
| `emit_durable` 的延迟与吞吐 | UNKNOWN | 成本模型见 [BENCH 第 2.1 节](BENCH.md#21-有界资源)的「durable Event 发布」一行：每个 durable 订阅者一条持久 Task、一次存储提交，`emit_durable` 依次提交，延迟约为订阅者数乘单次提交；单条持久 Task 提交的吞吐由第 3.6 节与第 3.9 节的 S11、S12 覆盖 | 没有 `emit_durable` 性能面，订阅者数为 1 与 4 时的吞吐和 p99 没有实测 | 在 `kxed-surfaces` 加 `emit_durable` 面，SQLite 默认存储与 PostgreSQL 各测订阅者数 1、4 的吞吐与 p99，写进 BENCH 第 3.7 节后删除本行 |
| Task 结算唤醒帧的混版本布局 | UNKNOWN | `KIND_TASK_SETTLE` 的 `Notification`（`capabilities/task/src/durable/signals/mod.rs`）有缺尾部 lane 位图的旧帧兼容用例；其余 Fabric 内部 serde 帧的字节 golden 清单见 [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#wire-golden) | 这个帧没有字节 golden，布局变化不会让测试失败，也不会提示抬升 `HELLO_VERSION`；它只是唤醒提示，解不开时 `storage_poll_interval` 轮询照常发现工作与结果 | 在 `durable/signals` 补字节 golden 并登记进 FABRIC-TRANSPORT 的 golden 表后删除本行 |
| 超过 32 个活进程 | UNKNOWN | 合同规定超限时放置面 fail-closed，其余协议面照常服务，见 [扩容指南](SCALING.md#32-个活进程上限) | N>32 的多进程运行与性能门禁 | 不在支持范围内；提高上限需要重新设计全网状 session 与放置探针并重跑性能门禁 |

## 仓库验证缺口

下列条目是仓库自己的测试与验证轮次还欠的工作，应用的合同与行为不因它们改变。

| 编号 | 现象 | 影响范围 | 规避方法 |
|---|---|---|---|
| clock-sensitive-tests-under-load | 约七十个用例仍按本机真实时钟的期限或固定等待判定，期限取放宽后的值，收录标准与逐文件清单见[细节](#clock-sensitive-tests-under-load) | 这些用例证明因果与合同，不证明负载下的时延上界；固定窗口下的否定断言在负载高时可能在迟到写发生之前就通过 | 时延上界以 [BENCH](BENCH.md) 的性能门禁为准，不从这些用例推断。以后放宽真实时钟期限的提交同时登记进细节清单；全部改为公开 API 立即触发加 `until_async` 轮询（见 `.claude/rules/testing-contract.md` 的时序约定）后删除本行 |

### clock-sensitive-tests-under-load

下列用例仍按本机真实时钟的期限或等待判定，期限取的是放宽后的值。收录标准：`crates`、`capabilities`、`plugins` 下测试代码（含内联 `mod tests`）里测试体顶层的固定 sleep 或固定期限，随后断言某件事没有发生（固定窗口否定断言），或断言后台工作已在这段时间里完成（固定正向等待）；只为让本机时钟越过一个期限的 sleep 在负载下只会等得更久，不收录。`elapsed() <` 上界另见下文「缺少运行记录的验证项」的「测试里其余的耗时上界」一行。

本机，固定窗口否定断言：

- `capabilities/resident/src/actor/run_loop/tests/mod.rs`：tick 间隔为零时 120ms 内没有 tick；超出 `Instant` 表示范围的 idle 与 tick 间隔在 50ms 后仍常驻且没有 tick；让出信号之后 100ms 内 tick 计数不变。
- `crates/core/src/plugin/task_group/tests.rs`：20ms 后 shutdown 仍未结束。
- `crates/kxed/tests/integration/runtime_surface/lifecycle.rs`：流式响应体未释放时 20ms 后 shutdown 仍未结束。
- `crates/kxed/tests/integration/runtime_surface/protocols.rs`：缺省订阅者（只在 emit 所在进程执行一次）命中一次后 20ms 内没有第二次。
- `crates/kxed/tests/integration/runtime_surface/udp.rs`：已绑定来源收到回复后 100ms，放大拒绝计数仍为 1。
- `crates/kxed/tests/integration/listener_backoff.rs`：描述符耗尽时 200ms 内没有接受连接。
- `crates/kxed/tests/integration/livecell_fanout/mod.rs`：500ms 内入站 relay 没有回声。
- `crates/fabric/src/handle/tests/ask_lanes.rs`：在途 ask 达到上限后 100ms 内没有多出一个开始执行。
- `crates/fabric/src/handle/tests/user_convergence/push.rs` 与 `crates/fabric/src/handle/tests/user_convergence/mod.rs`：owner 收到推送后 20ms（`mod.rs` 为 10ms）内没有重复投递。
- `crates/fabric/src/handle/tests/user_fanout_limits.rs`：20ms 后 tell 数仍等于 `FANOUT_BURST`。
- `crates/fabric/src/handle/tests/seed_refresh.rs`：成员组建后 300ms 内 seed 查询次数不变；隔离进程再等 50ms 后 Syn 数不超过查询次数。
- `crates/fabric/src/handle/tests/psk_cluster.rs`：PSK 不同的外来进程 2s 后仍只认识自己。
- `crates/fabric/src/handle/tests/mesh_contract.rs`：250ms 后编号大的一方没有拨号、编号小的一方没有接受连接。
- `plugins/auth/src/tests/stateful/retirement.rs`：500ms 后 shutdown 仍在等调用方已丢弃的 rebind。
- `plugins/auth/src/tests/stateful/lifecycle.rs`：shutdown 之后 1.1s 内清理次数不变。
- `plugins/seaorm/src/log_tests.rs`：健康检查间隔 1s，1.2s 内降级 warn 只写一次。
- `plugins/seaorm/src/sqlite_tests.rs`：3.5s 后表与行仍在，用例以连接已在这段时间里被回收为前提，回收没有发生时同样通过。
- `plugins/redis/tests/lifecycle/runtime.rs`：连接被扣住 2.5s 后仍为 ready。
- `plugins/livecell/plugin/src/sweep.rs`（内联 `mod tests`）：100ms 后 sweep 仍未结束。
- `plugins/livecell/plugin/tests/mesh_spi/activation.rs`：对端加入 100ms 后 forward 仍关闭。
- `plugins/livecell/plugin/tests/mesh_spi/recovery.rs`：forked 页面回收后再等 100ms，伪造的 retire 没有回收 victim 页面。
- `plugins/search/tests/search/sync/switch.rs`：写锁下的 reindex 等 100ms 后取消，旧索引没有被删除。
- `crates/kxed/tests/integration/livecell_forward_ws/mod.rs` 的 `ws_idle`：500ms 内没有任何帧即判定投递被丢弃。

本机，固定正向等待：

- `crates/kxed/tests/integration/tcp_lingering_close.rs`：固定等 300ms 让服务端写完尾帧并关闭写端；负载下服务端还没关闭时，用例没覆盖「关闭后继续发送」也会通过。
- `capabilities/task/src/storage/sql/group/tests.rs` 的放弃接纳用例：等 50ms 让第二次接纳排进同一批再放开写闸；没排进去时「同批照常提交」这一半没有被覆盖，用例照样通过。
- `capabilities/presence/src/tests/snapshots.rs`：先等 500ms 让初始快照完成，与下面 `recovery.rs`、`reconcile.rs` 的写法相同。
- `plugins/session/src/tests/store.rs`：满载后等 500ms 让内存 store 完成淘汰，再断言只剩容量内的最新 session。
- `plugins/search/src/plugin.rs`（内联 `mod tests`）：被撤销的慢查询之后等 600ms，再断言新查询在 1s 内拿到连接。
- `plugins/livecell/fly/src/seaorm/tests/many_to_many/locking.rs` 的共享 tag 并发写：持锁后忙等 200ms 让 4 个写者排进行锁再提交 blocker；负载下写者还没排上时，「排队而不死锁」没有被覆盖，用例照样通过。改为轮询 `pg_locks` 或 `performance_schema.data_lock_waits` 等到 4 个等待者后删除本条。

本机，其余：

- `crates/fabric/src/handle/tests/settlement.rs` 以 500ms 内未结算作为重复会话不影响在途 ask 的见证（`1f0d2c00`）。
- `.config/nextest.toml` 的 trybuild UI 用例单用例上限 180s（60s 周期 × 3，`0c2087e3`）。
- `capabilities/presence/src/tests/recovery.rs`：两个用例先等 750ms 让初始权威快照完成，其中一个再等 1s 断言收到不完整快照的一方没有把自己的快照发回 owner（固定窗口下的否定断言）。
- `capabilities/presence/src/tests/reconcile.rs`：三个用例先等 750ms 让初始快照完成；第一个用例再断言一次成功的 mutation 没有触发即时全量快照。
- `capabilities/presence/src/tests/clock.rs`：owner 第一次看到拒绝后的 3s 窗口里重试次数在 1 到 5 之间。
- `capabilities/task/tests/integration/cron_placement.rs`：quorum 不成立时 `BACKOFF_WINDOW`（500ms）里重新判定归属不超过 20 次。
- `plugins/search/tests/search/sync/metrics.rs` 两个托管循环用例：`ROUND_WINDOW`（1s）里失败轮次或提交批次在 1 到 12 之间。
- `plugins/search/tests/search/sync/retry.rs` 的退避用例：第一轮失败后紧接着再跑一轮，断言这一行仍在 300ms 退避里领不到；两轮之间线程被挂起超过 300ms 时假失败。
- `plugins/auth/src/tests/stateful/renew.rs` 的慢读用例：在 1s 的 `operation_timeout` 里扣住连接 700ms，线程被挂起超过余量时假失败。

真实库与外部服务，期限放宽：

- `capabilities/task/tests/storage_sql/faults/checkpoint.rs` 三个领取计数用例与 `capabilities/task/tests/storage_sql/faults/drain.rs` 的图 root 领取用例用租期 4500ms、`control_deadline` 1500ms（`485fc5e3`）。
- `capabilities/task/tests/storage_sql/graph_service/mod.rs` 的单连接图用例把 `control_deadline` 取为连接超时的 3/5、租期取它的 4 倍，停滞窗口为一个租期。
- `plugins/search/tests/search/meilisearch_status.rs` 的任务等待耗时上界 1,414ms。
- `plugins/search/tests/search/sync/relay.rs` 两个用例的 relay 租约 2s（`7e525573`）。

真实库与外部服务，固定正向等待：

- `capabilities/task/tests/storage_sql/group_commit.rs` 的 `a_stale_finish_leaves_the_rest_of_its_batch_committed`、`a_rolled_back_batch_is_redone_item_by_item`、`an_admit_expiring_before_its_batch_starts_is_overloaded_and_never_written` 与 `a_write_blocked_on_a_row_lock_does_not_hold_other_writes`：每次放出后台写入后固定等 `SETTLE`（300ms）让它进入行锁等待或占住批次通道。负载下写入还没排上时，前两个用例不覆盖同批语义也会通过，第三个在批量提交（`grouped`）的后端上会走到 `other => panic!` 分支假失败。改为轮询 `pg_locks` 或 `performance_schema.data_lock_waits` 等到等待者出现后删除本条。

真实库与外部服务，按本机 sleep 等一段时间再做否定断言：

- `capabilities/task/tests/storage_sql/faults/linked.rs` 的「从未提交的接纳在一个租期后释放监听」用例等一个租期（监听退出唯一的公开结果是释放结果槽位，`result_items = 1` 时没有放见证的第二个槽位）。
- `capabilities/task/tests/storage_sql/faults/renewal.rs`：1600ms 后只有一次 attempt。
- `capabilities/task/tests/storage_sql/faults/confirmation.rs`：1800ms 后仍为 `Running`。
- `capabilities/task/tests/storage_sql/cron_service.rs`：取消计划后 50ms 内已接纳的 occurrence 没有结束；取消若误传到 occurrence 但传播晚于 50ms，用例照样通过。
- `capabilities/task/tests/storage_sql/process/remote.rs`：冻结的 worker 恢复后 800ms 内不完成。
- `capabilities/task/tests/storage_redis/late_writes.rs` 两个用例：重连后 3s 内放弃的接纳不落地。
- `capabilities/task/tests/storage_sql/process/mod.rs` 与 `capabilities/task/tests/storage_sql/process/graph.rs`：冻结的 owner 收到 SIGCONT 后 700ms 内没有 `finished:`。
- `capabilities/task/tests/storage_sql/process/cron.rs`：SIGCONT 后 200ms 内没有 `started:`。
- `capabilities/task/tests/storage_redis/lifecycle.rs`：350ms 后 attempts 为空、lease 为 None。
- `capabilities/task/tests/storage_redis/process.rs`：子进程 sleep 2s 后才写 `finished`，父进程据此断言计数为 0。
- `plugins/search/tests/search/sync/inflight.rs`：调用方丢弃一轮后 200ms 内 attempts 不变，再按本机 sleep 一个租约等它到期。
- `plugins/search/tests/search/sync/stop.rs`：3.3s 后托管循环仍未结束。
- `crates/kxed/tests/integration/task_storage_distribution.rs`：只有调度角色的进程上 200ms 后仍为 `Queued` 且未在本地执行。
- `crates/kxed/tests/integration/task_plugin/storage.rs`：关闭执行的进程上 50ms 后仍为 `Queued`。
- `crates/kxed/tests/admin_command.rs`：管理命令进程上 2.5s 后 Task 仍为 `Queued`、Cron 没有 occurrence。

按本机时钟等存储时钟到期：

- `plugins/search/tests/search/sync/lease.rs` 按本机 sleep 1.1s 等 relay 租约到期、1.5s 持锁越过回表等锁。
- `plugins/auth/src/tests/stateful/sql_lifecycle.rs` 的跨连接 token 用例按本机 sleep 3.1s 等数据库里的 token 过期。

图 root 接管、接纳期限、子结果保留期、持久结果保留期、`claim_locking`、Cron 重启补跑与未就绪进程的 Cron 激活等待、Redis cache 的 `time_to_live`、`time_to_idle` 与跨进程 generation 失效已改为公开 API 立即触发或按存储时钟加 `until_async` 轮询，`capabilities/task/tests/storage_sql/linked.rs` 改为独立 token 见证与 `consume = false` 指定执行者，都不在本清单。

下列 `timeout(..).is_err()` 写法不收录：被等的一方在整个窗口内由构造保证阻塞（外部事务持有写锁或行锁、闸门许可被全部占住、代理处于 Hold、handler 是 `std::future::pending()`、容器被暂停），窗口只用来让调用方放弃，负载只会让阻塞更久。它们是 `capabilities/task/src/storage/sql/transaction/tests.rs`、`capabilities/task/src/storage/sql/connection/tests.rs`、`capabilities/task/src/storage/sql/group/tests.rs` 的第一个 `timeout`、`capabilities/task/tests/storage_sql/settlement.rs`、`capabilities/task/tests/storage_sql/faults/confirmation.rs` 的 50ms `result` 等待、`capabilities/task/tests/storage_sql/cron_store/validation.rs`、`capabilities/task/tests/storage_sql/graph_store/root_writes.rs`、`capabilities/task/tests/storage_sql/pause_consistency.rs`、`crates/fabric/src/handle/tests/shutdown_outcome.rs`、`capabilities/presence/tests/integration/shutdown_fanout/disconnect.rs` 与 `plugins/redis/src/plugin.rs`（内联 `mod tests`）。

覆盖面：checkpoint 与 drain 覆盖 Task 领取，renewal、confirmation、remote、late_writes 与 `process` 系列覆盖续租失败、结算确认、冻结 owner 与断线重连后的不重复执行，integrity 覆盖保留期后的 prune。

### 缺少运行记录的验证项

下列测试、补丁判据与验证轮次缺少当前代码上的运行记录，状态记 UNKNOWN。UNKNOWN 不等于 FAIL，也不能当作 PASS 使用。

| 项目 | 状态 | 已有证据 | 缺少的条件 | 解除方法 |
|---|---|---|---|---|
| 长时间 fuzz | UNKNOWN | verify-all 记录的 fuzz 阶段只在 macOS 上运行，每个 target 60 秒，不带 sanitizer（`ba54b834` 至 `d12a3841` 共 6 份）；Linux ASan 每个 target 60 秒的运行见 [305083b7 记录](verification/2026-10-08-305083b7-fuzz-asan.md)，35 个 target 全部 PASS | 每个 target 1200 秒的运行记录 | 本机运行 `cargo xtask fuzz run --seconds 1200`，按 revision 写进 `docs/verification/` 并登记索引后删除本行 |
| sqlx-core TLS flush/shutdown 补丁的回归判据 | UNKNOWN | `capabilities/task/tests/storage_sql/faults/blackhole_release.rs` 的 `an_idle_connection_reaped_on_a_blackholed_server_frees_the_pool_slot` 与 `closing_a_pool_whose_idle_connection_is_blackholed_completes` 在 MySQL 上断言连接走 TLS，由 `task-sql-blackhole` 轮次运行 | 去掉补丁的原版 sqlx-core 上这两条用例没有运行记录 | 对原版 sqlx-core 运行 `cargo xtask services rounds --sql mysql --only task-sql-blackhole`，确认 FAIL 后在 `docs/verification/` 存档 |
| 时序用例改写在 MySQL、Valkey 与 SQL 连接黑洞轮次上的运行 | UNKNOWN | `3a3be0c5` 把 `storage_sql`、`storage_redis` 与 cache 的真实存储用例改为按存储时钟 `until_async` 轮询，[`6178835d` 定向轮次](verification/2026-10-08-6178835d-test-timing-rounds.md)只在 PostgreSQL（task-sql、auth）与 Redis（task-kv、cache）上运行，全部 PASS；[`83b2a9db` 定向轮次](verification/2026-10-08-83b2a9db-task-rounds.md)没有运行 `task-sql-blackhole`；[`6366f964` 定向轮次](verification/2026-10-09-6366f964-round14-s25-rounds.md)补上 MySQL `task-sql` 与 Valkey `cache`，[`14870a4f` 定向轮次](verification/2026-10-09-14870a4f-round15-rounds.md)补上 Valkey `task-kv`，全部 PASS | PostgreSQL 与 MySQL 的 `task-sql-blackhole` 在改写后的代码上没有运行记录 | 依次运行 `cargo xtask services rounds --sql pg --only task-sql-blackhole` 与 `--sql mysql --only task-sql-blackhole`（先构建 tools profile 的 netfilter 镜像），全部 PASS 后按 revision 存档到 `docs/verification/` 并登记索引，删除本行 |
| 命名 Cron、串行迁移与 search 子进程入口在其余后端上的运行 | UNKNOWN | [`83eece5a` 定向轮次](verification/2026-10-09-83eece5a-round13-rounds.md)在 PostgreSQL（seaorm、fly、plugin-stack、task-sql）、MySQL（seaorm）与 Redis（task-kv、cache）上全部 PASS；[`6366f964` 定向轮次](verification/2026-10-09-6366f964-round14-s25-rounds.md)在 PostgreSQL 与 MySQL（seaorm、task-sql）、Redis 与 Valkey（cache）上全部 PASS，覆盖 `migrate_serialized` 的失败与 abort 释放锁、带 App 标记的命名计划、启动对账与 Cache 原子原语；[`14870a4f` 定向轮次](verification/2026-10-09-14870a4f-round15-rounds.md)在 Redis 与 Valkey（task-kv 的 `cron_named::` 三条用例）、PostgreSQL 与 MySQL（task-sql 的旧代次反向对账与 `kxed_cron_declared` 索引）上全部 PASS | TiDB 上同一连接 `GET_LOCK` 加事务内 DDL 的 `migrate_serialized` 与失败释放锁、TiDB 上的 `cron_named`、`cron_policy`、`status_census` 与 SQL `list_cron`、PostgreSQL、MySQL 与 TiDB 上 `list_cron` 实际选用 `kxed_cron_declared` 的执行计划、`search-engines` 轮次跳过 `sync_processes::child_relay` 之后的整轮，都没有运行记录 | 依次运行 `cargo xtask services rounds --sql tidb --only seaorm`、`--sql tidb --only task-sql` 与 `--only search-engines`（先启动 `search` profile），并在三种 SQL 后端上对 `list_cron` 的查询执行 `EXPLAIN` 确认走 `kxed_cron_declared`，全部 PASS 后按 revision 存档到 `docs/verification/` 并登记索引，删除本行 |
| facade 改名 consumer 与官方 plugin consumer 在本轮改动后的编译与运行 | UNKNOWN | [`tests/repo/fixtures/renamed-facade-consumer`](../tests/repo/fixtures/renamed-facade-consumer) 改为经 `Running::app()` 返回的 `AppCtx` 发起 Event、Task 与 dispatch，[`official-plugin-consumer`](../tests/repo/fixtures/official-plugin-consumer) 的 `SqlAuthStore::migrate` 改为从 `AuditConfig` 取审计 id 类型；它们只由 `cargo xtask package` 用刚打出的 tarball 构建，不在 workspace 内 | 改动后没有运行 `cargo xtask package` | 运行 `cargo xtask package`，`tests/repo/fixtures/` 下的全部 fixture consumer `cargo run --locked` 通过后删除本行 |
| 根 README 快速开始在仓库外经 git 依赖的构建运行 | UNKNOWN | 最近一次 `cargo xtask readme-consumer --edition 2024` 的仓库外工程构建运行 PASS 见 [`82389240` 定向轮次](verification/2026-10-09-82389240-round19-rounds.md)，当时快速开始的 `main` 写 `#[kxed::tokio::main]`；结构重构后改为 `#[kxed::main]`，同样的 Rust 代码由 guide-check 在 workspace 内重建（`01-start.md`） | 当前快速开始经 git 依赖、在仓库外解析的构建运行没有记录；readme-consumer 用已推送的 commit 构建，要先推送 | 推送后运行 `cargo xtask readme-consumer`，PASS 后按 revision 存档到 `docs/verification/` 并登记索引，删除本行 |
| Fly 登录限流按用户名摘要计数在 TiDB 上的运行 | UNKNOWN | 参考账户服务的（用户名, 来源）桶按小写用户名的 SHA-256 摘要计，摘要是为 MySQL 默认的大小写不敏感排序规则而取；[`e156d49b` 定向轮次](verification/2026-10-09-e156d49b-round16-rounds.md)在 PostgreSQL 上运行 fly 轮次，SQLite 由 nextest 运行，[`590d3818` 记录](verification/2026-10-09-590d3818-r21-closeout.md)与 [`9215e3ad` 记录](verification/2026-10-10-9215e3ad-r22-closeout.md)补上 MySQL 的 fly，全部 PASS | TiDB 上的 fly 轮次没有运行记录 | 运行 `cargo xtask services rounds --sql tidb --only fly`，PASS 后按 revision 存档到 `docs/verification/` 并登记索引，删除本行 |
| 部署资产改动（代理连接上限、固定子网、来源豁免与 JWT 密钥改名）的容器运行 | UNKNOWN | `e069bc90` 给 `deploy/compose` 的 n1、nginx、caddy、split、full-stack 五个拓扑与 `deploy/ec2` 加了固定 subnet、`EXEMPT_SOURCES`、`KXED__TASKS__CRON__GENERATION`，给 compose 与 ec2 的 `nginx.conf` 加了 http 与 stream 两处 `limit_conn_zone`、`limit_conn` 与 `limit_conn_status 429`，并改了 `deploy/k8s/app`、`deploy/k8s/split`、`deploy/k8s/ingress` 与 `deploy/k8s/forwarded-headers`；改动后只有 `tests/deploy/static-proxy.sh` 的文本匹配。最近一次 compose 五拓扑、container 与 ec2-proxy smoke 全部 PASS 是改动之前的 [`d12a3841` verify-all](verification/2026-10-08-d12a3841-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md#deploy)，`deploy/k8s/app` 的 kind 滚动发布是改动之前的 [`305083b7` 记录](verification/2026-10-08-305083b7-k8s-rolling.md)；[`9558da75` 记录](verification/2026-10-09-9558da75-round17-rounds.md)的 compose 契约 PASS，deploy-static 经同 digest 镜像源运行 PASS（nginx 容器接受 `limit_conn` 指令），直接运行因 Docker Hub 拉取鉴权失败。之后 `a96069f9` 把 JWT 签名密钥改为 `auth.jwt.secret`（环境变量 `KXED__AUTH__JWT__SECRET`，secret 文件 `auth.toml`），改了五个 compose 拓扑、`prepare-secrets.sh`、`smoke.sh`、`validate.sh`、`deploy/ec2/kxed.service` 与 `tests/deploy` 的 smoke 脚本；[`a7161b52` 记录](verification/2026-10-09-a7161b52-r20-closeout.md)在包含这两个提交的 revision 上运行 `release` 的 `compose` 与 `deploy-static`，PASS（deploy-static 经同 digest 镜像源）。`57564e37` 又改了 split 拓扑的 background 进程：`deploy/compose/split/compose.yaml` 把 `KXED__SERVER__HTTP__BIND` 从 `0.0.0.0:8080` 改为 `127.0.0.1:8080`，`deploy/k8s/split/background-deployment.yaml` 把 `KXED__FABRIC__ALLOW_PROCESS_LOCAL` 从 `cache,session` 改为 `cache`（session 依赖同挂的 `redis.toml` 选中 Redis） | 包含 `e069bc90` 与 `57564e37` 的 revision 上没有 verify-all 的 deploy 阶段与 `cargo xtask k8s-rolling` 的运行记录：split 的 background 只绑回环后运维面能否经 9090 访问、k8s split 的 background 在 `kxed-resources` 缺 `redis.toml` 时是否因 session 落到进程内实现而在带 seeds 启动时失败，都没有运行证据；固定子网是否与本机 docker 地址池冲突、豁免网段内的 HTTP、WebSocket 与 TCP 连接能否建立，都没有在容器里验证；本机构建 full-backend image 要从 Docker Hub 拉 `rust` 与 `docker/dockerfile`，鉴权失败 | 在 Docker Hub 拉取可用的主机上运行 `cargo xtask verify-all --only deploy`（compose-n1、compose-nginx、compose-caddy、compose-split、compose-full-stack、container、ec2-proxy），再运行 `cargo xtask k8s-rolling`，并在 kind 上 `kubectl apply -k deploy/k8s/split` 确认 public 与 background 都就绪；全部 PASS 后按 revision 存档到 `docs/verification/` 并登记索引，删除本行 |
| Fly 登录满额计数与 Cron 启动对账计数在 TiDB 上的运行 | UNKNOWN | [`cadec34d` 定向轮次](verification/2026-10-09-cadec34d-round18-rounds.md)在 PostgreSQL 上运行 fly 与 task-sql，SQLite 由 nextest 运行，全部 PASS；[`2e23ac7e` 记录](verification/2026-10-09-2e23ac7e-refactor-gate-rounds.md)补上 MySQL 的 task-sql 与 Redis、Valkey 的 task-kv，全部 PASS；`KxedFlyLoginLimitSaturated` 与 `KxedCronPlansRetiredAtStart` 的规则单测在 [`a7161b52` 记录](verification/2026-10-09-a7161b52-r20-closeout.md)的 deploy-static 里由固定 digest 的 promtool 运行，PASS；MySQL 的 fly 由 [`590d3818` 记录](verification/2026-10-09-590d3818-r21-closeout.md)与 [`9215e3ad` 记录](verification/2026-10-10-9215e3ad-r22-closeout.md)补上，PASS | TiDB 上的 fly 与 task-sql | 运行 `cargo xtask services rounds --sql tidb --only fly` 与 `--sql tidb --only task-sql`，全部 PASS 后存档并删除本行 |
| 结构重构之后的性能、其余真实库轮次、多进程可靠性与 fuzz harness | UNKNOWN | 结构重构把业务载荷改用 CBOR、`HELLO_VERSION` 升到 11、`RetryPolicy` 只剩两档并改变了存储形状，Resident 载荷改用 CBOR（`02bf09fa`），Fly Resource 契约改为 async fn（`37f43dc6`），auth 改了 Session 包装类型与 store model（`850f16f5`），seaorm 删除 `DbError`（`fb846569`），fuzz target 改用 CBOR 入口并新增 `task_payload`（`c363dfe6`）。[`2e23ac7e` 记录](verification/2026-10-09-2e23ac7e-refactor-gate-rounds.md)的 gate 全部 PASS，`task-sql`（pg、mysql）、`task-kv`（redis、valkey）、`cache`（redis、valkey）与 `session-sql`（pg）PASS；那次 gate 的 `fuzz-check` 只核对锁，不编译 fuzz workspace。[`a7161b52` 记录](verification/2026-10-09-a7161b52-r20-closeout.md)补上 PostgreSQL 与 MySQL 上的 `seaorm` 与 fuzz workspace 的 nightly 编译，PASS；[`590d3818` 记录](verification/2026-10-09-590d3818-r21-closeout.md)补上 PostgreSQL 与 MySQL 上的 `fly`、`auth`，PASS；[`9215e3ad` 记录](verification/2026-10-10-9215e3ad-r22-closeout.md)补上 PostgreSQL 与 MySQL 上的 `task-sql`，PASS | 当前代码上没有以下运行记录：perf-smoke 校准与 bench-gate 本机、AWS 部分（CBOR 带字段名，接近 64KiB 帧上限的载荷会更早得到 413，吞吐基线要重定；受影响的比值见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)「结构重构后业务载荷编码改为 CBOR」一行，`dispatch --local-breakdown` 的 `payload_codec` 是 CBOR 成本，ANALYSIS 中 postcard 时期的拆分不能作为它的历史基线）；PostgreSQL 上的 `plugin-stack`，MySQL 上的 `session-sql`、`search-db` 与 `search-sync`；TiDB 上的全部 SQL 轮次；PostgreSQL 与 MySQL 上的 `task-sql-pause`、`task-sql-clock`、`task-sql-blackhole`；`cargo xtask reliability` 下 Resident CBOR 载荷与 Hello 11 的多进程场景；fuzz 的种子校验与回归样本回放 | perf-smoke 与 AWS 留到最终版本统一运行：按 [BENCH 第 3.10 节](BENCH.md) 在干净 revision 上跑 3 次 perf-smoke 重定上限并写校准记录，按 bench-gate 跑本机与 AWS 部分。真实库依次运行 `cargo xtask services rounds --sql pg --only plugin-stack`，`--sql mysql` 下的 `session-sql`、`search-db`、`search-sync`，`--sql tidb`（不带 `--only`），以及 `--sql pg` 与 `--sql mysql` 下的 `task-sql-pause`、`task-sql-clock`、`task-sql-blackhole`。在 Linux 上运行 `cargo xtask reliability`。fuzz 运行 `cargo xtask fuzz replay` 与 `cargo xtask fuzz run --seconds 60`。各项全部 PASS 并按 revision 存档、登记索引后删除本行 |
| Valkey 上命名 Cron 启动对账的偶发 `CronCommitUnknown` | UNKNOWN | [第 23 轮收口记录](verification/2026-10-10-9ba4f1b3-r23-closeout.md)的 `--kv valkey --only task-kv` 首轮里，`cron_named::reconciliation_pages_through_many_plans_and_respects_generations` 在 `retire_undeclared_app_crons(.., 2)` 处返回 `CronCommitUnknown`（Valkey 命令 `Unavailable`），复跑 100 个全部 PASS；同一轮的 Redis task-kv 与此前存档的 Valkey task-kv 轮次没有记录到 | 原因没有定位：不知道是本机容器负载下的 Valkey 命令失败，还是对账分页在 Valkey 上有真实缺陷 | 用 `cargo xtask services rounds --kv valkey --only task-kv` 连续运行该用例至少 20 次并采集 Valkey 慢日志与 `Unavailable` 的底层错误；来源属于测试环境时给用例补按代次重试的收敛断言，来源在代码里时转入「未修复缺陷」，结论按 revision 存档后删除本行 |
| 大积压下 `TaskService::backlog()` 的耗时 | UNKNOWN | `backlog()` 按页普查全部未结束记录，整次受 `tasks.storage.startup_timeout` 约束，超时返回 `TaskControlError::Timeout`；SQL 与 Redis 的真实库用例只覆盖跨一页的积压 | 10^6 条未结束记录下单次 `backlog()` 的耗时在 SQLite、PostgreSQL、MySQL 与 Redis 上都没有测量，默认 `startup_timeout` 是否够用没有结论 | 在 [BENCH 第 3.6 节](BENCH.md#36-共享数据源的持久-task-门禁) 的共享数据源上写入 10^6 条未结束记录，分别测量 `backlog()` 的耗时，结果按 revision 存档到 `docs/verification/` 并把预算写进 BENCH 后删除本行 |
| 测试里其余的耗时上界 | UNKNOWN | cache、auth、Cron 与 Task 存储的真实存储用例已改为公开 API 立即触发加 `until_async` 轮询，例外登记在 [clock-sensitive-tests-under-load](#clock-sensitive-tests-under-load)；Task、Resident、Search、dispatch 与 HTTP handler 期限的用例已改为几何中点或因果断言，`cargo xtask code-shape` 拒绝 tests 目录、`tests.rs` 与 `*_tests.rs` 里新增的 `elapsed() <` 秒级字面量上界（`while` 循环窗口除外） | 下列上界没有逐条结论：`crates/kxed/src/outbound/stall.rs:91`、`crates/kxed/src/tests/http_shutdown_upgrade.rs:81`、`crates/kxed/src/tests/http_shutdown.rs:270`、`crates/kxed/src/protocol/tcp/writer.rs:308`、`crates/kxed/src/assembly/cron_placement/tests.rs:180`、`plugins/search/src/plugin.rs:249`、`plugins/redis/src/tls.rs:144`、`tools/xtask` 两处与 `plugins/livecell/fly/src/seaorm/tests` 两处；只差 5 倍以内的 `plugins/search/tests/search/sync/stop.rs:46`（250ms 对 1s 租约的四分之一，改成因果断言要 relay 暴露可观测量）、`plugins/redis/tests/lifecycle/runtime.rs:289`（快路径没有声明期限）与 `crates/kxed/tests/residents/shutdown_budget_matrix/mod.rs` 的 `SLICED_BOUND` 8s 对 `LIFECYCLE_WINDOW` 12s（要改成按 DEACTIVATED 记录断言因果） | 按 `.claude/rules/testing-contract.md` 的时序约定逐条改为断言因果，或确认它区分两个相差 5 倍以上的期限并取几何中点；全部处理后删除本行 |
| 测试等待期限改写后的其余真实库轮次 | UNKNOWN | `c9047f58` 把 tests 目录、`tests.rs` 与 `*_tests.rs` 文件以及内联 `mod tests` 里的字面量等待期限改为 `EVENT_LIMIT`、`UNTESTED_DEADLINE`、`geometric_midpoint` 或具名常量（`cargo xtask code-shape` 的 waits 守卫扫描 tests 目录、`tests.rs` 与 `*_tests.rs`，不扫描内联 `mod tests`）；默认 nextest 与 [`14870a4f` 定向轮次](verification/2026-10-09-14870a4f-round15-rounds.md)的 cache、task-kv、task-sql、fly 全部 PASS；[`e156d49b` 定向轮次](verification/2026-10-09-e156d49b-round16-rounds.md)在 PostgreSQL 与 MySQL 上跑过 `storage::sql::transaction::tests` 全部用例；[`82389240` 定向轮次](verification/2026-10-09-82389240-round19-rounds.md)的 search-sync（PostgreSQL）PASS，这一轮只运行 `sync::shared_database_sync` 一个用例 | 只在真实环境运行的 `storage_sql` 的 `pause_scenario`、`server_clock`，session 的 `redis_blackhole`，redis plugin 的 `real_server` 与 lifecycle，search 的引擎用例改写后没有运行记录 | 依次运行 `cargo xtask services rounds --sql pg --only task-sql-pause`、`--sql pg --only task-sql-clock`、`--only session`、`--only redis` 与 `--only search-engines`，全部 PASS 后按 revision 存档并删除本行 |
