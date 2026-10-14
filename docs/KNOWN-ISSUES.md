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
| dispatch-1vcpu-regression | AWS 参考环境 c7gd.medium（1 vCPU）上 1 线程 App 的轻量 `#[dispatch]` 调用低于 `cb9cede9`：`c0474457` 的 N=1 为 168,925 次/s，是 `cb9cede9` 302,796 次/s 的 0.558 倍，N=10 为 0.553 倍，同轮 Tokio 对照为 0.959 倍，见 [2026-10-12 AWS 记录](verification/2026-10-12-aws-c0474457.md#dispatch)；postcard 时期的 `e3868034` 至 `d12a3841` 各次复测在 0.71 至 0.75 倍之间，载荷改用 CBOR 之后的 dispatch 拆分见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的 dispatch 一行，CBOR 与命令进程判定各占多少为 UNKNOWN。OrbStack 容器限 1 个 CPU 的同机二分只测到 0.93 倍，来源没有定位（[ANALYSIS](../benchmark/ANALYSIS.md#相对-cb9cede9-的-1-vcpu-单实例回退)）；AWS 上多出的部分是否与 S4 同样来自 Graviton3 的前端停顿为 UNKNOWN | 1 vCPU 主机上的本机 dispatch 调用吞吐；多核主机上 dispatch 相对 Tokio 的倍数在 CBOR 下已重测，见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的 dispatch 一行与「结构重构后业务载荷编码改为 CBOR」一行；AWS 1 vCPU 上 CBOR 之后的复测见上面的 `c0474457` 数字。perf-smoke 的 S15（Tokio / dispatch）上限 4.081 按本机多核校准，拦不住这一级 | 无需规避，合同不变；计算量远大于每次约 2us 调用开销的任务不受影响。解除条件：在 c7gd.medium 上用 `benchmark/aws/run.sh` 同机交替运行 `cb9cede9` 与 HEAD 的 `multi <label> dispatch --local-breakdown` 各 3 次并采 PMU 计数，定位并修复后 AWS 轻量 dispatch N=1 回到 `cb9cede9` 的 0.95 倍以上；或在 ANALYSIS 写明来源属于已接受的功能补齐后删除本行 |
| http-1vcpu-fixed-cost | AWS 参考环境 1 vCPU 上单实例 HTTP 的固定成本仍高于 `cb9cede9`：`c0474457` 的 `--http-control` 中 kxed 为 Axum 的 77.8% 与 75.4%（1 与 16 连接，`cb9cede9` 为 81.4% 与 79.1%），kxed 单实例 QPS 是 `cb9cede9` 的 0.959 与 0.947 倍，同轮 Axum 与 `cb9cede9` 相差不到 1%，S3 N=1 是 0.945 倍，见 [2026-10-12 AWS 记录](verification/2026-10-12-aws-c0474457.md#http-对照)。`c32bea97` 收回了大部分下降，剩余差距在前端停顿与 iTLB 缺失（S3 每请求用户态 iTLB 缺失 104 对 84 次），归属见 [ANALYSIS](../benchmark/ANALYSIS.md#相对-cb9cede9-的-1-vcpu-单实例回退)。`d12a3841` 之后 `f44105c8`（提交说明见 `3f9ce0ca`）、`c558e69b` 与 `7bda5753` 给每个请求与响应加了工作，`c0474457` 的 kxed 单实例与 `d12a3841` 相差不超过 1.1%，S3 为 0.967 倍；带鉴权的 S4 降到下限之下，见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的 S4 一行 | 1 vCPU 主机上单实例 HTTP 的吞吐上限；N=10 倍率不受影响（10.099 与 10.195 倍） | 容量规划按 `c0474457` 的单实例数字，不使用 `cb9cede9` 的数字。解除条件：AWS 参考环境 `--http-control` 的 kxed 单实例回到 `cb9cede9` 的 0.98 倍以上（同轮 Axum 对照与 `cb9cede9` 相差 2% 以内）；或在 ANALYSIS「框架开销的取舍」写明剩余部分来自已接受的功能补齐并给出逐项归属后删除本行 |
| durable-handler-missing-at-startup | durable 订阅者改了函数名而没有写 `name` 或 `aliases` 时，死信在服务进程启动时已扫描并按（订阅者, Event）分组告警，计入 `kxed_event_durable_handler_missing`；在途记录（未进死信）仍要等投递时才发现，表现为每进程每 10 秒一条 warn，重试用完后以 `RetryExhausted { last: HandlerMissing }` 进死信 | 改了 durable 订阅者名字的滚动发布 | 上线前用新旧 binary 各跑一次 `config check` 并对比 `name:` 段的 `durable` 行；改名时按 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名) 写 `name = ".."` 或 `aliases`。解除条件：Task 存储（`capabilities/task/src/storage/`）提供按名字列举未结束记录（含输入）的 API 后，启动扫描扩到在途记录 |
| remember-cookie-shrink-edges | 「记住我」的 session cookie 在三种情形下回到 `session.expiry` 的缺省期限：同一 cookie 上另一个 guard 已「记住我」登录，本 guard 再做普通登录时 `reset` 清掉持久标记；`handler_timeout` 到期时下发新 ID 的 cookie 不经过持久期限恢复；`change_session_tenant` 按剩余期限是否超过 `session_lifetime` 推断「记住我」，剩余不足时按普通上限校验 | 认证记录仍按自己的期限有效，只是 cookie 的 `Max-Age` 变短，浏览器关闭后要重新登录；只影响多 guard 共用 cookie、请求超时与临近到期时换租户的「记住我」会话 | 用户重新勾选「记住我」登录。解除条件：持久期限从认证记录而不是 session 标记推导，三种路径各补一个用例 |
| test-clock-storage-time | `TestClock` 前移或冻结的只是进程内的 `clock::now()`：已存进 Task 存储的延迟 Task 与 Cron occurrence 按存储服务端时钟（SQLite `unixepoch`、Redis `TIME`）判断到期，前移后不会提前执行；JWT `exp`、`SessionPlugin` 会话过期、Redis 限流与全局限流也按各自时钟 | 用 `TestApp::clock()` 测延迟 Task、Cron 补跑或上述过期与限流的测试 | Cron 用 `app.tasks().trigger_cron(id)` 立即触发，单个 Task 用 `app.perform(task)`；延迟提交断言 `submissions::<T>()` 的 `run_at`。解除条件：SQLite、PostgreSQL、MySQL 与 Redis 四个 Task 存储后端都接受测试时钟偏移，并在各自的 services 轮次上证明前移后到期 |

#### task-result-404-after-redis-stop

`cargo xtask db-outage` 的 TiDB N=1「Redis stop」格：Redis 恢复后，一个状态已读为 `succeeded` 的 Task 在 4ms 后读结果返回 404 `task_not_found`；同一格复跑 PASS，`read_not_found`、`reply_mismatch` 与时钟跳变计数都是 0。Task 记录在 TiDB，Redis 只承担限流与 session，与 [B645 记录](verification/2026-10-04-b645-task-storage.md)中 Valkey 后端的瞬时 404 形状相同，见 [2026-10-06 本机记录](verification/2026-10-06-29290e3b-local.md#第-35-节-c4cargo-xtask-db-outage)。

候选修复 `e075af9e`：SQL 存储的结果检查原先分多条语句读快照、过期时刻与存储时钟，语句可能落到池里不同连接，现改为一条语句读出，读到行之后结论只在 `Found` 与 `Expired` 之间；Redis 与 Valkey 的检查路径没有改动。合同用例 `store_contract::retention::a_record_crossing_its_retention_never_reads_as_absent` 在 SQLite、PostgreSQL、MySQL、TiDB、Redis 与 Valkey 上守住「跨过保留期的记录不读成 `Absent`」，但单机时钟下复现不了原现象，修复是否消除这次 404 仍 UNKNOWN。

复现：`KXED_DB_OUTAGE_NETFILTER_IMAGE=kxed-test-netfilter:local cargo xtask db-outage tidb` 循环运行。原现象只出现一次且同格复跑即 PASS，单次 PASS 不能证明修复。

解除条件：在包含 `e075af9e` 的 revision 上，TiDB 格连续 20 次运行都没有 404，且每次存档的 `read_not_found` 为 0。上面的命令单跑或 `cargo xtask reliability` 的 db-outage 步各计一次，任一次出现 404 或 `read_not_found` 非 0 即清零重计。达到后把运行记录存档到 `docs/verification/`，删除本条，并在 CHANGELOG 记修复。[`3ec6ce33`](verification/2026-10-07-3ec6ce33-linux-reliability.md) 与 [`d12a3841`](verification/2026-10-08-d12a3841-linux-reliability.md) 的 Linux reliability 中 db-outage 全部格子 PASS，但没有逐格存档 `read_not_found`，不计入。仍出现时保留该 Task 的 TiDB 记录与结果读路径日志定位根因。

#### livecell-s16-residual-cost

已定位的剩余来源：`crates/core/src/plugin/task_group/` 每事件两次加锁与并发下的锁让出、`crates/core/src/transport/ws/pump.rs` 读泵的每帧 mpsc 往返、`plugins/livecell/engine/src/runtime/dispatch/` 等锁与执行各一层 `timeout_at`（两层期限已合并为一个截止时刻）；另有约 25k 条每操作的两段没有定位。前三项是 drain、ping/close 应答与按结局区分超时所需的功能补齐，保留。

engine 里响应侧的重复计长、`finalize_command_response` 成功路径的重复校验与去重环的整条响应克隆已改为同一次编码共享；请求侧解码后的第二次字段校验与对整条命令的两次计长已改为复用 `LivecellRuntime::decode_command` 的一次校验与原始长度；`kxed-plugin-livecell` 的 HTTP、WebSocket 与跨节点转发经 `LivecellRuntime::handle_decoded` 直接发送那份响应字节。这些改动之后本机只有一次 `cpu_us_per_op` 对照，差距在噪声内；AWS 参考环境 `c0474457` 的 S16 N=1 与改动前的 `d12a3841` 持平，没有回升，数字见 [BENCH 的 S16 下限的证据与复测](BENCH.md#s16-下限的证据与复测)。

perf-smoke 的 S16 预算（取值见 [BENCH 第 3.9 节](BENCH.md#39-性能面)）拦得住 86.6µs 一级。AWS 参考环境 ssh 放置的 S16 N=1 最近一次实测、证据与解除条件见 [BENCH 的 S16 下限的证据与复测](BENCH.md#s16-下限的证据与复测)；剩余部分是每事件代码量带来的前端停顿，见 [2026-10-08 AWS S4 与 S16 profile](verification/2026-10-08-aws-s4-s16-profile.md#s16)。归属表、逐项结论、暂不调整下限的理由与重定下限的流程见 [ANALYSIS](../benchmark/ANALYSIS.md#s16-livecell-事件往返的回退)，本机 perf-smoke 不能代替 AWS 实测。

### 缺少验证证据

下列行为由代码与合同定义，但缺少真实环境的运行证据，状态记 UNKNOWN。UNKNOWN 不等于 FAIL，也不能当作 PASS 使用。

| 项目 | 状态 | 已有证据 | 缺少的条件 | 解除方法 |
|---|---|---|---|---|
| S24 在 AWS 1 vCPU 上的服务端耗时 | UNKNOWN | AWS 参考环境 c7gd.medium 上 `e3868034` 的 S24 N=1：排序服务端耗时 3 次为 20,166、6,957、20,169us，同一 binary 在约 7ms 与约 20ms 两档之间跳变，翻页中位数 6,970us，筛选中位数 16,866us；回执字节在上限内，见 [2026-10-07 AWS 记录](verification/2026-10-07-aws-e386.md#性能面)。本机 macOS 上同一指标约 5.2ms，见 [BENCH 第 3.9 节](BENCH.md#39-性能面)。S24 的耗时上限只在本机放置的校准画像（`Mac17,6`，18 逻辑核，BENCH 第 3.9 节）上判定，AWS 与其他机型上记 UNKNOWN | 两档的来源（16 条客户端排队等 CPU、分配高峰或 CPU 频率）没有 profile 或 PMU 证据；Fly 列表页在 1 vCPU 上的事件时延可能是本机的约 4 倍 | 在 c7gd.medium 本机放置下用 `benchmark/aws/run.sh` 连续运行 `KXED_SURFACES_N=1` 的 S24 至少 5 次，同时采 PMU 计数或 `perf record`，判断双峰来源并写进以 revision 命名的记录；来源属于测量环境时在 BENCH 第 3.9 节写明后删除本行，来源在代码里时转入「未修复缺陷」 |
| Kubernetes Ingress 与 Gateway API 的真实 controller 运行 | UNKNOWN | `cargo test --locked -p xtask` 的 kustomize 契约测试通过，kubeconform 由 `cargo xtask release` 的 deploy-static 运行；`deploy/k8s/app` 在 kind 上的滚动发布见 [305083b7 记录](verification/2026-10-08-305083b7-k8s-rolling.md)，PASS；`tests/deploy/gateway-api-runtime.sh` 与 `tests/deploy/ingress-runtime.sh` 没有运行存档，其中包括 `deploy/k8s/forwarded-headers` 把 8080 收窄到带 `kxed.io/http-ingress=true` 标签的 namespace 之后，入口 controller 仍能转发 HTTP 与 WebSocket 这一项 | 本机 docker 与 kind，另装固定版本的 Envoy Gateway v1.9.0（Gateway API v1.6.1）与 ingress-nginx v1.15.1；本机直连 Docker Hub 拉取返回 `authentication required`：`kindest/node` 可经 `KXED_SERVICES_REGISTRY` 镜像源取得，但 `examples/full-backend/Dockerfile` 按 digest 固定的基础镜像仍从 Docker Hub 解析（`rust:1.98.1-bookworm` 同样返回该错误），构建不了 `kxed-full-backend:local`；需要配好 Docker Hub 认证，或让构建经镜像源解析这两个基础镜像 | 按 [deploy/k8s/README.md](../deploy/k8s/README.md) 在 kind 上运行两个脚本，各自按 revision 存档到 `docs/verification/` 并登记索引后删除本行 |
| Livecell 非 owner WebSocket 代理的跨进程 push | UNKNOWN | `cargo xtask fly-cluster` C3 的 `kill_owner`（`tools/xtask/src/fly_cluster/recovery.rs`）在真实多进程下验证了 WebSocket 连在节点 2、page 归节点 0 时，经代理发出的命令得到保存结果，SIGKILL 节点 0 后同一条代理连接收到 gone 信号，见 [`d12a3841` Linux reliability](verification/2026-10-08-d12a3841-linux-reliability.md) | owner 产生的 push 经非 owner 代理送达浏览器，没有跨进程断言 | 在 `kill_owner` 里 SIGKILL 之前让 owner 产生一次 push，断言代理连接收到；运行 `cargo xtask fly-cluster` 存档后删除本行，同时删掉 [LIVECELL](LIVECELL.md) 与 [livecell-cluster 示例](../examples/livecell-cluster/README.md) 指向这里的 UNKNOWN 句 |
| Search 的 TiDB Cloud Lake 引擎（`search-lake`） | UNKNOWN | 已实现，合同见 [Search 的 TiDB Cloud Lake 一节](../plugins/search/README.md#tidb-cloud-lake)；本地 stub 上的协议与解码测试通过，真实服务没有运行过 | TiDB Cloud Lake 的连接串 | 设 `KXED_TEST_SEARCH_LAKE_URL` 运行 `cargo test --locked -p kxed-plugin-search --features lake --test search lake -- --include-ignored` |
| TiDB Cloud 上的 Task 存储、SeaORM、Auth、Fly 与 Search 全文检索（TLS、连接与事务限额、乐观事务默认行为、`fts_match_word` 的分词与 BM25 语义） | UNKNOWN | 已实现，连接串与 TiDB 限制见 [SeaORM plugin 的后端一节](../plugins/seaorm/README.md#后端) 与 [Task 存储协议](../capabilities/task/STORAGE.md)；自建 TiDB v8.5.8（根 `compose.yaml` 的版本）上 `cargo xtask services rounds --sql tidb` 的全部九个轮次（task-sql、event-durable、seaorm、auth、fly、session-sql、search-db、search-sync、notify）在 `23be8e3d` 上 PASS，见 [第 49 轮 R 段记录](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)；自建 TiDB 上剩下的缺口是下文「TiDB 上的冻结、黑洞与存储中断」与下一行的时钟跳变，TiDB Cloud 本身没有运行过。Search 在自建 TiDB 上用临时创建的同名函数 `fts_match_word` 验证生成语句、参数绑定与排序，并验证没有全文检索时回退 `LIKE`，见 [Search 的版本一节](../plugins/search/README.md#版本) | TiDB Cloud 集群的连接串，Search 另需开放了全文检索的 TiDB Cloud 部署 | 设 `KXED_TEST_TASK_DATABASE_URL` 运行 storage_sql、auth、fly 套件与 `cargo xtask db-outage` 的 TiDB 可执行部分；Search 把 `KXED_TEST_SEARCH_DATABASE_URL` 指向开放全文检索的 TiDB Cloud 运行 search 的 TiDB 用例 |
| TiDB server 时钟跳变下的 Task 租约 | UNKNOWN | PostgreSQL 与 MySQL 的 `task-sql-clock` 轮次用 faketime 镜像覆盖存储时钟跳变；领取租期取 TiDB server 的时钟，合同见 [Task 存储协议](../capabilities/task/STORAGE.md) | 可以注入时钟偏移的 TiDB 镜像，`task-sql-clock` 目前只在 PostgreSQL 与 MySQL 上运行 | 给 TiDB 补 faketime 镜像并把 `task-sql-clock` 扩到 `--sql tidb`；部署上多个 TiDB server 须由 NTP 同步 |
| TiDB 上的冻结、黑洞与存储中断 | UNKNOWN | `cargo xtask db-outage tidb` 的 8 行在 [第 49 轮 R5 记录](verification/2026-10-13-70dbdb63-r49-r5.md) PASS：full-backend 在 TiDB 停机、冻结与黑洞下请求有界失败，恢复后持久 Task 恰好成功一次、Cron 每期一个 Task、durable 发布按原 key 重发后每个订阅者一行。同一组存储层轮次在 PostgreSQL 与 MySQL 上 PASS，见 [R 段复跑结果](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | task-sql-pause、task-sql-blackhole、resident-sql、auth-sql-pause 与 auth-sql-blackhole 在 `tools/xtask/src/services/rounds.rs` 只登记 pg 与 mysql，event-durable 在 TiDB 上不跑 `outage_` 一步，db-outage 的 fly-tenant 格子只在 postgres 与 mysql 上运行。TiDB 作 Task、Auth、Resident 或 Fly 业务库时，存储层的有界失败、恢复后撤销仍生效、Resident 以更大 fence 重新激活与 Fly 页面的有界失败都没有证据 | 给这五轮加 TiDB 目标、让 event-durable 的 `outage_` 一步与 db-outage 的 fly-tenant 格子在 TiDB 上运行（compose 已有 `tidb` 服务，冻结用 `docker pause`，黑洞沿用 netfilter 镜像），`cargo xtask services rounds --sql tidb --only <round>` 全部 PASS 后删除本行，同步更新 [故障矩阵](FAULT-MATRIX.md) |
| notify outbox 在真实库上的进程崩溃与冻结 | UNKNOWN | `plugins/notify/tests/notify/processes.rs` 的 `relays_survive_kill_and_stop` 对 relay 子进程 SIGKILL 与 SIGSTOP，只在 SQLite 文件库上运行，见 [第 49 轮 B 段记录](verification/2026-10-13-071d8120-r49-wave-b.md)；PostgreSQL、MySQL 与 TiDB 上的 `notify` 轮次只跑单进程内两个 relay 的 `shared_database_contract`，见 [R 段复跑结果](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果) | 这条用例不读 `KXED_TEST_*` 真实库变量。notify 放在 PostgreSQL 或 MySQL 上、靠租约做多进程接手时，relay 被杀或冻结后的接手与不重复推送没有真实库证据 | 让该用例读 `notify` 轮次的真实库变量并随轮次运行，`cargo xtask services rounds --sql pg --only notify` 与 `--sql mysql --only notify` PASS 后删除本行 |
| notify outbox 在业务库中断下的交还与恢复 | UNKNOWN | 合同见 [notify README](../plugins/notify/README.md)：一轮遇到数据库错误或超过租约时交还本轮的行并退还这次尝试；`cargo xtask db-outage` 的格子没有接入 notify | 业务库在 relay 投递途中停机、冻结或断连时，outbox 行是否交还、恢复后每条通知是否恰好送达一次没有真实库证据 | 在 db-outage 的 postgres 与 mysql 格子里给 full-backend 或 fly-tenant 接入 notify：故障前发送，故障中 relay 失败计数增长，恢复后每条通知恰好送达一次；PASS 后删除本行并更新 [故障矩阵](FAULT-MATRIX.md) |
| 对象存储在分片上传中途不可达 | UNKNOWN | 上传出错或请求被取消时 abort 已写的分片：`plugins/object-store/tests/object_store/upload/mod.rs` 的进程内用例覆盖请求体中途出错、请求被丢弃与存储停滞；`upload-s3` 轮次在 RustFS 上只覆盖正常路径，见 [R 段记录](verification/2026-10-14-d74d980b-r49-wave-r.md#结果) | 真实 S3 端点在分片上传中途停机或冻结时，请求是否在期限内失败、服务端是否残留未完成的分片上传没有证据 | 给 `upload-s3` 轮次加一条中途 `docker pause` RustFS 的用例，断言请求在期限内失败且没有残留的分片上传，PASS 后删除本行并更新 [故障矩阵](FAULT-MATRIX.md) |
| 带 `exclusive` 的 Map 与 MapReduce root | UNKNOWN | 互斥键合同见 [Task README](../capabilities/task/README.md#运行期队列控制与互斥键)；Normal Task 的同键串行由 `capabilities/task/src/service/control/exclusive_tests.rs` 证明；图子任务的准入不带互斥键（`capabilities/task/src/durable/graph/admission.rs`） | Map 与 MapReduce 的 root 带互斥键时是否同键串行没有用例 | 补 Map 与 MapReduce root 带 exclusive 的同键串行用例，在 SQLite 与 `task-sql` 轮次上 PASS 后删除本行 |
| 全局并发与限速的多进程证据 | UNKNOWN | 合同见 [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组)；存储层由 `capabilities/task/tests/storage_sql/store_contract/limits.rs` 用两条连接证明，随 SQLite、`task-sql` 与 `task-kv` 轮次运行；dispatcher 把声明的限额放进领取请求（`capabilities/task/src/durable/dispatch/lane.rs`） | 多个服务进程共用 Task 存储时，全集群同时执行数不超过 `global_concurrency`、每窗开始数不超过 `rate` 没有真实进程用例 | 在 smoke 的两进程用例里声明 `global_concurrency = 1` 的 Task，两个进程各提交多条并记录执行区间，断言区间互不重叠；SQLite 与 `task-sql` 轮次 PASS 后删除本行 |
| SeaORM `ctx.transaction` 在真实库冲突下的重放 | UNKNOWN | 重放判据与合同见 [SeaORM plugin 的事务一节](../plugins/seaorm/README.md)：`work` 或提交得到 503 `database_busy` 时回滚并整段重放；`plugins/seaorm` 的用例用模拟的 `database_busy` 证明重放次数与回滚，`DbErr` 到 `database_busy` 的分类由 `kxed-core` 的分类用例覆盖。真实冲突的用例已加：`backend_tests::replay` 让两个事务按相反顺序更新同两行制造死锁（PostgreSQL 40P01、MySQL 与 TiDB 1213），断言只有一方重放、两行各被改两次，随 `seaorm` 轮次的 `--lib -- --ignored` 运行；`log_tests` 的 `a_real_sqlite_busy_is_replayed_until_the_lock_is_released` 在另一连接持有写锁时让 `BEGIN IMMEDIATE` 真实得到 `SQLITE_BUSY`，断言重放到锁释放后 `work` 只执行一次 | 新用例还没有运行记录 | `cargo test --locked -p kxed-plugin-seaorm --lib log_tests` 与 `cargo xtask services rounds --sql pg --only seaorm`、`--sql mysql --only seaorm` PASS 后删除本行 |
| Redis 与 Valkey 上服务级的队列控制与维护跨进程 | UNKNOWN | 真实进程用例只用 SQLite 文件库（`crates/smoke/tests/cli/control.rs`）；Redis 与 Valkey 上只有 `task-kv` 轮次里两条连接的存储层控制行用例 | Task 存储是 Redis 或 Valkey 时，`task queue pause` 与 `down` 由一处写下、其余服务进程跟上没有进程级证据 | 把 smoke 的两进程控制用例参数化到 Redis 后端，在 `task-kv` 轮次的专用容器上运行，PASS 后删除本行 |
| 多机 ssh 放置下的 Task Fabric 分区 | UNKNOWN | 单机 docker 放置下 `cargo xtask reliability --only task-partition` 在 PostgreSQL、MySQL、TiDB、Redis 与 Valkey 上都 PASS，见 [f81f68ee 记录](verification/2026-10-13-f81f68ee-r49-r2.md) 与 [Task 存储协议的验证一节](../capabilities/task/STORAGE.md#验证)；多机 ssh 放置没有运行过。数据源分区只在 docker 放置下判定，ssh 放置下记 SKIP | 没有其他防火墙规则、可无密码 sudo `iptables-restore` 的专用测试机 | 在 ssh 放置下设 `KXED_BENCH_SSH_NETFILTER=1`，把 `KXED_TASK_BENCH_DATABASE_URL` 依次指向各后端运行 `cargo xtask reliability --only task-partition`，按 revision 记录结果后删除本行 |
| 数据源后端的版本下限 | UNKNOWN | 仓库轮次只覆盖各后端的一个测试版本。Task 存储：PostgreSQL 12 至 17、MySQL 8.0、TiDB v8.5.8 之前、Redis 7.x 及更早、Valkey 8.0 及更早没有实测，见 [Task 存储协议的支持与已测版本](../capabilities/task/STORAGE.md#支持与已测版本)；Search：PostgreSQL、TiDB、ClickHouse 与 Typesense 的下限没有确定，其余后端下限与测试版本之间也没有实测，见 [Search 的版本一节](../plugins/search/README.md#版本) | 各后端下限版本的专用容器；没有这些运行时，比测试版本旧的服务端是否具备所依赖的能力只能按文档推断 | 在声明的下限版本上运行对应的 `cargo xtask services rounds` 轮次（Task 存储为 `task-sql` 或 `task-kv`，Search 为 `search-db` 与 `search-engines`），全部 PASS 后把下限写进两张版本表；没有下限的后端先按代码依赖的服务端能力定出下限 |
| 虚拟机整体暂停下的 Resident 租约 | UNKNOWN | 整机挂起时租约另记墙钟截止，单调钟与墙钟任一到期都算失效，合同见 [RESIDENT 第 3.3 节](RESIDENT.md#33-归属失效信号)；SIGSTOP 冻结进程由 `resident-orchestrator` 覆盖 | 能暂停整台虚拟机的 hypervisor（如 KVM 的 `virsh suspend`）；hypervisor 暂停虚拟机（含云上 live migration）时 guest 的单调钟与墙钟怎样前进取决于 hypervisor，恢复后 `is_lost()` 是否立即返回真没有证据 | 在 N=3 的虚拟机集群上暂停 owner 所在虚拟机超过 `lease_ttl` 加接管跨度再恢复，断言恢复后 `is_lost()` 为真、旧激活不再写入，结果写进以 revision 命名的记录后删除本行 |
| Redis 服务器墙钟跳变下的 Task 租约 | UNKNOWN | `task-kv` 轮次的墙钟前跳用例 `capabilities/task/tests/storage_redis/clock_jump.rs` 无论 `--kv redis` 还是 `--kv valkey` 都起 `kxed-test-valkey-faketime:local` 容器，只证明 Valkey；合同见 [Redis 存储](../capabilities/task/REDIS.md) | 带 libfaketime 的 Redis 镜像 | 给 compose 的 tools profile 补 `redis-faketime` 镜像，让 `--kv redis` 轮次的 clock_jump 用例使用它 |
| SQL 服务器侧慢盘下的持久 Task | UNKNOWN | `cargo xtask slow-disk`（C5）只冻结 SQLite 本地文件所在的卷；PostgreSQL、MySQL 与 TiDB 只有 `cargo xtask db-outage` 的 pause 与连接黑洞近似，没有服务器数据目录的 fsfreeze | 可冻结数据库服务器数据卷的专用容器或主机 | 给 C5 增加以专用 PostgreSQL、MySQL 与 TiDB（TiKV 数据卷）容器为对象的场景，冻结其数据卷后按 [BENCH 第 3.5 节](BENCH.md) 的 C5 判据判定 |
| Redis 与 Valkey 服务器侧慢盘（AOF `always` 的 fsync 阻塞）下的持久 Task | UNKNOWN | `cargo xtask slow-disk`（C5）只冻结 SQLite 本地文件所在的卷；Redis 与 Valkey 只有 `cargo xtask db-outage` 的 stop、pause 与连接黑洞近似，三者都不让 fsync 阻塞而连接保持可用 | 数据目录放在可 fsfreeze 卷上的专用 Redis 与 Valkey 容器（AOF `always`、`noeviction`），Linux root | 给 C5 增加以这两个容器为对象的场景：冻结 AOF 所在卷期间提交在 C5 的期限内有界失败、`/healthz` 为 200，解冻后不重启即恢复，504 按原键重提只落一个 Task |
| 非 SQLite 后端数据卷写满下的持久 Task | UNKNOWN | `cargo xtask disk-full`（C5b）只写满 SQLite Task 库所在的卷；PostgreSQL、MySQL、TiDB、Redis 与 Valkey 的写满（SQL 提交返回磁盘满错误，Redis 在 AOF 写失败后拒绝写命令）没有运行过，`db-outage` 的 pause 与黑洞不产生这类错误 | 数据目录放在可写满的小容量卷上的各后端专用容器 | 给 C5b 增加以这些容器为对象的场景：写满后提交在 2s 内以 503 或带 TaskId 的 504 失败、存储错误计数增加、`/readyz` 按推导上限转换，释放空间后不重启即恢复，504 按原键重提只落一个 Task |
| HTTP 在途请求体预算满额时的进程内存 | UNKNOWN | 满额拒绝（503）与预算归还由 `crates/kxed/tests/integration/http_body_budget.rs` 在真实进程上证明；预算定义见 [BENCH 第 2.1 节](BENCH.md#21-有界资源)的「HTTP 在途请求体」一行 | `kxed-saturate` 没有以 `max_body_bytes` 大小的请求体超额并发施压的驱动，满额持续施压下内存是否稳定没有记录 | 给 `kxed-saturate` 加这个驱动，按 BENCH 第 2.1 节的判据（接纳与有界拒绝并存、内存四分位不持续增长、描述符回落、恢复探针）运行，结果写进以 revision 命名的记录后删除本行 |
| 持久终态记录宽限期下的存储与 Redis 内存峰值 | UNKNOWN | 宽限期让物理留存最长约 2×`tasks.results.ttl`，合同见 [Task 存储协议](../capabilities/task/STORAGE.md) 与 [Redis 存储](../capabilities/task/REDIS.md)；`kxed-saturate` 的 `result_ownership` 驱动使用内存 TaskService，不受宽限期影响 | 持久后端在持续写入下的存储占用与 Redis 内存峰值没有测量记录，容量规划只能按约 2 倍估算 | 在 Redis 与 SQL 后端各跑一轮持续写入超过 2×result_ttl 的持久 Task 负载，记录存储占用与 Redis 内存峰值，写进以 revision 命名的记录后删除本行 |
| topic 成员查询满额时 Resident 调用不受挤占 | UNKNOWN | 成员查询的对端 ask 合计至多 64 个，`capabilities/presence/src/members.rs` 的编译期断言保证它不超过全进程 `ASK_SLOTS` 的 1/16；两个进程内 Fabric 组网的用例证明名额不足时成员查询同步返回 `Busy`，单进程用例证明没有对端的查询不会 `Busy`，预算见 [BENCH 第 2.1 节](BENCH.md#21-有界资源)的「集群级 topic 成员查询」一行 | 没有多进程运行证明成员查询占满自己的 64 个名额时，同一进程发往对端的 Resident 调用不返回 `Overloaded` | 写一个 N≥3 的真实进程用例：持续发起成员查询直到返回 `Busy`，同时发 Resident `ask`，断言 Resident 全部成功且没有 `Overloaded`；运行通过后删除本行 |
| 真实进程崩溃后的 Presence 成员离开 | UNKNOWN | `capabilities/presence/src/tests/tracking_cluster.rs` 在进程内 Fabric 组网下用 `emergency_stop`（不发 Departing、不撤销跟踪）证明崩溃进程名下的成员在 membership 移出后各离开一次，合同见 [kxed-presence 的成员跟踪](../capabilities/presence/README.md#成员跟踪) | 没有真实进程 SIGKILL 后其余进程产生 `presence_left`、离开延迟不超过 membership 判死时间加 250ms 的运行记录 | 在 N≥3 的真实进程场景里让各进程的 channels 连接订阅同一 presence topic，SIGKILL 其中一个，断言其余进程的订阅者各收到一次离开且延迟在上界内；运行通过后删除本行 |
| 有 durable 订阅者时 `ctx.emit` 的延迟与吞吐 | UNKNOWN | 成本模型见 [BENCH 第 2.1 节](BENCH.md#21-有界资源)的「durable Event 发布」一行：每个 durable 订阅者一条持久 Task、一次存储提交，`ctx.emit` 依次提交，延迟约为订阅者数乘单次提交；单条持久 Task 提交的吞吐由第 3.6 节与第 3.9 节的 S11、S12 覆盖 | 缺少带 durable 订阅者的 `ctx.emit` 性能面，订阅者数为 1 与 4 时的吞吐和 p99 没有实测 | 在 `kxed-surfaces` 加 durable 订阅者的 `ctx.emit` 面，SQLite 默认存储与 PostgreSQL 各测订阅者数 1、4 的吞吐与 p99，写进 BENCH 第 3.7 节后删除本行 |
| Task 存储沿用 SQLite 业务库时的写入吞吐与 p99 | UNKNOWN | 没写 `tasks.storage.url`、`database.url` 是 SQLite 文件时，业务连接池与 Task 连接池写同一个文件，规则见 [配置参考](CONFIGURATION.md) 的 `tasks.storage.url` 行；Task 存储的 FIFO 写闸（`capabilities/task/src/storage/sql/group/mod.rs`）只给 Task 自己的写入排队，业务写入不经过它；连接数登记在 [BENCH 第 2.1 节](BENCH.md#21-有界资源)的「Task 存储沿用 SQLite 业务库」一行 | 没有业务写入与 Task 领取并发写同一个文件的性能面，两者争用写锁时的吞吐、p99 与 BUSY 出现频率没有实测；写入密集的应用可以用 `tasks.storage.url` 把 Task 存储分到独立文件 | 在 `kxed-surfaces` 加这个面：同一个 SQLite 文件上并发业务写事务与持久 Task 提交和领取，与 Task 存储在独立文件上的同一负载对照吞吐与 p99，写进 BENCH 第 3.7 节后删除本行 |
| 普通 WebSocket 上逐条消息检查身份的吞吐 | UNKNOWN | 每次检查的存储读取与 validator 成本见 [AUTH 撤销与活动](AUTH.md#撤销与活动)；撤销后下一次检查返回 401 由 `crates/kxed/tests/integration/ws_revalidation.rs` 证明 | 没有带认证、每条消息调用 `require_role` 的 WebSocket 性能面，SQL 认证存储下的消息吞吐与 p99 没有实测 | 在 `kxed-surfaces` 加这个面，内存与 SQLite 认证存储各测一次吞吐与 p99，validator 走 SQL 账户表的情形单独测一次，写进 BENCH 第 3.9 节后删除本行 |
| 超过 32 个活进程 | UNKNOWN | 合同规定超限时放置面 fail-closed，其余协议面照常服务，见 [扩容指南](SCALING.md#32-个活进程上限) | N>32 的多进程运行与性能门禁 | 不在支持范围内；提高上限需要重新设计全网状 session 与放置探针并重跑性能门禁 |
| 伪终端主端提前关闭时 Fly 密码提示读到空行 | UNKNOWN | [第 42 轮收口记录](verification/2026-10-12-7f03383b-r42-closeout.md)的实测：`script` 包装的命令在管道写完应答后立即关闭时读到空行并以 64 结束，这样驱动的 11 次都失败；应答之后跟一条 `sleep` 让管道晚一点关闭的 9 次全部通过，`expect` 驱动的伪终端交互 4 次全部通过 | 没有定位 `script` 的哪一步丢了输入；用伪终端包装驱动这组命令的自动化在主端提前关闭时可能得到 64 | 记录 `script` 与命令两侧的读写系统调用，定位主端关闭时从端读取的结局；来源在 `script` 时写进 [Fly 账户运维命令](FLY.md#账户运维命令)后删除本行，来源在提示代码时转入「未修复缺陷」 |

## 仓库验证缺口

下列条目是仓库自己的测试与验证轮次还欠的工作，应用的合同与行为不因它们改变。

| 编号 | 现象 | 影响范围 | 规避方法 |
|---|---|---|---|
| clock-sensitive-tests-under-load | 约六十八个用例仍按本机真实时钟的期限或固定等待判定，期限取放宽后的值，收录标准与逐文件清单见[细节](#clock-sensitive-tests-under-load) | 这些用例证明因果与合同，不证明负载下的时延上界；固定窗口下的否定断言在负载高时可能在迟到写发生之前就通过 | 时延上界以 [BENCH](BENCH.md) 的性能门禁为准，不从这些用例推断。以后放宽真实时钟期限的提交同时登记进细节清单；全部改为公开 API 立即触发加 `until_async` 轮询（见 `.claude/rules/testing-contract.md` 的时序约定）后删除本行 |

### clock-sensitive-tests-under-load

下列用例仍按本机真实时钟的期限或等待判定，期限取的是放宽后的值。收录标准：`crates`、`capabilities`、`plugins` 下测试代码（含内联 `mod tests`）里测试体顶层的固定 sleep 或固定期限，随后断言某件事没有发生（固定窗口否定断言），或断言后台工作已在这段时间里完成（固定正向等待）；只为让本机时钟越过一个期限的 sleep 在负载下只会等得更久，不收录。`elapsed() <` 上界另见下文「缺少运行记录的验证项」的「测试里其余的耗时上界」一行。

本机，固定窗口否定断言：

- `capabilities/resident/src/actor/run_loop/tests/mod.rs`：tick 间隔为零时 120ms 内没有 tick；超出 `Instant` 表示范围的 idle 与 tick 间隔在 50ms 后仍常驻且没有 tick；让出信号之后 100ms 内 tick 计数不变。
- `crates/core/src/plugin/task_group/tests.rs`：20ms 后 shutdown 仍未结束。
- `crates/kxed/tests/integration/runtime_surface/lifecycle.rs`：流式响应体未释放时 20ms 后 shutdown 仍未结束。以「新连接连不上」作 drain 已开始的见证不成立：停止 accept 之后监听 socket 仍在，连接照样进内核 backlog。
- `crates/kxed/tests/integration/runtime_surface/protocols.rs`：缺省订阅者（只在 emit 所在进程执行一次）命中一次后 20ms 内没有第二次。
- `crates/kxed/tests/integration/runtime_surface/udp.rs`：已绑定来源收到回复后 100ms，放大拒绝计数仍为 1。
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
- `capabilities/task/src/service/supervise_tests.rs`（内联测试文件）：持 scheduler 锁 200ms 等 supervisor 进入授权检查与退出检查之间的窗口，放锁后 200ms 内 supervisor 仍未返回；负载下 supervisor 在 200ms 内还没进入这段窗口时，「窗口内授权的 drain 等 plugin stop」没有被覆盖，用例照样通过。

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
- `capabilities/task/tests/storage_sql/faults/shutdown.rs` 的 `plugin_drain_keeps_a_window_when_the_release_reservation_exceeds_the_budget` 用 `control_deadline` 10s、停机窗口 8s，释放预留被截到剩余窗口的一半，留给 300ms 后放行的 Task 约 4s drain 窗口，靠两者之比判定（`72fac66c`）。
- `capabilities/task/tests/storage_sql/graph_service/mod.rs` 的单连接图用例把 `control_deadline` 取为连接超时的 3/5、租期取它的 4 倍，停滞窗口为一个租期。
- `capabilities/task/tests/storage_sql/faults/dispatcher.rs` 与 `capabilities/task/tests/storage_sql/faults/dispatcher_exit.rs` 的慢交还用例给每次交还注入 200ms 延迟，`control_deadline` 用租期 30s 的三分之一（10s）。原先的 400ms 期限扣掉这 200ms 只剩 200ms 给真实库，PostgreSQL 并行负载下交还超时、租约留到到期，用例 FAIL 过（`0e5aed28`）。
- `plugins/search/tests/search/sync/relay.rs` 两个用例的 relay 租约 2s（`7e525573`）。

真实库与外部服务，固定正向等待：

- `capabilities/task/tests/storage_sql/group_commit.rs` 的 `a_stale_finish_leaves_the_rest_of_its_batch_committed`、`a_rolled_back_batch_is_redone_item_by_item`、`an_admit_expiring_before_its_batch_starts_is_overloaded_and_never_written` 与 `a_write_blocked_on_a_row_lock_does_not_hold_other_writes`：每次放出后台写入后固定等 `SETTLE`（300ms）让它进入行锁等待或占住批次通道。负载下写入还没排上时，前两个用例不覆盖同批语义也会通过，第三个在批量提交（`grouped`）的后端上会走到 `other => panic!` 分支假失败。改为轮询 `pg_locks` 或 `performance_schema.data_lock_waits` 等到等待者出现后删除本条。

真实库与外部服务，按本机 sleep 等一段时间再做否定断言：

- `capabilities/task/tests/storage_sql/faults/linked.rs` 的「从未提交的接纳在一个租期后释放监听」用例等一个租期（监听退出唯一的公开结果是释放结果槽位，`result_items = 1` 时没有放见证的第二个槽位）。
- `capabilities/task/tests/storage_sql/faults/confirmation.rs`：1800ms 后仍为 `Running`。
- `capabilities/task/tests/storage_sql/cron_service.rs`：取消计划后 50ms 内已接纳的 occurrence 没有结束；取消若误传到 occurrence 但传播晚于 50ms，用例照样通过。
- `capabilities/task/tests/storage_sql/process/remote.rs`：冻结的 worker 恢复后 800ms 内不完成。
- `capabilities/task/tests/storage_redis/late_writes.rs` 两个用例：重连后 3s 内放弃的接纳不落地。
- `capabilities/task/tests/storage_sql/process/mod.rs` 与 `capabilities/task/tests/storage_sql/process/graph.rs`：冻结的 owner 收到 SIGCONT 后 700ms 内没有 `finished:`。
- `capabilities/task/tests/storage_redis/lifecycle.rs`：350ms 后 attempts 为空、lease 为 None。
- `capabilities/task/tests/storage_redis/process.rs`：子进程 sleep 2s 后才写 `finished`，父进程据此断言计数为 0。
- `plugins/search/tests/search/sync/inflight.rs`：调用方丢弃一轮后 200ms 内 attempts 不变，再按本机 sleep 一个租约等它到期。
- `plugins/search/tests/search/sync/stop.rs`：3.3s 后托管循环仍未结束。
- `crates/kxed/tests/integration/task_storage_distribution.rs`：只有调度角色的进程上 200ms 后仍为 `Queued` 且未在本地执行。
- `crates/kxed/tests/integration/task_plugin/storage.rs`：关闭执行的进程上 50ms 后仍为 `Queued`。
- `crates/kxed/tests/cli_command.rs`：启动档命令进程上 2.5s 后 Task 仍为 `Queued`、Cron 没有 occurrence。

按本机时钟等存储时钟到期：

- `plugins/search/tests/search/sync/lease.rs` 按本机 sleep 1.1s 等 relay 租约到期、1.5s 持锁越过回表等锁。
- `plugins/auth/src/tests/stateful/sql_lifecycle.rs` 的跨连接 token 用例按本机 sleep 3.1s 等数据库里的 token 过期。

图 root 接管、接纳期限、子结果保留期、持久结果保留期、`claim_locking`、Cron 重启补跑与未就绪进程的 Cron 激活等待、Redis cache 的 `time_to_live`、`time_to_idle` 与跨进程 generation 失效已改为公开 API 立即触发或按存储时钟加 `until_async` 轮询，`capabilities/task/tests/storage_sql/linked.rs` 改为独立 token 见证与 `consume = false` 指定执行者，都不在本清单。

下列 `timeout(..).is_err()` 写法不收录：被等的一方在整个窗口内由构造保证阻塞（外部事务持有写锁或行锁、闸门许可被全部占住、代理处于 Hold、handler 是 `std::future::pending()`、容器被暂停），窗口只用来让调用方放弃，负载只会让阻塞更久。它们是：

- `capabilities/task/src/storage/sql/transaction/tests.rs`
- `capabilities/task/src/storage/sql/connection/tests.rs`
- `capabilities/task/src/storage/sql/group/tests.rs` 的第一个 `timeout`
- `capabilities/task/tests/storage_sql/settlement.rs`
- `capabilities/task/tests/storage_sql/faults/confirmation.rs` 的 50ms `result` 等待
- `capabilities/task/tests/storage_sql/cron_store/validation.rs`
- `capabilities/task/tests/storage_sql/graph_store/root_writes.rs`
- `capabilities/task/tests/storage_sql/pause_consistency.rs`
- `crates/fabric/src/handle/tests/shutdown_outcome.rs`
- `capabilities/presence/tests/integration/shutdown_fanout/disconnect.rs`
- `plugins/redis/src/plugin.rs`（内联 `mod tests`）

覆盖面：checkpoint 与 drain 覆盖 Task 领取，renewal、confirmation、remote、late_writes 与 `process` 系列覆盖续租失败、结算确认、冻结 owner 与断线重连后的不重复执行，integrity 覆盖保留期后的 prune。

### 缺少运行记录的验证项

下列测试、补丁判据与验证轮次缺少当前代码上的运行记录，状态记 UNKNOWN。UNKNOWN 不等于 FAIL，也不能当作 PASS 使用。每行对应一次能解除它的运行；改动经过记在 CHANGELOG 与 `docs/verification/`，这里只链接最近一次相关记录。解除后按 revision 存档到 `docs/verification/`、登记索引并删除该行。

| 项目 | 状态 | 现象 | 影响 | 解除条件 |
|---|---|---|---|---|
| 长时间 fuzz | UNKNOWN | 回归样本回放（`cargo xtask fuzz replay`）最近在 `7f03383b` 上 PASS，见 [第 42 轮收口记录](verification/2026-10-12-7f03383b-r42-closeout.md)。变异运行有六次，都不超过 60 秒：单个 target 60 秒的四次是 `resident_payload` 在 `0e5aed28` 上、`dispatch_envelope` 在第 34 轮（`43db2ccc`，[收口记录](verification/2026-10-10-43db2ccc-r34-closeout.md)）、`task_cron_and_ids` 在第 38 轮（`6ec69207`，[收口记录](verification/2026-10-11-6ec69207-r38-closeout.md)）、`node_stat` 在第 40 轮（[收口记录](verification/2026-10-11-569be9a1-r40-closeout.md)）；全 target 的两次是 `305083b7` 上 Linux ASan 每个 target 60 秒（[记录](verification/2026-10-08-305083b7-fuzz-asan.md)）与 `8de5f302` 上每个 target 10 秒（[记录](verification/2026-10-12-8de5f302-fuzz-10s.md)，41 个 target 全部 PASS，macOS 上不带 sanitizer，覆盖改成 CBOR 的入口与 `task_payload`）。此后新增的 `app_signed_token`、`channel_request`、`http_page_query`、`maintenance_bypass`、`seaorm_keyset_cursor` 与 `webhook_signature` 六个 target 只有种子回放，没有做过变异运行 | 解码入口上需要长时间变异才能触发的崩溃只能由单测发现 | 运行 `cargo xtask fuzz run --seconds 1200`，全部 PASS |
| sqlx-core TLS flush/shutdown 补丁的回归判据 | UNKNOWN | `capabilities/task/tests/storage_sql/faults/blackhole_release.rs` 的两条 MySQL TLS 用例只在带补丁的 sqlx-core 上运行过 | 不能证明这两条用例在去掉补丁时会失败，补丁退场时缺少判据 | 对原版 sqlx-core 运行 `cargo xtask services rounds --sql mysql --only task-sql-blackhole`，确认 FAIL |
| `cargo xtask release` 的其余步骤与 verify-all | UNKNOWN | release 的 license、rustdoc 与 package 在 `a4da2aa8` 上 PASS，覆盖新 crate `kxed-plugin-notify`、`kxed-plugin-http-client` 与新增依赖，见 [第 50 轮 G8 记录](verification/2026-10-14-a4da2aa8-r50-g8-reliability.md)。含 release 全部步骤与 verify-all 的最近记录仍是 [`d6784d5e` 的 verify-all](verification/2026-10-12-d6784d5e-verify-all.md) | compose、deploy-static、deploy-template 与 perf-smoke，以及部署 smoke、真实库全轮次、reliability 全集与 readme-consumer 停在 `d6784d5e` | 运行 `cargo xtask release --only compose`、`--only deploy-static`、`--only deploy-template`、`--only perf-smoke` 与 `cargo xtask verify-all`，各按 revision 存档，全部 PASS 后删除本行 |
| nextest 报出的 LEAK | UNKNOWN | gate 的 test 步多次报 LEAK，记录只写「不影响结论」。第 49 轮本机 gate 的 nextest 输出里是 `kxed` lib 的 `assembly::task_adapter::tests::an_affine_retry_recomputes_the_owner_once_the_dead_target_leaves_the_view`；更早的本机 gate 里反复出现的还有 full-backend 的 `tests::compute_serves_the_documented_budget_of_1024_*` 三条、`kxed::residents` 的 `shutdown_budget_matrix::*` 与 `resident_shutdown_result::*`；第 50 轮 G8 定向运行 `kxed-smoke` 的 `control::` 时首轮报过 1 个 LEAK，按序号推断是 `control::a_retried_task_without_dead_letter_warns_in_the_check_and_at_start`，重跑 7 次没有复现，见 [G8 记录](verification/2026-10-14-a4da2aa8-r50-g8-reliability.md) | LEAK 表示用例结束后仍有子进程或句柄持有输出管道；不点名时子进程未回收会被掩盖，负载高时与其他用例争端口或文件锁 | 逐条定位来源：子进程或后台任务未回收的在用例收尾处回收；确属 nextest 判定窗口内的迟退，在记录里写明依据。此后各 gate 记录点名 LEAK 用例，全部有结论后删除本行 |
| `list_cron` 的执行计划 | UNKNOWN | PostgreSQL、MySQL 与 TiDB 上 `list_cron` 的查询是否选用 `kxed_cron_declared` 索引，没有 `EXPLAIN` 记录；用例只证明结果正确 | 计划数多时 Cron 启动对账与列举可能退化成全表扫描 | 在三种 SQL 后端上对 `list_cron` 的查询执行 `EXPLAIN`，确认走 `kxed_cron_declared` |
| 根 README 快速开始在仓库外经 git 依赖的构建运行 | UNKNOWN | 快速开始改为 `#[kxed::main]` 之后，仓库外经 git 依赖的构建运行没有记录；workspace 内由 guide-check 重建同样的代码（`01-start.md`），最近一次仓库外 PASS 是改写前的 [82389240 定向轮次](verification/2026-10-09-82389240-round19-rounds.md) | git 依赖与补丁表下，读者照抄快速开始能否编译运行没有当前证据 | 推送后运行 `cargo xtask verify-all --only readme-consumer`（它按已推送的 HEAD 在仓库外构建、启动并请求 `GET /`），PASS |
| 部署拓扑的容器运行 | UNKNOWN | 部署资产改动之后只经过 `compose` 与 `deploy-static` 静态检查，运行时 smoke 与 kind 滚动发布停在改动之前，细节见 [部署拓扑的运行缺口](#部署拓扑的运行缺口) | split 运维面、seeds 启动、固定子网、豁免网段与 namespace owner 五项行为没有运行证据，逐项见同一小节 | 在 Docker Hub 拉取可用的主机上运行 `cargo xtask verify-all --only deploy`（compose 五个拓扑、container 与 ec2-proxy），再运行 `cargo xtask k8s-rolling`，并在 kind 上 `kubectl apply -k deploy/k8s/split` 确认 public 与 background 都就绪，全部 PASS |
| 结构重构之后的性能 | UNKNOWN | 本机部分已测：[`0c223554` 校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md)把 `0c223554` 与 CBOR 之前的 `87ebe624` 同机交替各跑 6 次，同轮比值中位数 HEAD / `87ebe624` 为 F1 0.894、F1d 0.984、S10 1.036、S15 1.101；S9、S13 按 B0 归一，HEAD 一侧 B0 偏低，改看吞吐 S9 0.927、S13 0.896，同轮不受 CBOR 影响的 S3 吞吐为 0.888。只有 S15（dispatch）高出 5%，归属 CBOR 并已接受；3 次 perf-smoke 全部 PASS，上限与锚点已重定，见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)「结构重构后业务载荷编码改为 CBOR」一行。AWS 的定向部分已测，见表后的说明。没有运行的是 bench-gate 本机部分（S6、S11、S12、S12b、第 3.6 节与第 3.7 节 E 系列）与 AWS 上需要外部数据库的面、第 3.3 至 3.7 节的多进程批次，`HELLO_VERSION` 11 与 `RetryPolicy` 存储形状改动之后同样没有这些运行；dispatch 拆分与 S10 的归属见表后的说明 | CBOR 带字段名，接近 64KiB 帧上限的载荷更早得到 413；AWS 1 vCPU 上 S13 已低于 N=1 下限，S15 与轻量 dispatch 明显下降，其中 CBOR 的份额没有同机 A/B | 按 bench-gate 跑本机部分与 AWS 的多进程批次和外部数据库面，写以 revision 命名的记录 |
| Dockerfile 模板注册了 `SecurityPlugin` 时的改法 | UNKNOWN | [`deploy/template/Dockerfile`](../deploy/template/Dockerfile) 的默认写法由 release 的 `deploy-template` 步骤构建运行（运行时以 `-e KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true` 显式承认），[第 32 轮收口记录](verification/2026-10-10-831e0341-r32-closeout.md) PASS；模板注释给注册了 `SecurityPlugin` 的应用的改法（把预检行的 `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true` 前缀换成 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer`）不在这一步里，没有构建运行记录 | 照注释改完的模板在构建期预检或启动上出现回归时，用户第一次照抄才会碰到 | 运行 `cargo xtask release --only deploy-template`：它在默认写法之外构建注册了 `SecurityPlugin` 的变体，按注释换掉预检前缀后请求 `9090/readyz` 得到 200，并确认不换前缀时构建期预检失败；PASS 写进以 revision 命名的记录 |
| Valkey 上命名 Cron 启动对账的偶发 `CronCommitUnknown` | UNKNOWN | [第 23 轮收口记录](verification/2026-10-10-b03ebd8e-r23-closeout.md)的 Valkey task-kv 首轮里，`cron_named::reconciliation_pages_through_many_plans_and_respects_generations` 在 `retire_undeclared_app_crons(.., 2)` 处返回过一次 `CronCommitUnknown`（Valkey 命令 `Unavailable`），复跑与之后的 Valkey task-kv 都没有再出现，原因没有定位 | 启动对账把 `CronCommitUnknown` 当作瞬时错误有界重试，仍失败时在后台每隔 `tasks.storage.lease_duration` 续对账；在此之前未声明的计划继续触发，失败计入 `kxed_task_cron_reconcile_failure_total` 并由告警 `KxedTaskCronReconcileFailed` 报出。如果来源在代码里，Valkey 上的对账会反复失败，未声明计划的停用随之推迟 | 用 `cargo xtask services rounds --kv valkey --only task-kv` 连续运行该用例至少 20 次并采集 Valkey 慢日志与 `Unavailable` 的底层错误；来源属于测试环境时给用例补按代次重试的收敛断言，来源在代码里时转入「未修复缺陷」 |
| verify-all 负载下 task-sql 在 PostgreSQL 上的偶发 `Timeout` | UNKNOWN | [`d6784d5e` 的 verify-all 记录](verification/2026-10-12-d6784d5e-verify-all.md)里，task-sql 在 PostgreSQL 上 `graph_service::mapper_replay_reuses_children_before_and_after_seal` 一次存储调用返回 `Timeout`；当时本机 1 分钟负载在 12 以上，verify-all 已连续运行约一小时。随后同一提交上 task-sql 在两个后端各重跑 3 次，6 次全部 PASS（负载 9 到 13），原因没有定位。同一轮 MySQL 上 `faults::graph::batch::chunked_batch_retries_a_lost_reply_without_duplicate_children` 观察到的分批 `[64, 64, 64, 6]` 不是缺陷：子任务没有重复已由同一用例的 `finished == count` 证明，多出的一批是负载下的应答重试，用例现在只断言每批不超过上限、总量覆盖重试与最后一批是 6 | 负载下 PostgreSQL 上的图 mapper 重放用例可能因一次存储调用超时失败，来源是否在代码里没有证据 | 在空闲负载低于 5 的主机上把 `mapper_replay_reuses_children_before_and_after_seal` 连续运行 20 次；能复现时采集超时的存储调用，来源在代码里时转入「未修复缺陷」；不能复现则按负载下的时钟敏感用例并入 [clock-sensitive-tests-under-load](#clock-sensitive-tests-under-load) |
| BENCH 第 1.1 节登记的性能 UNKNOWN | UNKNOWN | 下列各项的数字、依据与解除条件只记在 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的同名行：「S12 MySQL N=10 的存储错误」「S4 下限」「S9 下限」（S4-plain 本机归属；两者的 AWS 下限在 `fac7c6e6` 上为 FAIL）「相对 `cb9cede9` 的单实例回退：F1d、F3、S9、S10、S15」「perf-smoke 放宽判定后的拦截能力」（真实运行部分）「1 vCPU 容器冒烟（`perf-smoke --one-vcpu`）的比值上限」「S21 两小时混合负载 soak」「S20 的 Linux RSS」「命令进程判定与 WebSocket 身份复查之后的调用路径」（S9、S10 与 S16 升高的归属） | 见 BENCH 对应行。S4-plain 本机归属、拦截能力的真实运行、`--one-vcpu` 上限与命令进程判定之后的归属四项只需本机，不在每次收口运行：S4-plain 与锚点的两次交替都不足以归属，候选提交与复测命令在 [BENCH 的 S4 下限的证据与复测](BENCH.md#s4-下限的证据与复测)，干净 HEAD 上按该小节复测后解除；perf-smoke 的复跑与多数通过能否在真实运行上拦住稳定回退没有证据；只在 1 vCPU 出现的回退在不跑 AWS 的轮次里拦不住 | 按 BENCH 对应行的解除条件运行，结果写进以 revision 命名的记录，BENCH 该行改为 PASS 或删除后同步删去这里的名称 |
| 大数据量下 Task 普查的耗时 | UNKNOWN | 三种普查的耗时都随记录数增长，各自受 `tasks.storage.startup_timeout` 约束：`TaskService::backlog()` 按页普查全部未结束记录；`TaskService::dead_census()` 在 SQL 存储上是一次聚合查询，经死信索引定位后逐行回表，在 Redis 存储上按页逐条读死信记录，耗时随保留期内的死信数线性增长；本机 `stat` 的 Cron 一段按声明逐页翻完全部计划；`cron list` 不带 `--task` 时 SQL 存储是一条不带声明条件的查询，走不了 `kxed_cron_declared` 的声明前缀，Redis/Valkey 存储读跨声明索引 `:cron-catalog`，带 `--task` 时每次脚本至多比对 512 个成员，读取量随全部计划数增长；`cron run` 按 id 直查，按名字查找时套同一个整体期限。真实库用例只覆盖跨一页的数据量，`cron list` 在计划很多、已取消记录占多数时的执行计划没有核对，10^6 条未结束记录、10^6 条保留期内的死信与大量 Cron 计划下的耗时在 SQLite、PostgreSQL、MySQL 与 Redis 上都没有测量 | 默认 `startup_timeout` 在大数据量下是否够用没有结论，不够时 `backlog()` 与 `dead_census()` 返回 `TaskControlError::Timeout`，`task list` 报错退出，`stat` 的对应段读取失败、命令以 1 退出 | 在 [BENCH 第 3.6 节](BENCH.md#36-共享数据源的持久-task-门禁) 的共享数据源上分别写入 10^6 条未结束记录、10^6 条保留期内的死信与 10^4 份 Cron 计划，测量 `backlog()`、`dead_census()` 与 `stat` 的 Cron 一段的耗时，并把预算写进 BENCH；`cron list` 另在 PostgreSQL 与 MySQL 上建 10^5 条计划后对不带 `--task` 的查询执行 `EXPLAIN` |
| 测试里其余的耗时上界 | UNKNOWN | 真实存储用例已改为公开 API 立即触发加 `until_async` 轮询（例外见 [clock-sensitive-tests-under-load](#clock-sensitive-tests-under-load)），其余用例仍有下列耗时上界没有逐条结论：`crates/kxed/src/outbound/stall.rs` 的 `a_reader_that_only_keeps_pace_with_a_full_backlog_is_evicted`、`crates/kxed/src/tests/http_shutdown_upgrade.rs` 的 `an_upgraded_connection_releases_its_lingering_close_before_shutdown_returns`、`crates/kxed/src/tests/http_shutdown.rs` 的 `a_lingering_close_is_cancelled_by_the_http_drain`、`crates/kxed/src/protocol/tcp/writer.rs` 的 `an_idle_writer_ends_once_the_peer_has_failed_and_not_before`、`crates/kxed/src/assembly/cron_placement/tests.rs` 的 `a_round_shares_one_deadline_across_fanout_waves`、`plugins/search/src/plugin.rs` 的 `a_cancelled_analytics_query_releases_its_pool_slot_within_the_bound`、`plugins/redis/src/tls.rs` 的 `a_slow_certificate_store_is_bounded_by_the_startup_timeout`、`tools/xtask` 两处与 `plugins/livecell/fly/src/seaorm/tests` 两处。快侧没有声明期限、上界取停机预算 `UNTESTED_DEADLINE` 五分之一的有 `plugins/auth/src/tests/stateful/lifecycle.rs` 的 `a_stalled_cleanup_stops_with_the_plugin` 与 `plugins/redis/tests/lifecycle/runtime.rs` 的 `shutdown_during_a_stalled_reconnect_does_not_wait_out_the_deadline`；两侧都没有声明期限的是 `plugins/search/tests/search/contract/analytics_contract.rs` 的 `raw_limit_bounds_the_call_on_a_large_result`（真实 ClickHouse 或 SQL 上一亿行结果集的截断调用，`LIMITED_CALL` 2s）。`cargo xtask code-shape` 拒绝测试文件里 `.elapsed()` 及由它赋值的变量与字面量 `Duration` 的 `<`、`<=` 比较，新增上界只能写成几何中点或具名期限 | 主机满载时这些上界可能让用例误报 FAIL | 按 `.claude/rules/testing-contract.md` 的时序约定逐条改为断言因果，或确认它区分两个相差 5 倍以上的期限并取几何中点 |
| Redis Cluster 下 `session stat` 的计数 | UNKNOWN | [Session README](../plugins/session/README.md) 写明 Redis Cluster 逐个主节点扫描，这个分支（`scan_cluster`）没有在 Redis Cluster 上运行过，见 [命令层收口记录](verification/2026-10-11-40f4b1b5-artisan-closeout.md) | Redis Cluster 作 session 后端时，`session stat` 的 `count` 是否覆盖全部主节点没有证据 | 在 `cargo xtask services rounds` 的 `redis-cluster` 轮次加一条 ignored 用例：写入落在多个 slot 的 session 后断言 `count`，运行并 PASS |
| `/stat?cluster=1` 并发请求下的 429 | UNKNOWN | 「同一进程同时只执行一次收集」只有先持有许可、再直接调用 handler 的单测，没有用两个并发 HTTP 请求触发过，见 [命令层收口记录](verification/2026-10-11-40f4b1b5-artisan-closeout.md) | [SECURITY.md](../SECURITY.md) 把它写成不带认证的 `/stat` 限制集群收集的手段，真实并发下第二个请求是否得到 429 没有证据 | 在 smoke 的 stat 用例里对同一个 management 端口并发两次 `GET /stat?cluster=1`，断言一个 200、一个 429 |
| 不经 `#[kxed::main]` 的 binary 带命令词启动时的 warn | UNKNOWN | 判定函数只有 `Tree::has_root` 的单测，没有用真实进程带着命令词启动一个不经 `#[kxed::main]` 的 binary，见 [第 40 轮收口记录](verification/2026-10-11-569be9a1-r40-closeout.md) | 这类 binary 带命令词启动时会直接启动服务，warn 是否写出、文案是否指向 `#[kxed::main]` 没有证据 | 在 smoke 或 `tests/repo` 加一个手写 runtime 的 binary，带本 App 的命令词启动，断言日志里有这条 warn |
| release 构建下命令进程的 slow poll 警告 | UNKNOWN | 启动档命令曾在 stderr 多出一行 slow poll 警告，来源是首次安装 metrics recorder 的同步耗时，已挪到 `spawn_blocking`；警告消失只在 debug 构建上确认过，见 [命令层收口记录](verification/2026-10-11-40f4b1b5-artisan-closeout.md) | release 构建的时序不同，命令的 stderr 是否仍为空没有证据；脚本把非空 stderr 当作失败时会误判 | 用 release 构建运行一条启动档命令（如 `kxed-smoke task list`），确认 stderr 没有这一行 |
| Linux 上 Fly 密码提示与 y/N 确认的关回显 | UNKNOWN | `da496dcc` 把关回显改用 nix 的 termios 封装之后，`kxed-plugin-livecell` 的伪终端用例（含预输入丢弃与操作者一侧关闭两条）只在 macOS 上运行过，见 [第 43 轮收口记录](verification/2026-10-12-3ac7bfa3-r43-closeout.md)；破坏性命令的 y/N 确认同样关回显并丢弃预输入，两处共用的 `kxed-core` `command::echo` 伪终端用例也只在 macOS 上运行过，见 [第 47 轮收口记录](verification/2026-10-13-b8f4f37f-r47-closeout.md)；full-backend 不编入 Livecell，container smoke 的 Linux image 不含 Fly 这段代码 | Linux 上能否关回显、命令退出后能否恢复没有运行证据 | 在 Linux 容器或主机上运行 `cargo nextest run --locked -p kxed-plugin-livecell --all-features` 与 `cargo nextest run --locked -p kxed-core --lib -E 'test(/command::echo/)'` 并存档；systemd 主机上的取证见 [部署拓扑的运行缺口](#部署拓扑的运行缺口) |
| release 构建在回环上拒绝隐式 overlay 的分支 | UNKNOWN | `crates/kxed/src/assembly/transport/exposure/mod.rs` 的拒绝只在 release 构建（`!cfg!(debug_assertions)`）下触发；`crates/kxed/tests/integration/exposure_policy.rs` 的 `an_implicit_overlay_on_loopback_is_refused_only_by_a_release_build` 已写好 release 一支的断言，但 gate 与 release 都用 debug 构建运行测试，xtask 里的 `--release` 只用于构建 bench，这一支没有执行过 | 没设 `KXED_ENV`、读到缺省环境 `local` 的 overlay 时，release 构建的公开连接进程绑回环也启动失败，这条合同（[配置参考](CONFIGURATION.md) 的拓扑表）没有运行证据 | 用 `cargo test --locked --release -p kxed --test integration exposure_policy::an_implicit_overlay_on_loopback_is_refused_only_by_a_release_build` 运行这条用例，PASS 后存档并删除本行 |
| stdin 是终端而 stderr 被重定向时 Fly 提示的拒绝 | UNKNOWN | 只有提示判定的单元用例，没有在真实终端上运行，见 [第 42 轮收口记录](verification/2026-10-12-7f03383b-r42-closeout.md) | 这种调用下命令应以 64 退出且不读输入，没有进程级证据 | 在伪终端上把 stderr 重定向后运行 `fly user create`，确认退出码 64 且输入没有被读走，存档后删除本行 |
| Task 数据源分区里迟到送达的终态提交 | UNKNOWN | `kxed-task-orchestrator --datasource-partition` 让进程 2 上的 handler 在切断期间返回，五个后端上这些 Task 的终态都来自接管方，判据见 [BENCH 第 3.6 节](BENCH.md#36-共享数据源的持久-task-门禁)第 8 条。PostgreSQL 上开 `log_statement = 'mod'` 核对过一次：恢复之后进程 2 发出的结算语句全部属于恢复后新提交的 Task，切断期间的结算在取连接或开事务处就放弃了，没有一条语句留到恢复后送达 | 「旧 owner 的结算语句在恢复后才送达、由租约条件挡下」这条路径没有被触发过，现有证据只证明结算没有覆盖接管方；MySQL、TiDB、Redis 与 Valkey 上被放弃的结算是否送达没有核对 | 构造语句已写进连接、在途时切断的结算（例如在结算语句发出后才加丢包规则），在 PostgreSQL 语句日志、MySQL general log 或 Redis/Valkey `MONITOR` 里看到恢复后送达、带进程 2 旧租约的结算并确认行未改写，记录写进以 revision 命名的文件后删除本行 |

「结构重构之后的性能」一行的说明：

- AWS 参考环境的 [`c0474457` 定向复测](verification/2026-10-12-aws-c0474457.md)覆盖单实例 B/F、HTTP 对照、dispatch 与不需要外部数据库的 16 个性能面：S4、S9、S13、S16 低于 N=1 下限，S15、S10 与轻量 dispatch 明显下降，数字与候选只记在 [BENCH 第 1.1 节](BENCH.md#11-证据边界)。没有测的是需要外部数据库的面（S12、S12b、S18、S23）。
- 之后的 [`fac7c6e6` 定向复测](verification/2026-10-12-fac7c6e6-aws-targeted.md)只测 S4、S9、S13、S15、S16 与 dispatch 拆分：S13 回到 N=1 下限之上，S4、S9、S16 仍低于下限，数字同样只记在 BENCH 第 1.1 节。

- dispatch 本机拆分的 `payload_codec` 为每次调用 0.678us，完整 `#[dispatch]` 为同轮 Tokio 的 0.619 倍，这组拆分只跑了一次，没有与 postcard 时期同机配对，只说明量级。AWS 1 vCPU 上 `fac7c6e6` 的同一拆分见 [BENCH 第 1.1 节](BENCH.md#11-证据边界)的 dispatch 一行。
- `48868307` 把 S10 的被测路径改为 `ctx.emit` 的 Emit builder 之后，本机对照 `0c223554` 锚点比值高 6.5%，已登记归属，见 BENCH 第 1.1 节「S10 经 Emit builder 的发布路径」一行。

### 部署拓扑的运行缺口

最近一次运行记录：

- deploy 运行时 smoke：[`d12a3841` verify-all](verification/2026-10-08-d12a3841-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md#deploy)。
- kind 滚动发布：[`305083b7` 记录](verification/2026-10-08-305083b7-k8s-rolling.md)。
- `deploy-static`：[第 35 轮收口记录](verification/2026-10-10-46e22bdb-r35-closeout.md)，Docker Hub 镜像按 `KXED_SERVICES_REGISTRY` 走镜像源，本机 PATH 里运行失败的 kubeconform 改在容器里校验，全部 PASS。EC2 proxy smoke 与 verify-all 的 Compose 拓扑 smoke 在 [`d6784d5e` 的 verify-all](verification/2026-10-12-d6784d5e-verify-all.md) 里运行过，五项都在拉取镜像时因 Docker Hub 返回 `access token has insufficient scopes` 而 FAIL，没有运行到被测代码。
- full-backend image 的构建与 container smoke：[第 44 轮收口记录](verification/2026-10-12-b9cb743b-r44-closeout.md)，前端与基础镜像经 `KXED_SERVICES_REGISTRY` 取，`tests/deploy/container-smoke.sh` PASS，覆盖入口脚本的预检分支、`--env` 启动与容器旁执行运维命令；入口脚本拒绝 `--json` 与 `--color` 的分支不在 container smoke 里，只由 `tests/deploy/static-entrypoint.sh` 的替身用例覆盖；verify-all 的 image 步按同一变量构建。

此后只经过 release 的 `compose` 与 `deploy-static` 静态检查的部署改动：

- 代理连接上限、固定子网与来源豁免、JWT 密钥名。
- split 拓扑 background 的 HTTP 绑定与进程内数据面。
- `deploy/k8s/template` 加 `deploy/k8s/full-backend` 的拆分，Compose n1 的两份文件。
- `security.trusted_proxy.policy` 从两份通用模板移到 full-backend 叠加层；示例的 `peer` 从基础配置移到 local overlay，image 里不再带它，container smoke 改为显式注入。
- 启动增加了配置 section 缺 owner 时失败的判定。
- `deploy/ec2/kxed-command.sh` 带上了 unit 的沙箱属性与 `StateDirectory`，并同时带 `systemd-run` 的 `--pty` 与 `--pipe`；`deploy-static` 只核对属性与 `kxed.service` 逐项相同、两个开关都在。
- `kxed.service` 把预检从 `ExecStartPre` 挪进 `ExecStart` 的 `/bin/sh -c` 并加了 `RestartPreventExitStatus=78`；`deploy-static` 只核对这两行的文本，`systemd-analyze verify` 只解析替换过 `ExecStart` 的副本。

没有运行证据的行为：

- split 的 background 只绑回环后，运维面能否经 9090 访问。
- k8s split 的 background 在 `kxed-resources` 缺 `redis.toml` 时，是否因 session 落到进程内实现而在带 seeds 启动时失败。
- 固定子网是否与本机 docker 地址池冲突。
- 豁免网段内的 HTTP、WebSocket 与 TCP 连接能否建立。
- 各拓扑经 `KXED__*` 或挂载文件配置的 namespace 是否都有已注册的 owner plugin；缺时默认 `config.strict` 下进程启动即失败。
- `deploy/ec2/kxed-command.sh` 经 `systemd-run` 执行命令时是否读到 unit 的环境文件与工作目录，带沙箱属性后启动档命令能否照常写 `/var/lib/kxed`。仓库里没有起 systemd 的 smoke，要在装了 `kxed.service` 的 EC2 实例上执行 `sudo /opt/kxed/bin/kxed-command.sh about` 与 `task list`，确认环境名是 production 且退出 0。
- `kxed.service` 在配置错误时是否停在 failed 而不重启。依据是 systemd 的 `service.c` 只拿主进程的退出码比对 `RestartPreventExitStatus`，没有在 systemd 主机上运行过。要在装了 unit 的实例上取证：把 `auth.toml` 的密钥清空后 `sudo systemctl restart kxed`，确认 journal 里只有一份 `config check: FAIL` 报告、`systemctl show kxed -p NRestarts` 不增长、状态是 failed、`systemctl show kxed -p ExecMainStatus` 为 78；恢复配置后 `sudo systemctl start kxed` 能启动，SIGTERM 仍在 `TimeoutStopSec` 内停掉经 `exec` 替换后的服务进程。
- `deploy/ec2/kxed-command.sh` 下 Fly 的密码与 TOTP 提示能否不回显地读到输入、退出码是否原样传回。有两层改动都没有在 systemd 主机上运行过：脚本同时带 `--pty` 与 `--pipe`，提示本身改为读 stdin、写 stderr 并在继承的 fd 上关回显，不要求控制终端。脚本一层的依据只有 systemd 252 的 `systemd-run` 手册（两个开关同用时 stdio 全是终端取 `--pty`，否则取 `--pipe`；`--wait` 把服务的返回值传回），`deploy-static` 只核对脚本带了这两个开关；提示一层由伪终端上的单元用例覆盖。要在装了 `kxed.service` 的实例上取证：ssh 终端里执行 `sudo /opt/kxed/bin/kxed-command.sh fly user create <name>`，确认两次密码提示不回显、命令以 0 退出且账户能登录；再执行 `fly user password <name> --force < password.txt` 与 `task dead list --json | jq .`，确认管道与重定向下输出没有经过伪终端；最后用一条必然失败的命令（如 `task show not-an-id`）确认两种模式下退出码都是 64。full-backend 没有注册 `FlyAccountPlugin`，取证要用注册了它的应用按 [部署指南](../deploy/README.md#执行运维命令) 复制脚本后执行。
