# 性能与容量验收

`benchmark/` 是 kxed 唯一的性能与容量资产。它属于根 Cargo workspace，使用根 `Cargo.lock`，并直接链接当前 `kxed`、`kxed-fabric` 和 `kxed-presence` 实现。它不保存替代 transport、替代 runtime 或生成代码。

Fabric 是 plugin 系统下方的执行底座，不是 plugin。这里直接测量 Fabric、Task、Presence 和 facade 私有默认 assembly，既约束框架内部传输、背压和多进程行为，也证明能力 crate 可以独立依赖；应用不被强制绑定到 `kxed` facade。

## 1. 证据语义

本文件把四类信息分开：

- 产品预算：代码必须持续满足的固定容量、内存和 deadline；
- 功能门禁：验证生命周期、错误语义和业务表面是否正确；
- 性能门禁：必须用 release binary 在实际运行时达到的阈值；
- 运行证据：在 [验收记录](verification/README.md) 中汇总已执行的命令和结果，未执行或缺少可核实结果的项目标为 `UNKNOWN`。

状态含义：

| 状态 | 含义 |
|---|---|
| `PASS` | 当前证据完整且满足对应门槛 |
| `FAIL` | 当前证据完整且未满足对应门槛 |
| `UNKNOWN` | 没有与当前工作树绑定的运行证据，不能推断通过或失败 |
| `INFO` | 输出用于诊断和趋势比较，不参与通过判定 |

`tell` 返回 `Ok` 表示消息已在信用窗口内进入发送侧 session queue，不表示远端业务 handler 已执行。`tell_acked` 等待远端 exact-route admission 和 Fabric inbound queue 接纳，不等待异步业务消费。`ask` 等待 handler reply、明确错误或 deadline。吞吐、接收增量和业务完成数不得互相替代。

### 1.1 证据边界

本文的阈值对任何 revision 都成立，某个 revision 是否达到阈值只看以该 revision 命名的验收记录。最近一次有记录的证据范围如下，表中的 PASS 只证明对应记录的 revision，当前 HEAD 一律以 `cargo xtask verify-all` 或对应门禁重跑为准：

| 项目 | 状态 | 依据或缺少的条件 |
|---|---|---|
| R9、S23、L24 | 本机记录 PASS | 修复后在本机重跑，revision 与原始输出见 [验收记录](verification/README.md) |
| 第 3.1 至 3.9 节的 ssh 放置门槛（N=1 下限与 N=10 倍率） | `fac7c6e6` 定向复测：S4、S9、S16 FAIL，S13、S15 PASS；`c0474457` 定向复测的其余项 PASS | 完整多机批次截至 [2026-10-07 `e3868034`](verification/2026-10-07-aws-e386.md)，它包含 Fabric 加密、S16 修复与 MySQL group commit；第 3.3 节容量倍率与第 3.9 节各面 N=10 倍率全部高于下限。第 3.4 节 O1-O6 与 L26 的最近证据是 [2026-10-08 `ca70bcb7`](verification/2026-10-08-aws-ca70.md)（O1-O6 全部 PASS，画像预检只要求实例位 0 至 N-1 同画像，见 [记录](verification/2026-10-08-aws-ca70.md#kxed-orchestrator)）。最近两次定向复测是 [2026-10-12 `fac7c6e6`](verification/2026-10-12-fac7c6e6-aws-targeted.md)（5 个面）与 [2026-10-12 `c0474457`](verification/2026-10-12-aws-c0474457.md)（16 个面），各自范围见表后的说明，未达到的下限见下面 S4、S16、S9 三行。需要外部数据库的面（S12、S12b、S18、S23）、S24 与第 3.5 至 3.7 节仍以 `e3868034` 为准，S12 见下面一行。S24 不在复测范围的原因、仍低的单实例指标与这些数字的适用范围见表后的说明 |
| S12 MySQL N=10 的存储错误 | UNKNOWN | `e3868034` 的 S12 在 MySQL N=10 基线阶段出现一次 `submit 22: task storage is unavailable`，按判据记 FAIL；MySQL 日志没有 ERROR 行，worker 没有日志落盘，触发 `Unavailable` 的驱动错误（连接获取超时、死锁或语句超时）不明，见 [记录](verification/2026-10-07-aws-e386.md#s12-mysql-n10-的存储错误)。解除条件：带 `RUST_LOG=warn` 并把 worker 日志落盘，在 AWS 参考环境重跑 `kxed-surfaces S12`，从 `Task storage backend call failed` 行读出驱动原文；不再出现则 S12 记 PASS，出现则按驱动错误定位 |
| S4 下限 | `fac7c6e6` 记录 FAIL | AWS 中位数 28,455/s，下限 32,000/s；证据、候选与解除条件见 [S4 下限的证据与复测](#s4-下限的证据与复测) |
| S16 下限 | `fac7c6e6` 记录 FAIL | AWS 中位数 18,981/s，下限 21,000/s；证据、候选与解除条件见 [S16 下限的证据与复测](#s16-下限的证据与复测) |
| S9 下限 | `fac7c6e6` 记录 FAIL | AWS 中位数 43,406/s，下限 49,000/s；证据、候选与解除条件见 [S9 下限的证据与复测](#s9-下限的证据与复测) |
| S13 下限 | `fac7c6e6` 记录 PASS | AWS 中位数 297,586/s，下限 290,000/s，见 [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s13)；`c0474457` 上为 FAIL（285,547/s），见 [记录](verification/2026-10-12-aws-c0474457.md#s13) |
| 相对 `cb9cede9` 的单实例回退：F1d、F3、S9、S10、S15 | UNKNOWN | `c0474457` 上这五项为 `cb9cede9` 的 0.50 至 0.86 倍，`fac7c6e6` 上 S9 与 S15 为 0.753 与 0.527 倍，S9 低于下限（「S9 下限」一行），其余四项没有门槛或高于门槛；没有同机 A/B，归属 UNKNOWN。数字与解除条件见 [相对 cb9cede9 的单实例回退](#相对-cb9cede9-的单实例回退) |
| dispatch 在 1 vCPU 上相对 Tokio 的倍数 | `fac7c6e6` 记录 INFO | 1 vCPU 测试机上 `--local-breakdown` 的完整 `#[dispatch]` 在 `fac7c6e6` 为 Tokio 直接执行的 0.432 倍（`c0474457` 0.410，postcard 时期的 `d12a3841` 0.534、`ca70bcb7` 0.540、`e3868034` 0.528），`u64` 参数的 dispatch 为 0.993 倍（`c0474457` 0.874，`d12a3841` 0.917）；CBOR 载荷编解码往返每次调用 2.748us（`c0474457` 2.819us，`af3c9fb0` 的解码复用 scratch 之后低 2.5%），结构体参数 3.237us，`d12a3841` 的 postcard 往返为 -0.067us，见 [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#dispatch)。本机多核上 postcard 时期为 0.78 至 0.82 倍，CBOR 下的 `0c223554` 为 0.619 倍、载荷编解码 0.678us（[校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md#dispatch-本机拆分)，只跑了一次，与 postcard 时期没有同机配对，只说明量级）。相对 `cb9cede9` 的轻量 dispatch 回退另登记在 [已知问题](KNOWN-ISSUES.md) 的 `dispatch-1vcpu-regression` |
| Fabric 加密后 1 vCPU 上 Fabric / 裸 TCP 的往返比例 | `e3868034` 记录 INFO | 1 vCPU 测试机上 16KiB 窗口 32 为 0.364（加密前的 `cb9cede9` 为 0.708），本机多核为 0.62 至 0.64；加密与收发在 1 vCPU 上共用一个核，见 [记录](verification/2026-10-07-aws-e386.md#容量与对照) 与 [已知问题](KNOWN-ISSUES.md) 的 `fabric-noise-large-payload` |
| perf-smoke 放宽判定后的拦截能力（S16 预算或任一面过载恢复首次 FAIL 时只复跑出问题的面一次、`kxed-gates` 数值门槛 3 次多数通过） | 判定逻辑：[第 35 轮记录](verification/2026-10-10-46e22bdb-r35-perf-s9-s10-anchor.md) PASS；真实运行：UNKNOWN | 判定拆成只读测量输出的 `judge.rs`，`judge_tests.rs` 把 S16 86.6µs 一级的预算超限、S5 恢复吞吐低于容量 80%、F2 cancel 低于 1,000/s 三种稳定回退注入样本，三种都判 FAIL，前两种留下 `INFO rerun` 行，见 [perf-smoke 拦截能力的反例](#perf-smoke-拦截能力的反例)。这只证明判定逻辑；在真实运行上注入回退各跑一次的反例没有运行。解除条件：按该小节在当前 HEAD 的独立 worktree 里注入三种回退，各跑一次 `cargo xtask perf-smoke`，三次都判 FAIL 后真实运行记 PASS |
| perf-smoke 比值上限与 S16 预算的校准依据 | `0c223554` 记录 PASS | 工作区干净的 `0c223554` 上连续 3 次 `cargo xtask perf-smoke` 全部 PASS（第 2 次的 3 轮 `kxed-gates` 有 1 轮 `FAIL_RATE`，多数通过）。第 3.10 节的比值上限按这 3 次与 `87ebe624` 的同机交替重定：B2、S2-16K、S4-plain、S5 收紧，B3、F1d、S3、S10、S15 放宽，其余保持；S9 之后在 `929b16fe` 放宽到 2.681（`87ebe624` 3 次的最大值 1.787 乘 1.5），[第 35 轮锚点对照](verification/2026-10-10-46e22bdb-r35-perf-s9-s10-anchor.md)里工作区比 `0c223554` 的 B0 归一比值慢 3.7%、吞吐低 2.0%，都在 5% 以内，同一工作区的 perf-smoke 在 2.681 上 PASS；S16 每操作 CPU 3 次为 62.99、69.27、66.28µs，在 72.6µs 之内，预算不变。`0c223554` 是第 3.10 节重定规则的锚点，见 [校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md)，上一轮锚点 `87ebe624` 见 [校准记录](verification/2026-10-09-87ebe624-perf-smoke-calibration.md)。S16 预算拦不住 `4a0a9df6` 的 71.1µs 一级，理由见第 3.9 节。S9 与 S13 按同一次运行的 B0 归一，拦截灵敏度随 B0 漂移：B0 偏高时吞吐降到原来约 58% 至 67% 以下判 FAIL，按 `0c223554` 与之后的实测中位数要降到约 36% 至 44% 以下，见第 3.10 节这两项 |
| 结构重构后业务载荷编码改为 CBOR | 本机 `0c223554` 记录，成本已接受 | `2ccdc131`（Task）、`977d90d9`（Event，dispatch 共用同一载荷编码）与 `02bf09fa`（Resident）把业务载荷从 postcard 改为 CBOR。[`0c223554` 校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md#锚点对照)在校准画像主机上把 `0c223554` 与 `87ebe624` 交替各跑 6 次同口径的 `kxed-gates --single-process` 与 `kxed-surfaces`，同轮比值中位数 HEAD / `87ebe624` 为：F1 0.894、F1d 0.984、S10 1.036、S15 1.101；公共路径对照 S3 0.994、S25 1.066。S9、S13 按 B0 归一，HEAD 一侧 B0 偏低，改看吞吐：S9 0.927、S13 0.896，同轮不受 CBOR 影响的 S3 吞吐为 0.888，看不出比负载差异更慢。只有 S15（dispatch）高出 5%，归属、接受理由、AWS 1 vCPU 上的实测与未测的部分见表后的说明 |
| S10 经 Emit builder 的发布路径 | 本机第 35 轮记录，变慢 6.5%，归属 Emit builder | `48868307` 把 Event 发布统一为 `ctx.emit`，S10 的被测路径从同步 `emit` 改为 `.await` 一个 Emit builder：每次发布多一次 `Box::pin` 与一次 durable 订阅者查表。[第 35 轮锚点对照](verification/2026-10-10-46e22bdb-r35-perf-s9-s10-anchor.md)在校准画像主机上把工作区与 `0c223554` 交替各跑 6 轮，S10 对照 / kxed 比值中位数 1.2549 对 1.1779，高 6.5%，kxed S10 吞吐中位数为锚点的 0.920 倍；工作区 6 轮中有 2 轮与主机负载升高同时出现，去掉这 2 轮比值高 3.3%。按第 3.10 节的重定规则在本行登记，归属 Emit builder；1.2549 与同一工作区 perf-smoke 的 1.2380 都在上限 1.846 之内，上限不变 |
| 命令进程判定与 WebSocket 身份复查之后的调用路径 | `518e3ffb` 上 perf-smoke PASS，归属 UNKNOWN；`2ec097eb` 之后 UNKNOWN | `94bfab76`、`5728638a`、`204fda5e` 给 `push`、`broadcast`、Resident 调用、`#[dispatch]` 与 `ctx.emit` 加了命令进程判定，`46738a3e` 给 WebSocket 身份检查加了间隔判断。`2ec097eb` 又改了 `ctx.emit` 的发布路径（`crates/kxed/src/assembly/durable_event/publication.rs`）、`broadcast` 改为返回 future（`crates/kxed/src/context/delivery.rs`），并新增路由级 `require_role`、`require_permission` layer（`crates/core/src/access/layer.rs`，每个受保护请求多一次 `Box::pin` 与一次授权读取），`0b7150fe` 改了 session 读写路径（见表后的说明）。第 49 轮又给每个公网 HTTP 请求加了 `c62bb314` 的 `CookieLayer` 与 `071d8120` 的维护 stage，见表后 S4 候选。第 51 轮的 `ClientIp` 层见 S4 候选，第 52、53 轮的热路径改动见表后。这些提交之后没有运行 perf-smoke，下一次收尾运行 perf-smoke 时一起解除。干净的 `518e3ffb` 上 perf-smoke PASS，17 项比值与 S16 预算都在上限内，见 [记录](verification/2026-10-12-518e3ffb-perf-smoke.md)；这只证明没有超过第 3.10 节放过 30% 至 50% 变化的上限。同一次运行的 S9、S10 比值与 S16 每操作 CPU 比 `6be24bc7` 那次高约两成，只运行了一次，主机负载更高，没有锚点交替，升高来自这四个提交还是来自负载不能区分。数字与解除条件见表后的说明 |
| 1 vCPU 容器冒烟（`perf-smoke --one-vcpu`）的比值上限 | UNKNOWN | [`82389240` 首批 3 次](verification/2026-10-09-82389240-perf-1vcpu-container.md)在工作区上跑完全部测量，比值都打出 `INFO`；`kxed-gates --single-process` 按多核主机定的绝对速率门槛在 1 vCPU 里 3 轮中有 2 轮不过（延时 Task admit 与 cancel 低于 1,000/s，一轮 F3 低于 200/s）。`--one-vcpu` 下 `kxed-gates` 的 `FAIL_RATE` 记 `INFO`，`FAIL_CONTRACT` 照常判 FAIL；`ONE_VCPU_CEILINGS` 为空时结论是 `PERF_SMOKE UNKNOWN`。在上限填入之前，只在 AWS 1 vCPU 上出现的回退仍只能靠 AWS 复测发现，`dispatch-1vcpu-regression` 与 `http-1vcpu-fixed-cost` 这一级本机多核冒烟拦不住。解除条件：在干净 HEAD 上按第 3.10 节连续 3 次运行 `KXED_BENCH_DOCKER_IMAGE=<镜像> cargo xtask perf-smoke --one-vcpu`，按中位数乘 1.25 填入上限，校准记录写明输出里 `machine profile` 一行的容器画像与宿主机型 |
| Resident 多进程 crash、SIGSTOP 与 R10 网络分区（docker 放置） | `d12a3841` 记录 PASS | [`d12a3841` Linux reliability](verification/2026-10-08-d12a3841-linux-reliability.md) 在 OrbStack Linux 特权容器里跑了 `resident-orchestrator` 3 次，R0-R11 全部 PASS，R10 五种分区与 R11 都没有 `partition=SKIP`；该 revision 含 `1b2a8ae1` 之后的 Resident 本机调用改动与 `ResidentCallError::Activate` 的分类修改。多机 ssh 放置的 R10 与 R11 见下面「R10 与 R11 多机网络分区」一行 |
| 本机完整 release 门禁：第 3.1 至 3.7 节、性能面、S20、S22 与全量 `kxed-saturate all` | 最近完整记录 [2026-10-04 `43b2dbe8`](verification/2026-10-04-43b2dbe8-local.md) | 之后的 `6050e0b5` 与 `29290e3b` 只跑了定向子集。`cargo xtask verify-all` 的 `bench` 阶段在约 20 分钟内刷新其中最有代表性的一组：完整 `kxed-gates`（第 3.1 至 3.3 节）、N=10 `kxed-fabric-orchestrator`（第 3.4 节）、N=1 的 S4、S6、S8、S9、S11、S13、S17、S19、S20、S24 与 3 次 `kxed-saturate L17 L49-search`，结果写进该 revision 的 verify-all 记录；第 3.5 至 3.7 节、需要测试服务的面（S12、S12b、S18、S23）、S22 与其余饱和边界不在其中。本机放置下 `kxed-surfaces` 打印 `SURFACES THRESHOLDS UNKNOWN` 时，记录把这一步拆成两行：`kxed-surfaces N=1` 的 PASS 只覆盖正确性、过载恢复与预算，`kxed-surfaces N=1 floors` 记 UNKNOWN，verify-all 因此以非零退出。全量的解除条件是按 bench-gate skill 在本机跑 `kxed-gates`、N=10 `kxed-fabric-orchestrator`、`kxed-saturate all` 与 `kxed-surfaces all`，并写一份以该 revision 命名的记录 |
| L17 与 L49-search 的内存稳定性 | PASS | 四分位判据与新驱动口径（第 2.1 节）下，[2026-10-08 `ca70bcb7` verify-all](verification/2026-10-08-ca70bcb7-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) 的 3 次运行都 PASS；Linux RSS 下 [AWS `e3868034`](verification/2026-10-07-aws-e386.md#有界资源超限) 两者各 1 次 PASS。旧的前后半窗判据下 `43b2dbe8` 的两次间歇 FAIL 不再复现。60s 窗口的判据有检出下限（第 2.1 节），这一行只证明窗口内没有每秒 0.5 MiB 以上的增长，更慢的泄漏见下面 S21 一行 |
| S21 两小时混合负载 soak（长时间的内存、描述符与 p99 漂移） | `cb9cede9` 记录 PASS，之后 UNKNOWN | 最近一次运行是 [2026-10-02 `cb9cede9`](verification/2026-10-02-aws-cb9c.md#s21-混合负载-soak)，之后的 Fabric 加密、MySQL group commit、session、auth、authz 中间件改写与 HTTP 公共路径重写都没有 soak 证据，`e3868034`、`ca70bcb7`、`5acc4b23`、`d12a3841` 与 `c0474457` 的 AWS 记录都不含 S21。S21 按 2 小时内 10% 的 RSS 增长判定（第 3.9 节），是唯一能发现慢泄漏的门禁。解除条件：下一次 AWS 参考环境复测附带运行 `KXED_BENCH_SURFACES_SOAK_HOSTS=10 run.sh multi <label> surfaces soak`（约 2 小时），结果写进该次以 revision 命名的记录 |
| L14 的 Linux RSS | `e3868034` 记录 PASS | AWS 控制机上 `MALLOC_ARENA_MAX=2` 下四分位内存为 220/220/220/220 MiB，见 [记录](verification/2026-10-07-aws-e386.md#有界资源超限) |
| L26 Resident 活跃实例上限 | `ca70bcb7` 记录 PASS | AWS 控制机上 `MALLOC_ARENA_MAX=2` 下接纳 20,425,499、拒绝 20,425,498，内存四分位中位数 201/203/204/204 MiB，fd 不增长；驱动的调用与应答上限放宽到 64 字节（`35750c4d`）后 16,384 个名额全部激活，见 [记录](verification/2026-10-08-aws-ca70.md#l26) |
| S20 的 Linux RSS | UNKNOWN | S20 只接受本机放置，本机是 macOS；`65070a3a` 的 Linux 记录只证明那个 revision。解除条件：在 Linux 主机上运行 `kxed-surfaces S20` |
| R10 与 R11 多机网络分区 | `e3868034` 记录 PASS | 3 台物理测试机、`KXED_BENCH_SSH_NETFILTER=1` 下连续 3 次 `RESIDENT PASS`，R10 五种分区与 R11 不可传递分区 3/3 通过，见 [记录](verification/2026-10-07-aws-e386.md#resident-r0-r11-与多机网络分区c7b) |
| 对象存储分段读取的请求数与首字节（`ObjectReader`、`download`、`inline`） | INFO，设计取舍，没有基准测量 | 剩余不超过一段上限（8 MiB）时一次 GET 读完：8 MiB 以内的对象只有 1 次请求，首字节要等这一段读完。更大的对象首段 256 KiB、逐段翻倍到 8 MiB，20 MiB 为 7 次、1 GiB 为 133 次 GET；读缓冲额度够时每交出一段就预取下一段，存储往返与写出重叠，单个响应驻留至多两段，内存见第 2.1 节。取舍是中小对象按请求数与完成时间优先（跨区 S3 每次往返 30 至 80ms，GET 按次计费），大对象按首字节优先。性能面不覆盖对象存储，首字节与完成时间没有测量 |
| SQL Task 多进程扩容（第 3.6 节） | `e3868034` 记录 PASS | PostgreSQL、MySQL、Redis、Valkey 每个 N>1 都高于 N=1；MySQL MapReduce 的 N=4 与 N=10 为 `cb9cede9` 的 0.70 与 0.74 倍，见 [已知问题](KNOWN-ISSUES.md) 的 `task-mysql-group-commit-throughput` 与 [记录](verification/2026-10-07-aws-e386.md#共享数据源的-task) |

「第 3.1 至 3.9 节的 ssh 放置门槛」一行的说明：

- `fac7c6e6` 复测 S4、S9、S13、S15、S16 与 `dispatch --local-breakdown`：S13 回到 N=1 下限之上，S4、S9、S16 未达到，五个面的 N=10 倍率全部达到。
- `c0474457` 复测单实例 B/F、HTTP 对照、dispatch 与不需要外部数据库的 16 个性能面（S1-S11、S13、S15-S17、S19），S5-S8、S17、S19 的 N=1 下限与其余面的 N=10 倍率以它为准；再上一次 [`d12a3841`](verification/2026-10-08-aws-d12a.md) 只有 S16 未达到。

- S24 的数据在进程内，不需要外部数据库；它没有 AWS N=1 下限，AWS 上只判回执字节（第 3.9 节），所以不在 `d12a3841` 与 `c0474457` 的复测范围内。
- 相对 `cb9cede9` 仍低的单实例指标见上表「相对 `cb9cede9` 的单实例回退」一行与 [已知问题](KNOWN-ISSUES.md) 的 `dispatch-1vcpu-regression`、`http-1vcpu-fixed-cost`。
- 第 3.3、3.4、3.9 节与 [ANALYSIS](../benchmark/ANALYSIS.md) 里的倍率和 N=1 实测只代表所标 revision，不能当作当前 HEAD 的容量用于规划；本机回环测不出扩容倍率（第 3.3 节）。

「结构重构后业务载荷编码改为 CBOR」一行的说明：

- S15 高出的 5% 按第 3.10 节的重定规则登记在该行，归属 CBOR。同一次 `kxed-dispatch-orchestrator --local-breakdown` 的 `payload_codec` 为每次调用 0.678us，完整 `#[dispatch]` 为同轮 Tokio 直接执行的 0.619 倍，只跑了一次，与 postcard 时期（0.09 至 0.12us、0.78 至 0.82 倍）没有同机配对，只说明方向与量级，见 [ANALYSIS](../benchmark/ANALYSIS.md)。这一成本按体验优先接受，不追优化，锚点因此改为 `0c223554`。
- AWS 1 vCPU 上 [`c0474457` 定向复测](verification/2026-10-12-aws-c0474457.md#s15-与-s10) 的 S15 N=1 为 postcard 时期 `d12a3841` 的 0.603 倍，S10 为 0.866 倍，S13 为 0.897 倍，F1 为 0.972 倍，dispatch 拆分的载荷编解码每次调用 2.819us；`af3c9fb0` 之后的 [`fac7c6e6` 定向复测](verification/2026-10-12-fac7c6e6-aws-targeted.md#性能面) 中 S15 为 `d12a3841` 的 0.640 倍，S13 为 0.935 倍，载荷编解码 2.748us。这些 revision 之间还有命令进程判定等改动，没有同机 A/B，CBOR 在其中的份额 UNKNOWN。上一条的接受依据是本机多核 S15 高 10%，不包含 1 vCPU 上的这一量级。
- 基准自己的二进制载荷字段（E 系列的 `Probe`、S6 的 `S6Publish`、S9 的 `SurfacePush`，saturate 的 Task 载荷 `Work` 与 `Held`）用 `Bytes`，在 CBOR 里按字节串 1:1 编码；与 CBOR 之前的运行比较时要注明载荷类型的差别。
- S6、S11、S12、S12b、第 3.6 节与第 3.7 节 E 系列不在本机对照里。AWS 上 `c0474457` 测了 S6（`d12a3841` 的 0.955 倍）与 S11（1.002 倍），S12、S12b、第 3.6 节与第 3.7 节 E 系列的 CBOR 成本仍未测，见 [已知问题](KNOWN-ISSUES.md#缺少运行记录的验证项) 的「结构重构之后的性能」一行。

「命令进程判定与 WebSocket 身份复查之后的调用路径」一行的说明：

- session 摘要：`0b7150fe` 让 session store 与认证记录只存 session id 的摘要，`SessionKey::of`（`plugins/session/src/key.rs`）在每次 session 读写时多一次 id 字符串化与一次 SHA-256，落在 S4 鉴权链的每请求路径上；`518e3ffb` 之后改到每请求路径的其余提交只改了报错文案与命令。
- 第 52 轮的热路径：`c8e83c69` 给每个 Task 信封加提交方 `request_id`（至多 128 字节，信封格式升到 5，`capabilities/task/src/durable/envelope/mod.rs`），落在 F1 与 F3 的提交与领取路径上；`10536025` 让 WebSocket 准入改读 `ClientIp`（`crates/kxed/src/protocol/ws/runtime.rs`）；`2cdfb3c2` 给每个出站回包加一次字节预算 acquire（`plugins/http-client/src/client/response.rs`）。
- 第 53 轮的热路径：`20650fea` 让进程出站预算的每个许可在释放时唤醒等预算的发送方（`crates/kxed/src/outbound/budget.rs` 的 `ProcessPermit`），落在 S9、S10、S15、S16 的出站帧写出路径上；第 54 轮改为只在有等待者时调用 `Notify::notify_one`，没有等待者时每帧多一次原子读。
- 数字：相对 [`6be24bc7` 记录](verification/2026-10-11-6be24bc7-perf-s4-plain-and-smoke.md)，`518e3ffb` 的 S9 从 1.6992 升到 2.0457（高 20.4%），S10 从 1.2055 升到 1.4597（高 21.1%），S16 每操作 CPU 从 57.40µs 升到 66.87µs（高 16.5%，预算 72.6µs）。运行前 1 分钟 load average 是 6.25 对 5.13。
- 不能归给负载的信号：同一次运行里 S13 从 0.3348 降到 0.3190，S15 从 3.2195 降到 3.1409。S9 与 S13 按同一次运行的 B0 归一而方向相反，S9 的升高不能只用 B0 漂移解释；升高的三项是这四个提交改到的路径。
- 不能归给代码的信号：S16 的 66.87µs 落在锚点 `0c223554` 校准 3 次的 62.99 至 69.27µs 之内，S9、S10 低于第 3.10 节登记的单次样本最大值 2.3673 与 1.5966。
- 解除条件：在校准画像主机的干净 HEAD 上按 [S9 与 S10 的锚点对照](#s9-与-s10-的锚点对照) 把 HEAD 与 `0c223554` 交替 6 轮；S16 另在运行前 1 分钟 load average 不高于 5.13 时，用同一组环境变量在两个检出上各运行 3 次 `kxed-surfaces S16`，取每操作 CPU 中位数。
- 判定：S9 的 B0 归一比值与吞吐、S16 每操作 CPU 都显示 HEAD 比锚点慢不超过 5%，且 S10 比值中位数不高于「S10 经 Emit builder 的发布路径」一行登记的 1.2549 的 1.05 倍时，删除上表这一行与 [已知问题](KNOWN-ISSUES.md#缺少运行记录的验证项) 里的名称；超过的项在这一行登记实测值与归属，上限按第 3.10 节的重定规则处理。

已知的性能回退与负载下的放宽用例见 [已知问题](KNOWN-ISSUES.md)：`fabric-noise-large-payload`（Fabric 加密后的大载荷成本）、`task-mysql-group-commit-throughput`（MySQL group commit 的 N=1 吞吐与 MapReduce 扩容）、`livecell-s16-residual-cost`（S16 相对 `bcbec996` 剩余的每操作指令）、`dispatch-1vcpu-regression` 与 `http-1vcpu-fixed-cost`（AWS 参考环境 1 vCPU 上轻量 dispatch 与单实例 HTTP 相对 `cb9cede9` 的下降），以及 `clock-sensitive-tests-under-load`（本机满载时真实时钟用例的放宽期限）。每个性能状态只在一处写数字：有门槛的项（如 S4、S16 下限）的最近实测只记在本节（上表或表后对应的小节），已知问题与第 3.9 节链接到对应行；只登记在已知问题里的回退（轻量 dispatch、单实例 HTTP）数字记在已知问题，上表只链接。上表的 UNKNOWN 由已知问题「缺少运行记录的验证项」里的一行按名称指回这里。

上表依赖 AWS 参考环境的项目在新 revision 上取得证据的条件是在该环境分发 binary（`push-bin` 结束时清页缓存，第 3.8 节）后跑 batch、surfaces、saturate、S21 soak、3 次 `kxed-resident-orchestrator`（带 `KXED_BENCH_SSH_NETFILTER=1`）与 `kxed-dispatch-orchestrator --local-breakdown`，并写一份以该 revision 命名的记录。本机能判定的性能回退由第 3.10 节的 perf-smoke 覆盖，它只比较同一轮里的比值，不代替上表的绝对数字。

#### S4 下限的证据与复测

现状：

- AWS 下限：参考环境 ssh 放置 3 次 N=1 中位数在 `fac7c6e6` 为 28,455/s（三轮 26,135、28,455、29,242），低于 32,000/s 下限 11.1%，见 [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s4)。上一次 `c0474457` 的 28,120/s 在同一轮稍后复跑仍低于下限，排除了单次波动；同轮无鉴权的 S3 与 `--http-control` kxed 单实例与 `d12a3841` 相差不超过 3.3%，走授权层的 S4 `jwt` 为 0.845 倍，下降集中在鉴权链，见 [记录](verification/2026-10-12-aws-c0474457.md#s4)。最近一次达到下限的是 `d12a3841` 的 32,424/s，见 [记录](verification/2026-10-08-aws-d12a.md#s4)；同一 binary 相邻几分钟可相差约 10%，更早的 FAIL 与修复见 [ANALYSIS](../benchmark/ANALYSIS.md#相对-cb9cede9-的-1-vcpu-单实例回退)。这些运行都以第 3.8 节的「分发后清一次页缓存」为测量前提。
- S4-plain 本机归属 UNKNOWN：在校准画像主机上与锚点 `ce0ccf10` 交替过两次，都不足以归属。[第 36 轮记录](verification/2026-10-11-19f8319d-r36-perf-s4-plain-anchor.md)在未提交工作区上各跑 3 次 `kxed-surfaces S3 S4`，S4-plain 中位数 1.1471 比锚点 1.1313 高 1.4%，升幅来自 `plain` 一侧更快，但不满足工作区干净的前提；干净的 `6be24bc7` 上各跑 3 次，S4-plain 中位数高 4.9%，同一 revision 3 次之间的离散（7.1% 与 15.2%）大于这个差，同一 revision 的 perf-smoke PASS，S4-plain 为 1.1410，上限 1.588，见 [记录](verification/2026-10-11-6be24bc7-perf-s4-plain-and-smoke.md)。更早工作区干净的 `87ebe624` 上 3 次 perf-smoke 的比值中位数 S3 1.0540、S25 1.0832、S4-plain 1.1454，都在第 3.10 节的上限内，见 [校准记录](verification/2026-10-09-87ebe624-perf-smoke-calibration.md#比值)。本机测不到 Graviton3 的前端停顿。

候选：

- `d12a3841` 之后给每个请求和响应加了工作的 `f44105c8`（提交说明见 `3f9ce0ca`）、`c558e69b` 与 `7bda5753`：长响应并发闸门、请求体字节计量、Content-Type 前缀比较与写期限，见 [ANALYSIS](../benchmark/ANALYSIS.md#相对-cb9cede9-的-1-vcpu-单实例回退)。
- 改了鉴权链的 `7caeea58`（`GuardAccess` 改为 async fn 并装箱）、`d0154515`（`require_identity` 改为 async）、`1310bad4`（`AuthStore` 经 `SharedAuthStore` 装箱）、`43ca3c63`（`SessionBackend` 装箱）与 `8a4f4b66`（token 身份的 `grants` 只读一次认证记录）。
- 第 49 轮给每个公网 HTTP 请求加的两层，都落在 S3、S4 的公共 HTTP 路径上：`c62bb314` 的 `CookieLayer`（`crates/kxed/src/protocol/http/admission.rs` 对全部请求挂载，每个请求分配一个 `Arc<Mutex<CookieJar>>` 并解析全部 Cookie 头，handler 不用 `Cookies` 时也执行）；`071d8120` 的维护 stage（`crates/kxed/src/protocol/http/maintenance/mod.rs`，有 `TaskService` 就以 `from_fn_with_state` 安装，每个请求 clone 一次状态接收端并 await 一次）。
- `467eea2d` 的 `ClientIp` 层：安装 `SecurityPlugin` 时 `plugins/security/src/layer.rs` 对全部请求挂一层 `from_fn`，每个请求 clone 一次 `Arc` 并装箱一次 future；`trusted_proxy.policy = "forwarded_headers"` 时它解析一次可信转发头（合计至多 2048 bytes），对至多 64 个 CIDR 线性匹配，限流 key（`plugins/security/src/rate.rs`）读这层写入的扩展，不再解析第二遍。`benchmark/src/launch/mod.rs` 的裸 kxed 对照组不注册 `SecurityPlugin`，S3、S4 与 perf-smoke 因此测不到这一层的成本，记 UNKNOWN。

解除条件：

- S4-plain 的本机归属：按下面的命令在已提交的干净工作区上复测。
- AWS 下限：在一台 c7gd.medium 上用 `benchmark/aws/run.sh` 同机交替运行 `d12a3841` 与 HEAD 的 `multi <label> surfaces S3 S4` 各 3 次，在上述候选中定位来源；修复后按上面「上表依赖 AWS 参考环境」一段的流程复测 S4 N=1 并达到下限。

鉴权链或 HTTP 公共路径再改动、S4-plain 又升高时，也按下面的命令复测本机归属。S4-plain 的同机交替在第 3.10 节的校准画像主机上、工作区干净时运行，锚点是 `ce0ccf10`，两个检出各用自己的默认 `target/` 构建：

```bash
git worktree add .claude/worktrees/perf-s4-anchor ce0ccf10
cargo build --locked --release -p kxed-bench --bin kxed-surfaces   # 主检出与 worktree 各运行一次
```

每轮在两个检出目录里依次运行该检出的 binary，与 perf-smoke 同一口径；奇数轮先跑 HEAD，偶数轮先跑锚点，两侧各 3 次：

```bash
KXED_BENCH_SURFACES_N=1 KXED_BENCH_SURFACES_SECS=2 KXED_BENCH_SURFACES_REPS=3 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S3 S4
```

S4-plain 取每轮 `SURFACE_SUMMARY` 中 S4 `plain` 一行的 `ratio_vs_kxed`，S3 取 axum 对照一行的 `ratio_vs_kxed`。HEAD 的 S4-plain 中位数比锚点高 5% 以内时记为测量波动；高过 5% 时看同轮 S3：S3 同步升高归属公共 HTTP 路径，否则归属鉴权链。结果写进以 revision 命名的记录并登记 [验收记录索引](verification/README.md)，再按第 3.10 节的重定规则处理上限，用完删除 worktree。

#### S16 下限的证据与复测

现状：

- AWS 参考环境 ssh 放置 3 次 N=1 中位数在 `fac7c6e6` 为 18,981/s，三轮都低于 21,000/s 下限，低 9.6%，见 [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s16)。上一次 `c0474457` 为 20,313/s，同轮复跑 21,264/s，见 [记录](verification/2026-10-12-aws-c0474457.md#复跑)；`d12a3841` 为 20,603/s，与修复前 `cb9cede9` 的 18,448/s 接近，更早的数字见 [`5acc4b23` 记录](verification/2026-10-08-aws-5acc.md#s16)。c7gd.medium 本机放置与 ssh 放置一致，见 [profile 记录](verification/2026-10-08-aws-s4-s16-profile.md#s16)。
- engine 请求侧与响应侧的重复校验、重复计长与去重环克隆已去掉，两层命令期限已合并为一个截止时刻，改后 `c0474457` 的 AWS 实测没有回升（`d12a3841` 的 0.986 倍，每操作 CPU 49.2us 对 48.5us）。本机每操作成本见 [已知问题](KNOWN-ISSUES.md) 的 `livecell-s16-residual-cost`。

候选：`fac7c6e6` 相对 `c0474457` 的两个新提交不在 S16 路径上，剩余部分是每事件代码量带来的前端停顿，还有一段归属 UNKNOWN，没有全部归到已接受的功能补齐，见 [ANALYSIS](../benchmark/ANALYSIS.md#s16-livecell-事件往返的回退)。

解除条件：定位剩余部分并回到 21,000/s 之上，或在 ANALYSIS 写明剩余部分属于已接受的功能补齐后，按同一 ANALYSIS 小节的流程重定下限；在此之前下限保持 21,000/s。

#### S9 下限的证据与复测

现状：AWS 参考环境 ssh 放置 3 次 N=1 中位数在 `fac7c6e6` 为 43,406/s（三轮 43,345、43,406、45,647），低于 49,000/s 下限 11.4%，是 `d12a3841` 49,474/s 的 0.877 倍。`fac7c6e6` 把驱动的每次 CBOR 解码（`57564e37` 起计入吞吐）改为按前缀比较字节，与 `d12a3841` 的驱动口径一致，见 [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s9)。`c0474457` 上同轮单实例 B0 与 S1 为 `d12a3841` 的 0.999 与 1.003 倍，主机没有变慢，见 [记录](verification/2026-10-12-aws-c0474457.md#s9)。

候选：S9 走业务 TCP，不经过身份复查，服务端 handler 不做载荷解码，被测路径上的候选是服务端 Event 编码改为 CBOR 的 `977d90d9`；没有同机 A/B，归属 UNKNOWN。

解除条件：在一台 c7gd.medium 上用 `benchmark/aws/run.sh` 同机交替运行 `d12a3841` 与 HEAD 的 `multi <label> surfaces S9` 各 3 次，定位来源；修复后回到下限之上，或在 ANALYSIS 写明来源属于已接受的功能补齐后按第 3.9 节重定下限。

#### 相对 cb9cede9 的单实例回退

`c0474457` 上 10 台 `kxed-gates --single-process` 的均值中 F1d 为 `cb9cede9` 的 0.840 倍、F3 为 0.860 倍（[记录](verification/2026-10-12-aws-c0474457.md#单实例-10-台)），ssh 放置 N=1 的 S9 为 0.720 倍、S10 为 0.746 倍、S15 为 0.496 倍（[记录](verification/2026-10-12-aws-c0474457.md#性能面)）；`fac7c6e6` 上 S9 为 0.753 倍、S15 为 0.527 倍（[记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#性能面)），F1d、F3、S10 没有复测。F1d 与 F3 与 `d12a3841`（0.840 与 0.868 倍）持平；S9、S10、S15 在 `d12a3841` 为 0.858、0.861、0.823 倍，之后又下降，S9 落到下限之下，见上表「S9 下限」一行，S10 与 S15 的候选见上表 CBOR 一行。没有同机 A/B，下降来自代码还是来自 `cb9cede9` 与之后各次记录的环境差异（含第 3.8 节的页缓存前提）不能区分，归属 UNKNOWN；perf-smoke 的 F1d 与 S9、S10、S15 比值上限放过 30% 至 50% 以内的变化（第 3.10 节），拦不住这一级。

解除条件：在一台 c7gd.medium 上用 `benchmark/aws/run.sh` 同机交替运行 `cb9cede9` 与 HEAD，F1d、F3 用 `single one` 各 3 次，S9、S10、S15 用 `KXED_BENCH_SURFACES_N=1` 的 `multi <label> surfaces S9 S10 S15` 各 3 次；HEAD 不低于 `cb9cede9` 的 0.95 倍则删除上表这一行，仍低时二分定位，或在 ANALYSIS 写明来源属于已接受的功能补齐并保留比值。

#### S9 与 S10 的锚点对照

S9 上限 2.681 与 S10 经 Emit builder 的发布路径按同一做法对照锚点，最近一次结果见上表「S10 经 Emit builder 的发布路径」一行。在第 3.10 节的校准画像主机上、工作区干净或只含待提交改动时（后者在记录里写明实测的树与记录所命名提交的差异），把锚点 `0c223554` 检出到独立 worktree，两个检出各用自己的默认 `target/` 构建：

```bash
git worktree add .claude/worktrees/perf-anchor 0c223554
cargo build --locked --release -p kxed-bench --bin kxed-gates --bin kxed-surfaces   # 主检出与 worktree 各运行一次
```

每轮在两个检出目录里依次运行该检出的 binary，命令与 perf-smoke 同一口径；奇数轮先跑 HEAD，偶数轮先跑锚点，共 6 轮：

```bash
./target/release/kxed-gates --single-process
KXED_BENCH_SURFACES_N=1 KXED_BENCH_SURFACES_SECS=2 KXED_BENCH_SURFACES_REPS=3 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S9 S10
```

- S10：取每轮 `SURFACE_SUMMARY` 中 S10 对照（`tokio`）一行的 `ratio_vs_kxed`，HEAD 的 6 轮中位数比锚点高 5% 以内时删除上表那一行；高出 5% 以上时那一行改写为实测比值并归属 Emit builder，上限按第 3.10 节的重定规则处理。
- S9：按同一轮 `kxed-gates` 的 `B0 host_round_trip` 除以 S9 kxed 一行的 `median_ops_per_second` 归一。单次 B0 受主机负载影响大，同时比较两侧 S9 kxed 吞吐的 6 轮中位数；B0 归一比值与吞吐都显示 HEAD 比锚点慢不超过 5% 时保留 2.681，再在 HEAD 上运行一次 `cargo xtask perf-smoke`，`PERF_SMOKE PASS` 后删除上表那一行；慢过 5% 时先在上表登记变慢与归属。

结果写进以 revision 命名的记录并登记 [验收记录索引](verification/README.md)，记录写明每轮的原始比值、吞吐与主机负载，用完删除 worktree。

#### perf-smoke 拦截能力的反例

perf-smoke 的两项放宽是 S16 预算或任一面过载恢复首次 FAIL 时只复跑出问题的面一次，以及 `kxed-gates` 数值门槛 3 次多数通过。复跑放过的是只在单个短窗口出现的失败：预算拦得住两次都超限的回退，过载恢复拦得住恢复吞吐两次都低于容量 80% 的回退，第二次偶然过线的真实回退会判 PASS。每次复跑都在 verify-all 记录的「perf-smoke 明细」里留一行 `INFO rerun <面>`，写明首轮的 `SURFACE_FAIL` 原因（第 3.10 节），最终 PASS 是否来自复跑可以从记录看出。

冒烟的判定只读测量输出，不启动进程（`tools/xtask/src/perf_smoke/judge.rs`），`tools/xtask/src/perf_smoke/judge_tests.rs` 把三种稳定回退注入样本输出，走与真实运行相同的判定：S16 `cpu_us_per_op` 首轮与复跑都是 86.6µs（`03319be9` 一级），S5 撤负载后的恢复吞吐两次都低于容量的 80%，F2 cancel 在 3 次 `kxed-gates` 里都是 988/s。三种都判 FAIL，前两种留下对应的 `INFO rerun` 行，S16 的预算行取自复跑输出；对照样本里首轮超限、复跑回到预算内时判 PASS 并保留 `INFO rerun` 行，3 次中只有 1 次 `FAIL_RATE` 时判 PASS，2 次时判 FAIL。`kxed-surfaces` 对 86.6µs 打出预算 FAIL 由 `benchmark/src/bin/surfaces/budgets.rs` 的单测覆盖。回退区间的旧 binary 不能直接拿来跑：S16 的 `SURFACE_BUDGET` 输出在 `46379d72` 才加入，`03319be9` 的 `kxed-surfaces` 只会因缺行判 FAIL。

要在真实运行上复现时，在当前 HEAD 的独立 worktree 里改测量一侧注入回退，用该 worktree 的 `cargo xtask perf-smoke` 各跑一次，结果写进以 revision 命名的记录：

- S16：在 `benchmark/src/bin/surfaces/sweep/mod.rs` 的 `budget_inputs` 里把 `cpu_us_per_op` 乘 1.4，校准主机上约 62µs 升到 86µs 以上；
- 过载恢复：在 `benchmark/src/bin/surfaces/sweep/overload.rs` 里把读到的恢复完成数乘 0.7；
- F2：在 `benchmark/src/bin/gates/framework/jobs.rs` 的 cancel 循环里每次 `cancel` 前加 1.1ms 的 `std::thread::sleep`，cancel 稳定低于 1,000/s。

## 2. 产品预算

### 2.1 有界资源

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
| HTTP 在途请求体 | `server.http.max_in_flight_body_bytes`，默认 `max(64MiB, max_body_bytes, grpc.max_message_bytes)`；按 1KiB 粒度计已读入字节，持有到请求体与 handler future 释放，超出时 503；流式 gRPC 只受单条消息上限约束，不计入；计数是一个原子量，取用失败即拒绝，不排队 | `crates/kxed/src/protocol/http/body_budget.rs`、`crates/kxed/src/protocol/http/deadline.rs`、`crates/kxed/src/runtime/config/server/http.rs` |
| `FilePart::store` 上传内存 | 单次峰值约 40MiB：`WriteMultipart::wait_for_capacity(4)` 等在途少于 4 片后再放入一片，即至多 4 片在途加 8MiB 缓冲；小于 8MiB 的文件只占文件大小；并发上传总量约为 40MiB × 同时进行的大文件上传数，上界由 HTTP 并发与 `server.http.max_body_bytes` 共同决定 | `plugins/object-store/src/store/transfer.rs`、`plugins/object-store/src/upload/mod.rs` |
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
| Task 存储沿用 SQLite 业务库 | 每个进程对同一个 SQLite 文件至多 `database.max_connections`（默认 20）加 1 条健康探测连接，再加 `tasks.storage.max_connections`（默认 4）条 Task 连接；文件在 WAL 下同一时刻只有一个写者，Task 的 FIFO 写闸只给 Task 自己的写入排队，业务写入与 Task 写入互相等写锁。吞吐与 p99 没有性能面，记 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md#缺少验证证据)；写入密集且不需要 `.within` 时用 `tasks.storage.url` 分到独立文件 | `crates/kxed/src/runtime/config/tasks/storage.rs`、`capabilities/task/src/storage/sql/group/mod.rs`、`capabilities/task/src/storage/sql/driver/sqlite/mod.rs` |
| Task 远端执行 payload | 输入至少 1 byte，上限为 `MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD`；结果至少 64 bytes，上限为 `MAX_REMOTE_ENCODED_BYTES - REPLY_ENVELOPE_OVERHEAD` | `capabilities/task/src/host/routing.rs`、`capabilities/task/src/registry/mod.rs` |
| durable Event 发布 | 每个 `#[on(E, durable)]` 订阅者一条持久 Task、一次存储提交；有 durable 订阅者时的 `ctx.emit(event)`（含 `.key(..)`）按订阅者依次提交，延迟约为订阅者数乘单次提交，前面已接纳、后面失败时返回 `PartiallyAdmitted`；`.within(&txn)` 另加一条提交后派发其余订阅者的记录，全部提交在调用方同一事务里，随该事务一次落盘；事务内的语句数：库身份查询 1 条（只在第一条记录前查一次），加上 N + 1 条记录各自的接纳语句。四个后端每条记录都是 1 条插入，撞上已有 id 或幂等键时才另加删除过期记录、再插入与读回（带幂等键再加 1 条置空）；带 `.key(..)` 时每条另加 1 条同键预读。所以 N 个 durable 订阅者、不带 `.key` 时四个后端都是 1 + (N + 1) 条。语句形状见 [Task 存储的事务内接纳](../capabilities/task/STORAGE.md#事务内接纳)。没有性能面，吞吐与 p99 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md#缺少验证证据) | `crates/kxed/src/assembly/durable_event/emit.rs` |
| 死信重放 | 一次 `TaskService::requeue_dead_letters` 至多一次 `list_dead`、`limit`（≤256，`MAX_DEAD_LETTER_PAGE`）条重放（每条一次 `get` 加一次 `requeue_dead`，各受 `control_timeout` 约束）和超出预算的那一条；第一页（`after` 为 `None`）另加一次存储时钟读取，以及等存储时钟走过这一轮边界的等待，两者各以一个 `control_timeout` 为期限；重放部分的预算是一个 `tasks.control_timeout`，用完停在已处理的位置并返回 `next`，单次调用耗时上界约 4 个 `control_timeout`（第一页约 6 个），远小于 `server.http.handler_timeout` 的默认 30s；返回的 `requeued` 与 `failed` 合计不超过 `limit` 条 | `capabilities/task/src/service/dead/replay.rs` |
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
| Task 放置亲和 key | namespace 与 key 各最多 256 bytes，key 必须非空且是合法 UTF-8 | `capabilities/task/src/identity/affinity.rs` |
| Process blocking pool | 1..=32 worker，global queue 1024 项，满载同步拒绝 | `crates/core/src/plugin/task_group/blocking.rs` |
| Security request | body 最多 1GiB；可信转发 header 合计最多 2048 bytes；rate key bucket 最多 65536 | `plugins/security/src/config/mod.rs`、`plugins/security/src/rate.rs` |
| Session | record 最多 1MiB；memory store 已登录池与匿名池各最多 1000000 条；两池容量之和乘 record 上限的逻辑 payload 最多 256MiB。database 与 Redis 后端不设条数上限：存量约为新建速率 × 存活期 × `session.max_record_bytes`，存活期对已登录 record 是 `session.expiry`，对匿名 record 是它与 `session.anonymous.ttl` 的较早者；Redis 按 key 的 `EXAT` 到期，SQL 过期行没有独立清理任务，每次 create 前至多删 64 条（`EXPIRED_SWEEP_BATCH`），每次 create 因此多一次 DELETE 往返；清理失败计入 `kxed_session_sweep_failure_total` 并写限频 warn，不阻断这次 INSERT，长期没有新建时过期行留在表里 | `plugins/session/src/config/mod.rs`、`plugins/session/src/sql/mod.rs` |
| 普通 WebSocket 上的 `require_identity`、`grants` 与 `require_*` | 每次检查的认证存储读取、validator 与 `GuardAccess` 调用次数按身份类型计，检查频率由应用决定，见 [AUTH 撤销与活动](AUTH.md#撤销与活动)；Livecell 服务端推送、带身份的 SSE 与 `kxed::net::channels()` 的带身份连接对同一连接至多每秒一次，channels 连接空闲时也按这个频率复查，N 条带身份的 channels 连接对认证存储约为每秒 N 次读取。没有性能面，吞吐与 p99 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md#缺少验证证据) | `crates/core/src/access/revalidation.rs`、`plugins/auth/src/guards.rs`、`plugins/auth/src/scope.rs` |
| Auth password | 最多 32 并发；组合 memory 最多 524288KiB；组合 work 最多 4194304KiB-passes | `plugins/auth/src/config.rs` |
| Authorization | 全部 guard 合计 policy 和 grouping 各最多 8192 条，public 与 protected path 合计最多 128 条；启动时每个带 policy 的 guard 编译一份按 principal 与 object 建索引的表和按 domain 分组的 grouping 链接，规模与该 guard 的配置条数成正比；运行期不缓存裁决结果；name 最多 256 bytes，object 与 path 最多 512 bytes，action 最多 32 bytes | `plugins/authz/src/config.rs`、`plugins/authz/src/engine.rs` |
| Local cache | weighted bytes `1..=1GiB`；entry `1..=1048576`；最小 weight 同时执行两种上限 | `plugins/cache/src/config.rs` |
| Redis | URL 最多 8192 bytes；pool 最多 256；总 command buffer 最多 1048576 | `plugins/redis/src/config.rs` |
| SeaORM | URL 最多 8192 bytes；pool 最多 256 connections，每个具名连接各自一个 pool | `plugins/seaorm/src/config/mod.rs` |
| 错误上报队列 | 1024 条，写满时丢弃新事件并计入 `kxed_error_report_drop_total`；reporter 在一条专用线程上逐条串行调用 | `crates/core/src/report/pipeline.rs` |
| handler 内限流（`RateLimiter`） | 进程内后端每进程最多 64 个 quota，每个 quota 最多跟踪 65536 个 key；表满时只拒绝新 key（503 `rate_limit_unavailable`），回收已回满的 key 至多每秒一次全表扫描 | `plugins/security/src/rate_limiter/process.rs`、`plugins/security/src/keyed_counter.rs` |
| 账户表登录计数（`with_accounts()`） | 用同一个 `RateLimiter`，五个 quota：查库之前先占的来源额度按来源一个 key，已存在的用户名按（用户名, 来源）一个 key，账户维度按账户一个 key，不存在的用户名只占来源一个 key，账户满额时的放行按（账户, 来源）一个 key；随机用户名不增加按用户名的 key。进程内后端表满时需要新 key 的登录 503 `rate_limit_unavailable`，不在不计数的情况下放行。每次登录的限流调用：成功 6 次（三维各占一次、原子退回来源一次、清零用户名与账户各一次），已存在用户名的失败 3 次，不存在用户名的失败 2 次，账户满额时再加一次放行检查；Redis 后端上每次调用是一次串行往返 | `plugins/auth/src/accounts/limits.rs` |
| 出站 HTTP 回包 | 每个回包整读进内存，最多 `MAX_RESPONSE_BYTES`（16MiB），超出返回 `HttpClientError::TooLarge`；每进程同时在途至多 `http_client.max_in_flight`（缺省 128，上限 65536）个请求；正在读入的回包字节合计至多 `http_client.max_in_flight_response_bytes`（缺省 256MiB，范围 16MiB..=64GiB），声明长度的回包一次取足、其余逐块取，读完归还，本次尝试期限内等不到预算返回 `Timeout`；读完交给调用方的回包不再计入；每次尝试的期限不超过 `http_client.timeout`（上限 300s）与 handler 或 Task 剩余期限 | `plugins/http-client/src/client/response.rs`、`plugins/http-client/src/config.rs` |
| 模板 autoreload 复查 | 只在 `templates.autoreload = true` 的开发态：专用后台线程每 250ms 复查一次，不在 tokio worker 上，也不占渲染锁，渲染路径只比较两个 64 位指纹；每次复查的成本是一次目录遍历加每个文件一次元数据读取，O(文件数)，与请求数无关；只有长度或修改时间变了的文件，以及上次读取时修改不到 2 秒的文件再读内容，所以按字节计的成本只来自刚改过的文件；渲染持锁，同一时刻只渲染一个模板，start 时写一条 warn。不进性能门禁，生产不开启 | `plugins/templates/src/fingerprint.rs`、`plugins/templates/src/render.rs` |
| 通知 relay | 每轮至多 `notify.batch_size` 行（上限 1000），`notify.max_attempts` 上限 1000，`notify.lease_duration` 上限 1h；一条通道正文最多 16KiB；死信一次重放至多 10000 条 | `plugins/notify/src/config.rs`、`plugins/notify/src/notification.rs`、`plugins/notify/src/store/dead_letter.rs` |
| Livecell `publish` 消息 | 序列化后最多 `MAX_TOPIC_MESSAGE_BYTES`（32KiB），超出时返回错误，不投递 | `plugins/livecell/engine/src/runtime/publish/message.rs` |
| JSON 列表分页 | `per_page` 与 `limit` 最多 100，游标最多 2048 bytes，越界 400 `invalid_page` | `crates/core/src/handler/pagination/mod.rs`、`crates/core/src/handler/pagination/cursor.rs` |
| durable 订阅死信的启动扫描 | 每次启动至多读 16 页死信，读取期限 5s，日志至多列 32 组 | `crates/kxed/src/assembly/durable_event/startup_scan.rs` |
| 维护模式与队列控制 | 每个服务进程每个 `tasks.storage.poll_interval`（缺省 100ms）读一次 Task 共享控制行，同时发布队列控制与维护快照，空闲时也照常读；没有打开 Task 存储、维护状态在业务库 `database.url` 的 `kxed_task_control` 表时，每个服务进程每 1s 读一次业务库并多占 1 条连接；维护 stage 只订阅快照，不读存储 | `capabilities/task/src/service/control/queues.rs`、`capabilities/task/src/service/control/rows.rs`、`crates/kxed/src/protocol/http/maintenance/mod.rs` |
| SQL Task 限速、全局并发、唯一键与批次进度 | 带 `rate` 或 `global_concurrency` 的声明每次领取先做一条无锁候选读，没有候选时不读名额行与计数行，空闲时的读次数与限额数无关；有候选时每个限额至多两条读（名额行按 `<group>#` 前缀、计数行按主键），领到后取名额是内存集合比较，正常只写一行；唯一键行只在终态记录清完积压的 `prune` 轮清理，每轮沿主键至多看 `limit` 行；`TaskHandle::progress()` 每读一次聚合这一批全部 child，成本是 O(已接纳 child 数) 的索引读。没有性能面，吞吐与 p99 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md#缺少验证证据) | `capabilities/task/src/storage/sql/control/limits.rs`、`capabilities/task/src/storage/sql/control/unique.rs`、`capabilities/task/src/storage/sql/graph/read.rs` |

这些预算必须在 admission 前检查，并通过 permit 或等价 ownership 覆盖 queue 中与正在写出的 retained bytes。容量不足返回 bounded error，不能用无界 channel、静默丢弃错误或无界 task spawn 绕过预算。

HTTP 在途请求体预算的满额拒绝与归还由 `crates/kxed/tests/integration/http_body_budget.rs` 在真实进程上证明，带请求体的吞吐由第 3.9 节的 S25 覆盖；满额时的进程内存，以及持久终态记录宽限期下的存储与 Redis 内存峰值，没有运行证据，登记在 [已知问题](KNOWN-ISSUES.md#缺少验证证据)。

配置键与取值范围以 [配置参考](CONFIGURATION.md) 为准，本表只列固定预算与它们的实现来源。表中出现的 `tasks.*` 默认值与 `capabilities/task/src/settings/mod.rs` 的 `TaskSettings::default` 一致。

超限稳定性由 `kxed-saturate` 验证：每条边界在单进程里以超过上限的并发持续施压 60s（`KXED_BENCH_SATURATE_SECS` 可调），每秒采样进程内存与打开的描述符。判定 PASS 需同时满足以下条件：
- 窗口内既有接纳也有有界拒绝，且没有拒绝以外的错误。
- 内存没有持续增长：把每秒样本四等分，取各段中位数 Q1 到 Q4，只有 Q3 > Q2 + max(Q2 的 5%, 8MiB) 且 Q4 > Q3 + 同样余量时才判为持续增长；输出字段是 `mem_quarter_medians=Q1/Q2/Q3/Q4`。只看后两段的连续上升，是为了不把分配器在窗口前段的一次性抬升或单次回落误判成泄漏。这条判据有检出下限：60s 窗口每段 15 个样本，相邻两段中位数相隔约 15s，线性增长要快于每秒约 0.53 MiB（8MiB / 15s）才会判 FAIL，基线 220 MiB 时 5% 余量对应每秒约 0.73 MiB；更慢的泄漏由第 3.9 节 S21 的两小时 soak 发现。
- 后半窗描述符峰值不超过前半窗峰值加 16。
- 撤负载 3s 后描述符回到起点加 16 以内。
- 各驱动声明的 p99 上限成立。
- 恢复探针在 10s 内成功。

驱动开跑前发现本机条件不足以构成有效压力时，结局是 `SAT <id> UNKNOWN setup: <原因>`，进程非零退出，验收记 UNKNOWN 并附原因。L37 开跑前测一满 4096 深 buffer 的并发排空时间，取 3 次中位数乘 2（对应半占空比代理），超过 command timeout 5s 的一半时按这条规则记 UNKNOWN 并附该时间。L13 与 L12 的慢读客户端接收缓冲固定为 64KiB，不随系统默认值变化，macOS 上不再因整机网络内存耗尽而间歇失败。

内存在 Linux 取 `/proc/self/statm` 的 RSS，在 macOS 取 `phys_footprint`（resident size 会计入 malloc 已释放未归还的页）。驱动清单用 `kxed-saturate --list` 查看；不能在单进程里越限的边界（需要多进程排队、或回环上不会阻塞的 UDP 发送）不在清单内。

Linux 上被测进程与部署模板同样设 `MALLOC_ARENA_MAX=2`：AWS 的 `benchmark/aws/env.sh` 为控制机上直接运行的 binary 设置，launcher 为它拉起的每个进程设置。glibc 默认 arena 数下 L14 的 RSS 按 arena 数分台阶上涨，测到的是分配器保留而不是框架预算，原因与对照数据见 [deploy/README.md](../deploy/README.md#内存分配器)。设置该变量后 L14 在 Linux glibc 上的运行见 [`2026-10-04-65070a3a-linux.md`](verification/2026-10-04-65070a3a-linux.md)。

L5 与 L15 的内存随分配器回收周期起伏，周期超过 60s，这两个驱动的窗口至少为 180s。60s 窗口只覆盖第一次上升，分段比较会把回落前的平台判为增长。

需要时驱动把被测上限调小，使 60s 内的压力足以越限。L24 的 Livecell 驱动把 `LivecellLimits` 的 `max_pages` 由默认 4096 改为 512、`max_pages_per_session` 由默认 32 改为 4，其余字段取默认值；被测 App 注册 SecurityPlugin 并设 `security.trusted_proxy.policy = forwarded_headers`（`rate_key_buckets` 调到 65536，`max_body_bytes` 调到 64 MiB），驱动的每个请求在 `X-Forwarded-For` 里换一个 `10.0.0.0/8` 来源，模拟大量浏览器经可信代理到达，首屏准入闸的 `source_requests_per_second` 保持默认 32。L24 只把 page 预算的拒绝（全局满载的 503 与 session 满载的 413）计为有界拒绝，准入闸的 429 与 503 记为错误，驱动随之 FAIL。上面的判据只看越限后的拒绝、内存与描述符、p99 和恢复，不依赖上限的具体数值，因此这一调整不改变门禁判定；产品的固定预算仍以上表为准。

L49-search 的 8 个并发写入循环（`plan.concurrency = 8`）经 16 条连接的池（`CONNECTIONS = 16`）共用一个 SQLite 文件库（WAL），SQLite 只有一个写者，写语句偶尔等满 sqlx 默认的 5s busy_timeout 后得到 `SQLITE_BUSY`（code 5，`database is locked`）。search 把这类暂时性数据库错误与整轮超过租约都归为 `SearchError::Unavailable`，relay 轮次随即交还租约并退还尝试次数（[`plugins/search/src/error.rs`](../plugins/search/src/error.rs)、[`plugins/search/src/sync/relay/mod.rs`](../plugins/search/src/sync/relay/mod.rs)）。驱动把 `Unavailable`、以及业务事务自身语句上 `ErrorCause` 判为暂时性且不是连接故障的错误，计为有界拒绝，与第 3.9 节的连接池获取超时同一口径；其余数据库与引擎错误仍记为错误。恢复探针排空 relay 后要求 `pending` 为 0，证明这些拒绝没有丢掉已提交的变更。判据对拒绝占比没有上限，只在整个窗口没有一次写入被接纳时 FAIL，所以这一项证明 BUSY 与 `Unavailable` 期间不丢变更、内存与 fd 不增长，不证明饱和下的写入吞吐。

持久 Task 的待执行记录、Cron 计划和已提交结果由数据源配额与保留期约束。每进程领取的 Normal 记录数受 `concurrency`、`ready_items` 和 `result_items` 的最小值限制；这些本机容量不限制共享数据库的积压总量。完整边界见 [`Task 存储协议`](../capabilities/task/STORAGE.md)。

### 2.2 生命周期预算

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

F0-F3 只覆盖 Normal Now、Normal After 与 MapReduce 的 release 性能路径。`At` trigger、Map 模式、Cron schedule、result TTL、idempotency、retry、linked cancellation、typed lookup 与 `tasks.execution.enabled`/`tasks.scheduling.enabled` 矩阵等框架合同不在本 binary 内，由 workspace tests 证明，见第 4 节对应行。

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

该门禁测量负载分配到多个执行面后的主机总容量，不把对同一 mailbox 的并发竞争当作扩进程收益，也不承诺线性扩展公式。分机放置下最近的倍率记录是 [`e3868034`](verification/2026-10-07-aws-e386.md)，不随每个版本复测（第 1.1 节），容量规划不能把它当作当前 HEAD 的数字。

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

表中的时限是本机放置的值。docker 与 ssh 放置在首个进程的启动通告等待与 O1、O1c、O4b 重新加入、O6 的上限上各加 5000ms 启动余量（`benchmark/src/launch/mod.rs` 的 `ISOLATED_STARTUP_ALLOWANCE`），用于容器启动、ssh 建连与网络接入，O1、O1c 与 O6 的实际上限因此是 7000ms；O2 至 O5 与 O4b 的 phi 摘除时限不加余量。实际取值写在 `ORCH_CONFIG` 的 `startup_allowance_ms`。

TCP EOF 后 session teardown 只作为 `INFO` 输出，不能替代 O4 的 membership death 证据。`received_delta` 必须来自本次命令前后的新差值，历史累计量不能通过 O2 或 O5。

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
| R8 | 用同一 `fabric.node_id`、`generation + 1` 重启 R4 里被 SIGKILL 的进程 | 30s 内收敛回 3 live 且非 degraded；`kxed_placement_unstable_identity = 0`；HRW 只按 NodeId 打分，该进程重新赢回同一 key；`kxed_placement_claim_total{outcome="released"|"absent"} ≥ 1` 且 `{outcome="skipped"} = 0`；全集群 `kxed_resident_active` 求和在 20s 内收敛为 1，任一运行中进程的 `/metrics` 读不到时该次采样不算收敛；fence 严格递增，计数连续 |
| R9 | SIGTERM owner 期间持续调用同一 key | 接任者 `claim_total{released|absent}` 增量 ≥ 1 且 `claim_total{lease_wait}` 增量为 0（旧 owner 本身应答交接，不靠等租约）；旧进程 20s 内退出码 0；调用方只看到 200 或 503，`Timeout`/`Interrupted`（504/502）合计 ≤ 4，出现其他错误类型即 FAIL，存活进程连不上、响应超时或应答畸形同样 FAIL |
| R10 | 丢弃当前 owner 与另两个进程之间的 Fabric 入站包，依次只切 TCP session、只切 UDP gossip、双向切两者、只切 owner 入站、只丢 owner 发出的 UDP gossip，各持续 35s，期间从三个进程持续调用同一 key；每个场景后恢复并等 3 live 非 degraded | 账本不回退、不重复，没有 409（fence CAS 拒绝）；多数派接管之后被隔离进程不再执行调用；除只丢出向外，切断 4s 后两侧不同时非 degraded；窗口结束时被隔离进程 degraded；五个场景多数派都在窗口内接管；只切 session 与只切入站经静默排除接管，接任者第一次成功执行的调用发出时刻不早于切断后 15s，且每个多数派进程的 `kxed_fabric_placement_silent_peers` 与 `kxed_fabric_placement_excluded_peers` 在窗口内达到 1 |
| R12 | `kxed-resident-orchestrator rolling`：3 个不设 `fabric.node_id` 的进程，6 个 key（`roll-0`..`roll-5`）各一个顺序调用者，持续轮流调用在册进程；依次挑持有 key 最多的原进程，先从在册表摘除，再 SIGTERM，等它退出后在同一槽位以新身份拉起，并等回到 3 live 且非 degraded | 每个进程 `kxed_placement_unstable_identity = 1`；被替换进程 20s 内退出码 0；调用方只见 200、503 与 504/502，504/502 每个 key 不超过 4 × 3 次，在册进程连不上、应答丢失、409 或其他状态码都判 FAIL；逐 key 账本计数连续，换 owner 时 fence 严格上升；每轮替换后 30s 内每个 key 都再有成功应答；每个 key 至少换过一次 owner，最后一次写入由替换进程执行，`/stored/{key}` 的 fence 与 value 等于这次应答；全部替换后各进程 `kxed_fabric_placement_quorum_undersized = 0`；SIGTERM 清退时 20s 内全部退出码 0 |

执行顺序是 R0-R3、R6、R10、R7、R4、R8、R9、R5。全局账本另外断言 fence 单调：同一 key 的每次接管必须给出严格大于前一次的 fence，否则是 FAIL。R0-R10 设置 `KXED__FABRIC__PSK` 运行，并显式给定 `fabric.node_id` 与 `fabric.generation`，因此它同时是 PSK 下 mesh 形成、owner 冻结恢复、SIGKILL 接管与同身份重启的唯一多进程证据。R12 由 `rolling` 子命令在独立集群上运行，不设显式身份，因此不与 R8 的 `unstable_identity = 0` 共用一次运行。

R3 覆盖恢复进程复用陈旧内存实例这条双 owner 路径；「凭视图没变跳过接管握手」的路径在本 harness 的 1s window 下结构上不可达，由 `capabilities/resident` 的单元测试覆盖。R7 覆盖另一类：旧 owner 恢复后迟到的写入。它是 [`RESIDENT.md`](RESIDENT.md) 第 7 节「存储层的 compare-and-set 加 fence() 是防止旧实例晚到写入的最后一道防线」的唯一多进程证据：node 的 `activate` 在同一把存储锁内先带本次 fence 做只抬 fence 的条件写、再返回存储值，存储按 `fence >= 已记录 fence` 做 CAS，CAS 被拒时调用 `ctx.supersede()`。接任者只激活不写，旧 owner 的迟到写入仍被拒绝并计数，证明防线不依赖接任者先做业务写入。长 handler 在 orchestrator 向恢复后的旧 owner 发 `POST /release/{id}` 之前一直阻塞，上限 60s；放行信号只存在于该进程内存，不经共享目录，因此 ssh 放置下共享目录的文件可见性延迟不影响放行时机。

本 harness 的 takeover window 是 1s（`lease_duration 500ms + claim_grace 200ms`，取 1s 下限），短于 `PLACEMENT_PROBE_TTL`，因此集群进程的冷激活不会走零 RTT 捷径；离开保持期是 4.6s（不握手下界 4.1s 加 `lease_duration`），联系不上的前任从确认离开起等满它才放行。R8 的 `claim_total{outcome="skipped"} = 0` 是这条配置不变式的回归保护，不是门控本身的证据。

R6 的 `/readyz` 30s 翻转是可选断言：`PLACEMENT_DEGRADED_GRACE` 固定 30 秒且没有环境变量可以缩短，默认跳过并打印 `R6 readyz=SKIP`，置 `KXED_BENCH_RESIDENT_READYZ=1` 才执行。

R10 在 docker 放置设置 `KXED_BENCH_DOCKER_NETFILTER_IMAGE` 时运行：辅助容器共享实例的网络命名空间，用 `iptables-restore` 丢弃来自对侧的 7900/tcp 或 7901/udp 入站包，发送方看到的是静默丢包；双向分区由两侧各自丢弃对方的入站包组成。ssh 放置在设置 `KXED_BENCH_SSH_NETFILTER=1` 时以 `sudo -n iptables-restore` 替换各主机的 filter 表注入同样的规则，启动前与 launcher 释放时把每台主机恢复成不含分区规则的空表，只适用于没有其他防火墙规则的专用测试机；未设置时与 local 放置（共用一个网络命名空间）一样打印 `R10 partition=SKIP`。只切 session 或只切 owner 入站时被隔离进程的 gossip 仍到达多数派，多数派要等它被静默排除后才接管，机制见 [`RESIDENT.md`](RESIDENT.md) 第 5.2 节与第 7 节。只丢 owner 发出的 gossip 时多数派按 gossip 判死，owner 仍收得到多数派的推送与 session，要到多数派改视图后最后一批旧指纹探针过期才失去 agreement；多数派在判死之前与 owner 看到的是同一份集群，两侧同时成立 agreement 不算分裂，这个场景只断言接管之后 owner 不再执行调用。

C1 账号长连接由 `kxed-resident-orchestrator account` 运行，只支持 local 放置。node 的 `Account` 实体在 `activate` 里连上 orchestrator 内置的假账号服务，发送带 fence 与 pid 的 HELLO，再在后台每 20ms 发一次心跳。心跳循环按 [`RESIDENT.md`](RESIDENT.md) 第 3.3 节的写法编写：与 `lost()` 竞争，每次写之前先调用 `is_lost()`。假账号服务只记录，不踢连接。N=1 依次执行冻结 2s 后恢复、SIGKILL、跨过秒边界后同身份重启。N=3 依次执行 owner SIGSTOP、其余进程接管、500ms 后 SIGCONT、对当前 owner 执行 SIGKILL、SIGTERM 清退。

判定按同一账号前后两次激活的交接逐对计算：

- fence 必须严格递增。
- 后继 HELLO 之后，前任的心跳数必须为 0。
- 旧 owner 恢复运行后，旧连接须在 1s 内关闭。
- SIGKILL 后旧连接须在 2s 内关闭。
- 进程退出后不得残留打开的连接。

冻结期间内核仍保持旧连接打开，这段重叠（`overlap_ms`）与后继连上的时刻（`connect_after_signal`）只报告，不参与判定。

C2 游戏房间由 `cargo xtask rooms-cluster` 运行，对象是真实 full-backend 进程上的 `GameRoom`，多个进程共用同一个 SQLite Task 库。N=1 依次执行冻结 2s 后恢复、SIGKILL 后同端口重启。N=3 依次执行：逐个冷激活 12 个房间并记录 owner，对最忙进程 SIGSTOP，恢复后等激活稳定，再对最忙进程 SIGKILL。每个窗口经存活进程投递计分，等全部房间封盘落账。SQLite 的锁属于进程，被冻结的进程若正持有共享库的写锁，存活进程的结算提交会一直等到 SIGCONT，冻结期间无法落账；这是单机共享 SQLite 文件的性质，不是被测合同。因此 SIGSTOP 生效后读 `/proc/locks`，被冻结进程在库文件、`-wal` 或 `-shm` 上持有 `WRITE` 锁时先 SIGCONT，20ms 后再冻结，重试次数打印在输出里；没有 `/proc/locks` 的系统直接冻结，可能遇到这种等待。判定如下：

- 同一 fence 内，`settled` 恰好等于上次落账、上窗口末尾残留计分与本窗口计分之和。
- fence 变了，`settled` 只等于新激活收下的计分。旧激活的迟到回执不入账。
- 任何时刻 `settled` 超过期望即判重复入账。
- 计分结局未知时不重发：响应体 `error` 为 `resident_interrupted`、`resident_reply_undeliverable`、`resident_timeout` 或 `resident_panic`（`ResidentCallError::may_have_executed()` 的结局，按 code 判定）时，这笔分计入该房间的未知额，投递继续下一个房间。同一 fence 内 `settled` 落在 [期望, 期望 + 未知额] 即算落账，超过上限判重复入账；fence 变了，未知额与上窗口末尾残留计分一样只留在旧激活。每个窗口落账后未知额清零，输出打印每个窗口的未知笔数。
- N=1 与 N=3 在全部 `/readyz` 返回 200 时 `kxed_placement_takeover_settled` 已为 1：承载 Resident 的进程在接管门控第一次放行前 `/readyz` 返回 503。
- 全部 `/readyz` 返回 200 之后，每个房间的第一次调用直接返回 200，不在 HTTP 层重试。
- 冷激活时每个房间只在一个进程上增加 `kxed_resident_active`。
- 共享库里的持久结算 Task 由任一进程领取，`kxed_task_start_total` 记在领取方，领取者按亲和转发回 owner。首个窗口里全集群新开始的 Normal Task 数等于房间数。
- 首个窗口和 SIGCONT 后的稳态窗口里，`kxed_task_remote_execute_total` 除 `executed` 以外的结局都不增加。
- SIGSTOP 与 SIGKILL 都至少有一个房间换到新激活。

C3 Fly 多租户后台的本机段由 `cargo xtask fly-cluster host` 运行，对象是真实 `examples/fly-tenant` 进程；不带参数的 `cargo xtask fly-cluster` 依次运行本机段与下文的分区段。所有进程共用一个 SQLite 文件，其中保存账户、登录限流计数、TOTP 与恢复码、cookie session、认证记录和订单。种子账户密码每轮随机生成，经 `KXED__FLY_TENANT__SEED_PASSWORD` 传给进程；起集群前先运行 `kxed-example-fly-tenant migrate up`，再由 `kxed-example-fly-tenant db seed --force` 写入种子账户，服务进程启动只迁移。N=1 与 N=3 先执行同一组流程，账户轮流落在不同进程上：

1. alice、bob、carol 用真实表单登录，每一步都先取 CSRF。
2. dave 用 TOTP 完成二次验证。
3. 三人各经 Livecell 事件新建一条订单。
4. bob 保存 alice 的订单，然后执行租户隔离检查与总数检查。
5. 最后 bob 连续输错 5 次密码。

N=1 在列表检查之后对唯一进程 SIGKILL，并用同端口重启。N=3 在列表检查之后依次执行：

1. 在另一进程 GET 同一 session 的页面。
2. 对 bob 页面所在进程 SIGSTOP（冻结时机同 C2，避开共享 SQLite 文件的写锁），在存活进程重新登录并重提同一订单，然后 SIGCONT。
3. bob 的页面属于进程 1，WebSocket 经进程 2 代理，对进程 1 发 SIGTERM；重挂后经进程 2 保存，然后用同端口重启进程 1，等三个进程都就绪。
4. alice 的 WebSocket 连在进程 2，页面属于进程 0，对进程 0 执行 SIGKILL。

判定如下：

- 登录、二次验证与切换租户都返回 303，并跳到预期位置。同一个 TOTP 码在另一进程上重放返回 401。
- bob 打开 alice 订单的编辑页只看到 `Access denied`。bob 带新值发出的保存事件不改变 alice 的订单。
- carol 的列表里没有 acme 的行。carol 打开 `/t/acme/orders` 返回 403 或 404。carol 在 globex 下按 id 打开 acme 订单的详情或编辑页，只看到 `Record not found`。carol 切换到 acme 返回 403。
- 每个租户列表页汇总的 `Orders in tenant: N` 等于本轮在该租户创建的订单数。
- 连续 5 次错误密码都返回 401。第 6 次返回 429，此时正确密码也返回 429。
- SIGKILL 之后原 cookie 仍能打开列表，session 没有随进程丢失。
- 旧 page 拿到 remount 信号。N=1 重启后也可以直接返回 404 或 410。
- 带表单快照的重挂返回新 page，快照里的 reference 回到页面上。同一 `(page, event_id)` 重挂两次返回同一个 token。N=3 下新 page 的 tag 不再是被杀进程的 tag。
- 同一次保存重放两次，列表里该 reference 只有一行。
- 另一进程上 GET 首屏得到的 page tag 是 session owner 的 tag。
- 经进程 2 的 WebSocket 向进程 0 的 page 发字段更新成功。SIGKILL 进程 0 之后，alice 在进程 2 上重挂，再经新 WebSocket 保存。
- SIGSTOP 期间发给被冻结 page 的保存只报告结局。SIGCONT 之后把同一条消息再发一次，SIGSTOP 场景的 reference 在列表里仍然只有一行。
- SIGTERM 后进程 1 在 20 s 内以退出码 0 结束。同一条代理 WebSocket 上的下一条命令拿到 remount 信号（reason 为 `gone` 或 `unavailable`），连接不能被关掉。重挂得到的 page tag 不是进程 1 的 tag，同一次保存重放两次后 `C3-DRAINED` 只有一行。

C3 分区由 `cargo xtask fly-cluster partition` 运行，需要 `KXED_FLY_CLUSTER_NETFILTER_IMAGE`（取 `kxed-test-netfilter:local`，构建命令 `docker compose --profile tools build netfilter`），未设置时记 UNKNOWN。fly-tenant 先在 Linux 容器里构建（也可用 `cargo xtask fly-cluster linux-build` 单独构建）：`KXED_FLY_CLUSTER_RUST_IMAGE` 默认为 `<KXED_SERVICES_REGISTRY 或 docker.io>/library/rust:1.98.1-bookworm`，产物写入具名卷 `kxed-fly-cluster-target`，不碰本机 `target/`。三个进程各占一个容器，容器在本轮新建的 `172.30.X.0/24` 网络上用固定 IP，HTTP 与 management 端口只发布到宿主 127.0.0.1。三个容器经一个具名卷共用同一个 SQLite 文件。分区规则与第 3.5 节 R10 相同：辅助容器共享实例的网络命名空间，用 `iptables-restore` 只丢 7900/tcp 与 7901/udp 的入站。进程 0 丢来自 1、2 的包，1 与 2 各丢来自 0 的包，HTTP 与业务库都不断。流程与判定：

- alice 在进程 0 登录并打开新建页 P，经进程 1 发字段更新成功。
- 切断后立即经进程 1 对 P 发保存。结局只能是三种之一：409 不带 `Retry-After`（不是 revision 不符）、503 带 `Retry-After`、200 带 remount 信号。普通的 200 成功判 FAIL。
- 经进程 1 带表单快照重挂（窗口 60 s），新 page 的 tag 不是进程 0 的。在新 page 上保存成功。
- 用 P 铸造时的 cookie 直接向进程 0 对 P 重发同一条保存。保存成立，或者回带 `Retry-After` 的 503，或者回 remount 信号，都算通过。`C3-PARTITION` 在列表里只有一行。
- 清空规则后三个进程都看到 3 个存活成员，经进程 0 与进程 1 查看，`C3-PARTITION` 都只有一行。
- 之后不再向 P 发命令。进程 0 的 `kxed_livecell_pages` 在 P 最后一条命令之后 `resume_ttl` 300 s 加 `sweep_interval` 30 s 再加 30 s 之内归零，再探一次 P，得到 remount 信号或 404、410。
- 结束时对每个容器 `docker stop -t 30`，退出码都为 0。

C4 数据源断连与恢复由 `cargo xtask db-outage` 运行，对象是 `KXED_ENV=external` 的真实 full-backend 进程。harness 为每个格子和每个进程数新建专用容器：名字带 `kxed-c4-` 前缀，连接地址由 harness 选定，密码每轮随机，结束或失败时连同匿名卷删除，不操作其他容器。Redis 与 Valkey 使用 AOF `always` 和 `noeviction`。TiDB 使用官方镜像的单进程 unistore 模式，无密码 root 连自带的 `test` 库，数据留在容器文件系统里，stop 后仍在。五个格子如下，每格 N=1 与 N=3 各跑一次：

| 格子 | SeaORM | Task 存储 | Redis plugin、session 与共享限流 | 故障主体 |
|---|---|---|---|---|
| postgres | PostgreSQL | 同一 PostgreSQL | Redis | PostgreSQL |
| mysql | MySQL | 同一 MySQL | Redis | MySQL |
| tidb | TiDB | 同一 TiDB | Redis | TiDB |
| redis | PostgreSQL | Redis | 同一 Redis | Redis |
| valkey | PostgreSQL | Valkey | 同一 Valkey | Valkey |

数据源镜像按 `KXED_SERVICES_REGISTRY`（进程环境优先，其次仓库根 `.env`）从 Docker Hub 镜像源拉取，没设时直连 Docker Hub。

进程配置取 external overlay 与各 plugin 默认值，只覆盖六项：`server.http.handler_timeout = 10s`（默认 30s，缩短 hang 场景的等待），`database.health_check_interval` 与 `redis.health_check_interval` 为 `1s`（external 为 `30s`），`redis.reconnect_max_backoff = 2000ms`（external 为 `30s`，缩短恢复时等 Fred 下一次退避重连的时间），`tasks.storage.lease_duration = 6s`，`tasks.storage.poll_interval = 100ms`。N=1 与 N=3 各用自己的容器、端口与临时目录，同时运行。流程：

1. 基线：首个进程签发 session cookie，随后带同一 cookie 逐个进程访问 `/plugins`，计数跨进程连续递增。随后首个进程 `POST /cron/tick` 建每秒触发的 Cron 计划（schedule id 由内容派生，各进程同一个）。
2. 对故障主体依次注入 `docker stop -t 0`、`docker pause` 与黑洞。注入前提交 6 个持久 `SleepTask`，时长 0.5s 到 10s，短的在故障前结束，长的跨越故障；首个进程再发一次带 `Idempotency-Key` 的 `POST /audit`（动作文本与 key 相同）。故障中发两轮探测，每轮里每个进程的 `/plugins` 与 Task 提交同时发出，上一轮全部结束后才发下一轮，随后等 `/readyz` 转为 503；转 503 后每个进程同时再各发一次带新 key 的 `/audit`。
3. `docker start`、`docker unpause` 或撤销黑洞规则，等容器内客户端经 TCP 探测成功后开始计时：全部进程 ready、`/plugins` 逐个成功、每个进程都能提交新 Task，再等全部 Task 终态。全部 Task 终态后，按原 key 把每次 `/audit` 重发到 200。
4. SQL 格子另外对 Redis 执行 `docker stop -t 0`，按同样流程恢复。external overlay 配了 `redis.url` 并写了 `security.rate_limit.backend = "redis"`，限流因此在 Redis 里共享，Redis 故障时公开路由按 `rate_backend` 返回 503，所以故障中的 Task 提交与 `/plugins` 同样必须有界 503；故障前提交的 Task 存在 SQL 里，照常恰好成功一次。
5. 全部进程以 SIGTERM 在 20s 内以 0 退出。

postgres 与 mysql 两个格子在 full-backend 之后再跑 fly-tenant：N=1 与 N=3 的 `examples/fly-tenant` 进程以 `KXED_ENV=production` 连本轮新建的同种库，业务库同时承载账户、cookie session、认证记录与订单，三种故障各跑一次，判据如下。

- 故障前 alice 登录并经 Livecell 保存一张订单，carol 登录后登出，留下她登出前的 cookie；alice 再挂起一个新建订单页。
- 故障期间，每个进程上 alice 的订单列表、carol 登出前 cookie 的列表与登录页都在 12s 内以 503 结束（冻结与黑洞时还允许 handler 期限的 504），挂起页上的保存同样如此；`/readyz` 在推导上限内转 503，进程存活。
- 恢复后不重启：`/readyz` 回到 200，alice 的同一 cookie 读到原订单；挂起页按同一 `event_id` 重放保存，成功且这张订单只有一行；carol 登出前的 cookie 仍被拒绝；bob 新登录并保存一张订单；全部进程停机以 0 退出。

连接地址有两种。默认是宿主 127.0.0.1 上 harness 选定的发布端口。设置 `KXED_DB_OUTAGE_DOCKER_NETWORK=<docker 网络名>` 时，容器接入该网络并用 `--ip` 固定地址（从网段第 64 个主机地址起递增分配，不复用；`docker start` 会给未固定地址的容器换 IP），进程直接连容器地址与服务端口，不经端口代理与 DNAT。直连模式要求 harness 运行在能路由到该网络的 Linux network namespace 里，例如 Docker 主机或 VM 的 host 网络。

黑洞由一个辅助容器注入：它以 `--network container:<数据源容器>` 共享数据源的网络命名空间，持 `NET_ADMIN` 执行 `iptables -I INPUT -p tcp --dport <服务端口> -j DROP`，撤销时 `-D` 同一条规则，数据源容器本身不获得改防火墙的权限。与 pause 不同，数据源内核不再确认报文，已建连接和新建连接都得不到任何应答。镜像由 `KXED_DB_OUTAGE_NETFILTER_IMAGE` 指定，须是提供 `iptables` 的本地镜像；未设置时黑洞格子不运行，输出 `UNKNOWN`。规则依赖 Linux netfilter，Docker Desktop 与 OrbStack 的容器也运行在 Linux 内核里，同样适用。

Fred 连接（Redis plugin、session 与 Redis/Valkey Task 存储）在 Linux 上设 `TCP_USER_TIMEOUT`，取值为 `redis.command_timeout` 与 `tasks.storage.connect_timeout`，在 C4 中都是 5s；sqlx 连接没有这个选项，SQL 格子不涉及它。经端口代理连接时，代理在本机确认报文，客户端内核看不到丢包，这时覆盖的是 Fred unresponsive 检查与各期限。`TCP_USER_TIMEOUT` 只在 Linux 客户端直连容器地址时被黑洞触发，即 redis 与 valkey 格子在直连模式下运行；其他运行方式不能证明这条路径，记 UNKNOWN。

判定如下，括号里是上限的推导：

- 故障中 `/plugins` 返回 503，Task 存储故障时提交返回 503；语句已经发出后才失败时存储报告确认未知，提交返回 504 `{"error":"task_commit_unknown","task_id":...}`，同样算有界失败。每次耗时不超过 12s（handler timeout 10s 加 2s）。pause 与黑洞下 SeaORM 在已取得的连接上 ping 没有客户端期限，这条 `/plugins` 请求由 `server.http.handler_timeout` 取消并返回 504，挂在同类连接上的 Task 提交同样返回不带 TaskId 的 504，不进对账；其余路径由 `acquire_timeout`、Redis `command_timeout` 或 `tasks.admission_timeout` 更早结束。
- `/readyz` 对全部进程转为 503。合同见 [`PLUGIN.md`](PLUGIN.md) 的 `not_ready_soft`：SeaORM 与 Redis plugin 连续 `health_check_failure_threshold`（3）次探测失败才降级，只摘 readiness，不关 admission；Task 存储故障本身不改变 readiness，见 [`STORAGE.md`](../capabilities/task/STORAGE.md)。上限是 `(3 + 1) × 一轮探测 + 5s`，SQL 一轮为 `interval + 2 × health_check_timeout`（业务池 ping 超时后再用独立探测池复查），Redis 一轮为 `interval + health_check_timeout`，即 SQL 25s、Redis 17s。
- 故障中与恢复后所有进程都存活。
- 恢复上限从容器重新就绪算起。SQL 为 `acquire_timeout + interval + 2 × health_check_timeout + 5s`，即 15s。Redis 要等 Fred 的下一次退避重连，为 `reconnect_max_backoff + connect_timeout + interval + health_check_timeout + 5s`，即 15s。黑洞期间 TCP 重传间隔按指数退避，规则撤销后下一次重传最迟在故障持续时长之后才到，黑洞的恢复上限与 Task 上限各加上本次故障持续时长。
- Task 上限为恢复上限加租期 6s、最长 sleep 10s 与 5s，即 SQL 与 Redis 都是 36s。故障前后提交的每个 Task 终态都是 `succeeded`，结果等于提交的毫秒数，每个进程读回同一结果。全集群 `kxed_task_start_total{mode="normal",trigger="now"}` 的增量不小于 Task 数；多出的执行来自租约丢失后的重新领取，或确认丢失但已经接纳的提交，只报告。
- 每次 Task 提交带本轮唯一的 `Idempotency-Key`。故障中收到 504 的提交在恢复后用原键原样重提，得到 TaskId R：R 等于 504 里的候选 id（原写入已落盘），或者 R 成功之后经任一进程查候选 id 都是 404（原写入没有落盘）。候选 id 查得到而 R 不同，说明同一个键产生了两个 Task，判失败。候选 id 只在重提被接纳之后查：确认未知窗口内的 404 不是结论，已开始的写入可能在故障恢复后才提交；重提被接纳后唯一键约束保证候选不会再出现。两种结局分别计数，以 `task_commit_unknown landed=<n> replaced=<n>` 报告。
- session 计数不回退，成功应答的计数等于上次加一。5xx 应答不保存 session，但 hang 场景里写入可能在命令超时后才生效，所以每次失败给下一次成功留一个跳号额度，跳号数以 `session_skipped` 报告。
- 恢复后 45s 内各进程 `kxed_task_cron_occurrence_total{outcome="accepted"}` 的总和超过数据源恢复时的值，`GET /cron/{id}/runs` 的行数超过故障前（45s 是 tick 每秒到期后留给多轮扫描与租约接手的余量）；账本按 TaskId 去重，同一 occurrence 出现第二个 TaskId 即判失败。两组数以 `cron_accepted`、`cron_runs` 报告。
- 故障中带 key 的 `/audit` 只得到 12s 内的 503 或 504（504 包括 `task_commit_unknown`、`PartiallyAdmitted` 与 handler timeout）。
- 按原 key 重发后，`GET /audit/{key}` 里 `ledger` 与 `archive` 两个 durable 订阅者各恰好 1 行；任一超过 1 即同一投递被接纳两次，判失败。核对的 key 数以 `audit_keys` 报告。

C5 慢盘由 `cargo xtask slow-disk` 运行。对象是 N=1 与 N=3 的 full-backend 进程，共用的 SQLite Task 库放在本轮新建的 256 MiB ext4 镜像上，镜像 loop 挂载到临时目录；进程日志与镜像文件不在这个卷上。`tasks.admission_timeout` 设为 1s，租期 3s。命令只在 Linux 主机上以 root 运行，需要 `mkfs.ext4`、`mount`、`mountpoint`、`fsfreeze` 与 `umount`；macOS、非 root 或缺少工具时输出 `UNKNOWN` 并写明缺什么，不输出 PASS。冻结前用 `mountpoint` 确认目标是本轮新挂的挂载点；场景中途失败时先解冻再结束进程，卷在结束时卸载；命令被强行中断时需要手动对该挂载点执行 `fsfreeze -u`。tmpfs 不支持 fsfreeze（内核 7.0.14 上返回 `Operation not supported`），场景不依赖它。每种进程数做 3 轮冻结，每轮至少 4s，期间每个进程并行探测两轮，全部探测结束后才解冻。判定如下：

- 冻结期间每次提交在 3s 内（admission 期限 1s 加余量）以 503 或带 TaskId 的 504 `task_commit_unknown` 结束。返回 200 说明写入没有被冻结，场景无效，判失败。
- 冻结期间每个进程的 `/healthz` 为 200，`kxed_fabric_live_nodes` 等于 N，慢盘不让 Fabric 误判 peer 死亡；进程全部存活。
- 解冻后不重启进程，每个进程 30s 内重新接纳提交，接纳的 Task 全部成功；之后成员数仍收敛到 N。
- 504 按 C4 的同键对账判据处理。
- 冻结期间返回 503 的键，解冻后换一个 sleep 时长用同键重提，必须被接纳。返回 409 说明调用方已经放弃的积压写入在解冻后仍然落盘（group commit 积压）。

C5 只覆盖 Task 存储。Livecell 在慢盘下的路径（慢页锁下的 detached 请求堆积、写入中取消的上传交给 `on_discard`、handler 期间常驻的上传 body）不经过这个卷，只有单元与集成测试，没有可重跑的真实进程入口。多进程各用自己的 SQLite 文件、叠加 SIGSTOP 与 SIGKILL 的历史测量见 [`2026-09-29-slow-disk-local.md`](verification/2026-09-29-slow-disk-local.md)。macOS 上可在 OrbStack 的 `--privileged` 容器里以 root 运行，VM 提供 loop 设备与 fsfreeze，运行方式与结果见 [`2026-10-04-65070a3a-linux.md`](verification/2026-10-04-65070a3a-linux.md)。

C5b 磁盘写满由 `cargo xtask disk-full` 运行，与 C5 慢盘互补：C5 的 fsfreeze 让写入阻塞，C5b 让写入立即返回 ENOSPC。对象是单个 `KXED_ENV=testing` 的 full-backend 进程，Task 存储是放在 16 MiB 专用卷上的 SQLite 文件，`tasks.admission_timeout` 设为 5s。Linux 挂 tmpfs，需要 root 或免密码 `sudo`；macOS 建 RAM disk，不需要 root。卷在结束或失败时卸载，不碰其他挂载点。判定如下：

- 基线 Task 成功，结果等于提交的毫秒数。
- 用 1 MiB、4 KiB、1 字节递减写入填满卷，最后一字节也返回 ENOSPC。之后 30s 内至少 3 次提交失败，且每次耗时不超过 2s；失败是 503，或语句已发出后失败时带 TaskId 的 504 `task_commit_unknown`。已有 WAL 空间可能吸收前几次提交，所以按次数而不是按第一次判定；耗时上限远小于 5s 的 admission 期限，阻塞写入造成的超时不会被算作立即报错。
- 写满期间进程存活，`/healthz` 与 `/readyz` 仍为 200：运行期存储错误折叠为 `Unavailable`，不改变 readiness，见 [`STORAGE.md`](../capabilities/task/STORAGE.md)。`kxed_task_storage_error_total` 与 `kxed_task_reject_total{reason="storage"}` 之和大于写满前，与 `KxedTaskStorageFailing` 同口径。
- 恢复检查完成后，进程日志里有 `Task storage backend call failed`。full-backend 默认以 warn 级别经有界非阻塞写入器输出到 stdout，告警手册依赖这条日志；日志里带错误分类 `kind` 与 `code`，分类不作为判据。
- 删除填充文件后不重启进程，20s 内提交恢复为 200，新 Task 成功且结果正确；写满期间的 504 按 C4 的同键对账判据处理。`/readyz` 仍为 200，进程用 SIGTERM 在 20s 内以 0 退出。

C5b 只覆盖单进程；多进程共享同盘见 C5。

C6 全能力混合负载由 `cargo xtask mixed-cluster` 运行，对象与 C2 相同：真实 full-backend 进程，共用一个 SQLite Task 库。进程环境只把按 IP 限流放宽到 20000/s，因为全部负载来自 127.0.0.1 一个限流键。每类负载两个线程，每次请求后停 20ms，按轮转投递到存活进程：

- 持久 `SleepTask` 提交，时长 20ms 到 79ms。
- `AuditEvent` 发射。
- 交替 push 到各进程探测 uid 与广播 `lobby`。

同时有每秒一次的 Cron 和 C2 的房间计分窗口，房间数为 3 × N。N=1 依次对唯一进程做 SIGSTOP 3s 和 SIGKILL 后同端口重启。N=3 对每个进程依次做两种故障：SIGSTOP 至少 3s（冻结时机同 C2，避开共享 SQLite 文件的写锁），期间房间在存活进程上接管并落账；SIGKILL 后先在存活进程上落账，再同端口重启。进程在发信号前移出负载的投递列表，恢复收敛后加回。

基线与每次故障恢复后检查以下各项：

- 负载只出现 200、503、连接失败与 Task 提交的 504 `task_commit_unknown`。push 目标当时没有连接时 `ctx.push` 返回 `Ok(false)`，full-backend 的 `/push/{uid}` 把它转成 404 `no_route`，计为离线；候选进程被冻结、收敛期等不到确认时返回 504 `push_unconfirmed`（`PushError::Unconfirmed`，帧可能已送达），计为确认未知。
- Task 提交带唯一 `Idempotency-Key`，收到 504 的提交在收敛后按 C4 的同键对账判据处理，重提接纳的 Task 与其他接纳的 Task 一起检查。
- 每个进程上新建 WebSocket，经另一进程 push 到它的 uid，30s 内送达。
- 每个进程 TCP 与 UDP 回显正确。
- 全集群 Cron 在 6s 内触发 3 到 8 次，即只由一个进程触发，且没有停摆。
- 上一窗口接纳的每个 Task 在共享库里终止于 `succeeded`，60s 内完成，不得出现 `lost` 或其他终态。
- 房间判据同 C2：同一激活内每分恰好落账一次，N=1 重启后全部房间换激活。
- 结束时所有进程日志没有 panic。

### 3.6 共享数据源的持久 Task 门禁

`kxed-task-orchestrator` 要求 `KXED_BENCH_TASK_DATABASE_URL` 指向专用 PostgreSQL、MySQL、Redis 或 Valkey 数据源。四种后端分别运行；Redis/Valkey 使用 AOF `always` 和 `noeviction`，持久化边界见 [存储合同](../capabilities/task/REDIS.md)。控制进程启动同一 binary 的 N 个普通 `kxed::App`，其中一个同时提交和执行任务。所有 N 使用相同 handler、Task API、数据源和单实例配置，先等待 Fabric 汇合，再预热和测量。

| 项目 | 固定负载和资源 | 通过条件 |
|---|---|---|
| D1 Normal | N=1/2/4/8/10；每轮 512 个 Task，每个执行 4,000,000 次整数计算；提交与结果等待最多 128 个在途 | 每个持久结果成功，sequence、总数和 checksum 正确，每个新增 App 都贡献结果 |
| D2 MapReduce | 每轮 16 个 root，每个产生 32 个相同 CPU 子任务；每个 root 全局在途上限为 8 | 子结果按提交顺序完整读取，512 个 child 的数量和 checksum 正确，16 个 root 的持久结果与成功计数完整；每个新增 App 至少完成 child 或成功协调 root，二者分别记录 |
| D3 扩容收益 | 每个 N 预热后各测 3 轮；每个 App 使用 1 个 Tokio runtime thread、8 个 Task 执行槽和默认 100ms 存储轮询间隔 | 每个 N>1 的 Normal 与 MapReduce 中位完成吞吐分别高于 N=1 |
| D4 资源与退出 | 每轮前后读取各 App 的 CPU、进程峰值 RSS 和 Task 指标 | 存储错误为 0，执行队列、running、root 和 child gauge 归零，全部 App 正常退出并回收 |
| D5 数据清理 | 每个 N 生成独立 namespace；成功和失败都先退出全部进程 | SQL 在事务中清理五张 Task 表的 namespace 记录；Redis/Valkey 分批清理该 namespace 的键；均查询确认剩余为 0 |

`TASK_CLUSTER` 保存全部 App PID、提交实例和具备 scheduling 资格的实例。`TASK_SAMPLE` 保存每轮的完成吞吐、结果延迟、checksum、执行进程的贡献和全部 App 的资源样本。N=1 必须由唯一 App 完成全部任务；N>1 的每个新增 App 必须贡献结果，提交实例承担接纳和结果读取，某轮可以没有完成 handler。Normal 必须完成计算，MapReduce 可以完成 child 或成功协调 root；root 数不加入 child/s，新增 App 两者都为 0 则 FAIL。Normal 的 p50/p95 是单个任务从提交到持久结果的延迟；MapReduce 按 root 统计。`TASK_SCALE` 保存中位吞吐与 N=1 的比值。进程 CPU 样本包含框架和业务活动，RSS 是各 App 生命周期的高水位；控制进程和数据库资源另行记录。所有 App 共享宿主，N 增加同时增加 runtime 线程总数，D3 的比值用于这一固定配置与负载。

集群汇合后先取一秒无业务负载样本，`TASK_IDLE` 报告所有 App 的 CPU 合计和峰值 RSS。这一阶段仍运行 membership、持久领取和 Cron 轮询，用于检查增加实例后的空闲成本，不能视为纯 TCP 空闲连接成本。

资源读取使用 `getrusage(RUSAGE_SELF)`。macOS 的 RSS 单位为 byte，Linux 的 KiB 转换为 byte；单位依据 [XNU 的 rusage 实现](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_resource.c)、[Mach 类型定义](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/task_info.h)和 [Linux getrusage 文档](https://github.com/mkerrisk/man-pages/blob/master/man2/getrusage.2)。

Normal 另外报告 `phase_p50_p95_us`：`admission` 是 submit 调用耗时；`submit_to_handler` 从提交前到 handler 开始，包含接纳；`handler` 包含计算与协作调度的墙钟时间；`result_visibility` 从 handler 结束到提交端读回结果，包含持久结果提交和等待通知或轮询。后三段分解同宿主端到端等待，各阶段分位数不能直接相加。`KXED_BENCH_TASK_POLL_INTERVAL_MS` 仅供受控诊断，允许 1..=1000，默认 100；配置会写入 `TASK_CONFIG`，非默认间隔的结果不能混入默认基线。

每轮固定批次之后再测两种稳态模式。提交端在 1s 预热和默认 3s 的测量窗口内保持在途窗口满载，Normal 保持 128 个 Task，MapReduce 保持 16 个 root。计数方式如下：

- Normal 统计窗口内被提交端读回且通过校验的 Task。
- MapReduce 的 root 同步推进、成批完成，按 root 计数会随窗口边界整批跳变。它统计各进程在窗口开闭两个墙钟时刻的 child 成功数之差，root 延迟取全部已排空的 root。

窗口关闭后停止提交，排空并逐个校验全部已提交任务和参与规则；窗口内没有完成任何分区判为 FAIL。`TASK_SUSTAINED` 输出窗口吞吐、窗口 CPU 与各进程完成数。`TASK_SCALE` 同时输出固定批次与稳态的 N=1 比值，稳态比值为 `INFO`，不参与 D3 判定。`KXED_BENCH_TASK_SUSTAINED_MS` 可把窗口设为 500..=600000ms。`KXED_BENCH_TASK_EMIT=each` 让 mapper 逐个调用 `emit_child`，只用于对照默认的 `emit_children` 批量接纳。

`process_started` 和 `process_succeeded` 记录每轮各进程 Normal、Map 和 MapReduce 的实际开始与成功完成次数，来自计时区间外读取的公开指标。child 结果 PID 证明计算完成，root 成功计数证明协调工作完成；只开始而未成功的 root 不能证明参与。两者的数量分别校验，root 成功不能补足缺失的 child。分担失败时另输出 `TASK_DISTRIBUTION_SAMPLE`，保留完成账本及各进程前后资源、执行计数，随后按原规则清理进程和 namespace。

`./target/release/kxed-task-orchestrator --distribution-control` 固定 N=10，使用同一业务负载连续测量 20 轮 Normal 和 MapReduce。第 2 个 App 是唯一具备 scheduling 资格的实例，全部 App 保持 8 个执行槽，用于验证 root 协调位于非提交进程时的分担。子进程回报实际 scheduling 配置，控制进程逐个核对。它保留每轮结果、checksum、每个新增进程贡献和资源归零断言，首个失败处停止；通过输出 `TASK_DISTRIBUTION PASS`。该模式没有 N=1 对照，不替代 D3 扩容验收；`TASK_SCALE` 的 `baseline_nodes` 明确当前比值的基准实例数。

`./target/release/kxed-task-orchestrator --datasource-partition`（T-DS）只运行 docker 放置，需要 `KXED_BENCH_DOCKER_NETFILTER_IMAGE`。`KXED_BENCH_TASK_DATABASE_URL` 的主机必须是 IPv4 字面量，因为规则按 IP 匹配；数据源容器要接在 `KXED_BENCH_DOCKER_NETWORK` 上，并分到固定 IP。三个 App 把 `tasks.storage.lease_duration` 设为 3s。进程 2 提交 8 个 handler，每个持有执行槽 6s，然后向同一数据源的外部账本追加一行；再提交 8 个只持有 1.5s、不写账本就返回的 handler，它们在切断生效之后、本机租约失效之前返回，终态提交在切断期间发出。账本是 SQL 表 `kxed_bench_task_ledger`，在 Redis/Valkey 上是列表键 `kxed-bench-ledger:{namespace}`，不按键去重。进程 2 开始执行后，控制进程在它的网络命名空间里双向丢弃到数据源端口的 TCP 包；Fabric 保持连通。等其余进程读到全部终态后恢复，此时切断已超过三个租期。判据如下：

1. 进程 2 在切断时至少持有一个在跑的 handler。
2. 每个被接管的 TaskId，旧 handler 的撤销时刻都早于新 handler 的开始时刻，时刻由各进程按同一内核时钟记录。
3. 旧 handler 在切断后没有走到副作用，恢复后也没有任何活动。
4. 每个 TaskId 恰好一行账本，写入方的 pid 与 attempt 等于终态里的值，被接管任务的账本行晚于旧 handler 撤销。
5. 进程 2 的 `kxed_task_storage_error_total{operation="renew"}` 大于 0，证明切断确实落到了它的 Task 存储。
6. 恢复后进程 2 不重启，再提交并读回 32 个 Task；过一个租期后重读终态，结果不变，迟到的续租、检查点与结算没有改写结果。
7. Fabric 重新汇合。
8. 不写账本的那批里，凡是切断期间在进程 2 上返回的 Task，终态都来自接管方（另一个 pid、更大的 attempt），恢复后进程 2 上不再有它们的活动。至少有一个这样的 Task 是场景前提，与第 1 条同类，不成立时判 harness 失败，不是框架判据。切断期间发出的终态提交在恢复后是否送达存储，客户端看不到，这一条只以终态作证据，缺口见[已知问题](KNOWN-ISSUES.md#缺少运行记录的验证项)。

通过时输出 `TASK_DATASOURCE_PARTITION PASS`，`TASK_DATASOURCE_PARTITION {...}` 行记录切断生效耗时、撤销滞后与最小接管间隔。PostgreSQL、MySQL、TiDB、Redis 与 Valkey 各运行一次。`cargo xtask reliability --only task-partition` 依次运行 `--partition` 与 `--datasource-partition`。

### 3.7 Event 分发、传播与监听者性能

`kxed-event-orchestrator` 启动同一 binary 的 N=1/2/4/8/10 个普通 `kxed::App`，每个进程固定 1 个 Tokio worker thread，主线程运行控制命令和发布 future，并声明两个独立的 `#[on]` 监听者。每个监听者验证完整载荷和唯一序号，只有完成回调才计入吞吐。载荷字段是 `Bytes`，CBOR 下按字节串编码，线上体积与标称载荷大小一致。Event 保持 bounded best-effort；`emit()` 返回成功不能证明远端或全部监听者收到，测试不重发失败的 publish。启动先核对 membership、连接数量和所有发布者的独立 Event 探针；连接建立早于准入状态传播，不能仅凭 socket 存在开始计时。

E 系列与 saturate 的 Event 驱动经 `kxed_event::EventService::emit` 直接发布，测的是 Event 分发与 Fabric 传播本身，不含应用写 `ctx.emit(..).await` 时 facade 多出的 future 装箱与 durable 订阅者查表；应用发布路径的成本由第 3.9 节的 S10 测量，与锚点的对照状态见第 1.1 节 S10 一行。

| 项目 | 固定负载与资源 | 通过条件 |
|---|---|---|
| E1 单发布者 | 每个 N 预热 128 个事件；64 B 和 1 KiB 载荷各 65,536 个事件，16 KiB 载荷 8,192 个事件；窗口 32，每种测 3 轮 | 每个进程的两个监听者都收到全部事件，重复、无效载荷和丢弃均为 0 |
| E2 多发布者 | 所有 App 同时发布 64 B 事件，每个发布者窗口 16；总数从 65,536 向下取整到 `16 × N` 的倍数，每种测 3 轮 | 每个监听者独立验证所有发布者的序号集合，不得用合计次数掩盖缺失监听者 |
| E3 慢监听者与容量 | 每个进程暂停第二个监听者，向第一个持续投递 512 个事件；分别使用 64 B 和 16 KiB 载荷 | 快监听者收到全部事件，慢监听者分别触发 item 或 byte 拒绝；释放后 `已处理 + drop = 期望回调数`，inflight bytes 归零 |
| E4 异常隔离 | 同一事件的一个监听者首次 panic，另一个正常；随后再发布一次 | 每个进程 panic 增加 1，健康监听者处理两次，发生过 panic 的监听者继续处理下一次 |
| E5 崩溃与重入 | N=2 中 SIGKILL 一个进程，存活进程处理 48 个事件，再启动替代进程 | 替代进程不重放离线期间的事件；成员和连接汇合后两个进程都处理新的 48 个事件 |
| E6 排空与资源 | 第二个监听者积压 64 个已接纳事件后退出每个 App | 每个监听者都完成 64 个回调，inflight bytes 归零，所有进程退出并回收；报告退出耗时 |
| E7 纯计算监听者 | N=1/2/4/8/10，单发布者窗口 32，预热 32 个事件后每轮发布 256 个，测 3 轮；每个进程的两个监听者各执行与 Task 相同的 4,000,000 次整数计算 | 每个监听者逐项验证结果与 sequence，checksum 和完成数准确，丢弃、重复、无效结果为 0；分别报告发布事件/s、完成计算/s、计算完成延迟、CPU 和 RSS |

`EVENT_RESULT` 同时输出尝试、接纳、拒绝、完成回调、每个监听者计数、Event/s、callback/s、传播 p50/p95/p99、CPU 和 RSS。`publisher_p50_us` 按首个进程的监听样本统计，`remote_p50_us` 按其余进程统计；单发布者时分别对应发布端与远端，多发布者时仅表示观察进程分组。每个事件广播到 N 个进程会产生 `2 × N` 个回调；callback/s 增长不等同于发布吞吐增长。`EVENT_MEDIAN` 汇总 3 轮中位 callback/s，不预设广播吞吐随 N 线性增长的门槛。

测量时间包含控制进程的有界窗口调度、IPC 和等待全部监听者完成，因此是该驱动负载的端到端吞吐。App 内的等待命令只在监听者计数达到窗口目标或出现无效、重复回调时被唤醒；逐回调唤醒会让主线程在 1 vCPU 上抢占 Tokio worker，测到的是驱动而不是 Event。传播延迟从构造事件前的同宿主 Unix 时间算到监听者接收，不含之后的载荷校验耗时；CPU 包含完整校验和监听账本。CPU 和 RSS 合计只含 App，RSS 是生命周期峰值；控制进程另计。健康负载不故意填满队列，E3 独立记录过载损失。进程重启不证明网络分区或可靠投递；必须重试的业务落库使用持久 Task。

E7 与 D1/D2 复用 `benchmark/src/cpu.rs` 的计算内核，每次计算分 64 段协作让出 Tokio 执行权，没有 sleep、业务数据库访问或额外计算线程。预期结果在计时窗口外生成，监听者完成计算并核验后才计数。`completion_p50_us`、`completion_p95_us`、`completion_p99_us` 包含排队、传播和计算；传播延迟仍单独报告。Event 是广播，256 个事件在 N 个进程上触发 `512 × N` 次计算；Task 的 512 次计算由 N 个进程分担。两者的总工作量不同，不能用相同发布数或 callback 数直接比较扩容倍数。

### 3.8 实例放置与单实例基线

全部 benchmark binary 只接受 release 构建，debug 构建启动即以退出码 2 结束。多进程 binary 通过 `KXED_BENCH_LAUNCHER` 选择实例放置：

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
- binary 分发之后、第一项测量之前，在全部测试机与控制机上清一次页缓存（Linux 上 `sync; echo 3 > /proc/sys/vm/drop_caches`），之后各项不再清。刚写入磁盘的 binary 直接从页缓存执行时，c7gd.medium 上的 iTLB 缺失是重新读入后的 3 到 4 倍，同一 binary 的完成数相差约 2%（[HTTP 公共路径记录](verification/2026-10-08-aws-http-path.md#页缓存与-itlb)）。`benchmark/aws/run.sh` 的 `push-bin` 结束时执行这一步。`d12a3841` 起的 ssh 放置记录按这一前提测量，此前的记录没有这一步，跨记录对比含这一差异。

参考环境上满足这些前提的脚本见 [benchmark/aws](../benchmark/aws/README.md)。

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
| S25 | HTTP 请求体 | keep-alive 连接上一次 `POST /ingest`，请求体是 4096 B 的 JSON（`Content-Type: application/json`），handler 读完整个请求体并校验长度后返回 `ok`；校验同 S3。kxed 的请求体经第 2.1 节的在途请求体预算逐帧计量并在请求结束时归还 | 16 | 同一 handler 的裸 `axum::serve` |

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

基线来自 2026-09-29 AWS c7gd.medium 10 台 ssh 放置的一次运行（[记录](verification/2026-09-29-surfaces-aws.md)）。各 revision 是否达到下表门槛只记在 [第 1.1 节](#11-证据边界)：最近一次全部性能面的多机运行是 `e3868034`，最近一次定向复测是 `fac7c6e6`（S4、S9、S13、S15、S16），最近一次覆盖不需要外部数据库的 16 个面的定向复测是 `c0474457`。N=1 下限取基线的 80%，覆盖同型号实例之间与轮次之间的波动。S18 的三轮 N=1 在 17,802/s 到 22,290/s 之间，下限取基线的约 70%。

倍率下限取 9.0，低于实测最小值 9.62。S6 与 S18 例外：

- S6 每条消息扇出到 16 条连接，N=10 时 kxed 与 axum 对照同样只到 8.00 与 7.45，下限取 7.0。
- S18 的全部进程共用一个 `appendfsync always` 的 Redis，N=10 时 fred 对照同样只到 3.35，倍率反映的是外部服务上限，下限取 3.0。

本机与 docker 放置的倍率受回环与核数约束，这些门槛只在 ssh 放置下判定，其余吞吐、倍率与 p99 按验收记录中的实测值报告。

S24 另有每事件成本上限，由 `benchmark/src/bin/surfaces/budgets.rs` 判定。判定值是 N=1 kxed 各轮 worker 报告值的中位数，逐项输出 `SURFACE_BUDGET`。服务端耗时从 `LivecellRuntime::decode_command` 解码开始，经 `LivecellRuntime::handle_decoded`（含回执编码）结束，含导航重挂、列表取数、逐行权限与整页渲染，不含 WebSocket 帧收发；它是 16 条客户端并发时的平均值，包含排队等 CPU 的时间。字节是编码后回执的长度。每次事件都改变查询，列表页把查询写回 URL，runtime 导航到新 page 并回送整页 HTML，所以三种事件的回执大小相近，都约 70.7 KB。S24 引入时（`fafbe8fc`）回执约 97 KB，到 `de6dbb69` 降到约 70.7 KB，此后各次记录在 70,663 至 70,916 B 之间。`845ef55f..de6dbb69` 区间内改动 SDUI 与 Fly 渲染输出的候选有 `ec077847`（删除 inline 资产）、`73fdce86`（模板改写到 Alpine CSP 子集）与 `beb53d1c`、`68c8631f`（内置文案改为目录），没有逐提交测量，具体来自哪一次为 UNKNOWN。

| 项 | 上限 | 基线（3 次中位数） | 判定范围 |
|---|---|---|---|
| 排序服务端耗时 | 10,500µs | 5,515µs（5,366-5,712） | 本机放置、校准画像 |
| 翻页服务端耗时 | 10,500µs | 5,483µs（5,350-5,697） | 本机放置、校准画像 |
| 筛选服务端耗时 | 10,500µs | 5,496µs（5,345-5,764） | 本机放置、校准画像 |
| 排序回执字节 | 77,700 B | 70,673 B | 任何放置 |
| 翻页回执字节 | 78,000 B | 70,916 B | 任何放置 |
| 筛选回执字节 | 77,800 B | 70,700 B | 任何放置 |

耗时基线是本机 macOS（Mac17,6，18 逻辑核）上按 `decode_command` 加 `handle_decoded` 计时的连续 3 次 `MALLOC_ARENA_MAX=2 kxed-surfaces S24`（[`82389240` 校准记录](verification/2026-10-09-82389240-s24-s25-calibration.md)），每次的 `SURFACE_BUDGET` 已是 3 轮中位数，表中取 3 次的中位数，括号内是 3 次的范围；3 次都在 1 分钟负载 35 至 41 下运行。按下面的 2 倍规则，三项会放宽到 11,000 至 11,500µs；它们比旧路径基线高约 6%，而新路径少一次整条回执克隆，差额来自负载而不是代码，所以上限保持 10,500µs，放宽要等低负载下的干净 HEAD 样本。字节基线与旧路径耗时基线来自最近 3 份工作区干净的 verify-all 记录里 `bench` 阶段的 `kxed-surfaces` N=1 输出（旧路径耗时 5,214、5,206、5,194µs）：[`ca70bcb7`](verification/2026-10-08-ca70bcb7-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md)、[`5acc4b23`](verification/2026-10-08-5acc4b23-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) 与 [`d12a3841`](verification/2026-10-08-d12a3841-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md)，字节列取这 3 份的中位数；`82389240` 校准的 3 次回执为 71,146、71,389、71,172 B，比字节基线大约 0.7%，在上限内。更早的 `de6dbb69` 与 `e3868034` 字节相同，耗时为 5,300 至 5,990µs。上一版上限按引入时 `fafbe8fc` 的 3 次（耗时约 9,000µs、回执约 97 KB，[记录](verification/2026-10-03-s24-local.md)）定为耗时 18,000µs、字节 106,500 至 106,800 B；回执降到 70.7 KB 后这组上限是实测的 3.4 倍与 1.5 倍，拦不住列表页渲染的回退，所以按同一口径重定。

10,500µs 的耗时上限最初在旧测量路径上取得：先调用 `LivecellRuntime::handle`，再单独调用 `encode_response`，多一次整条回执的克隆。改为 `decode_command` 加 `handle_decoded` 后的 3 次新路径样本是上表的耗时基线，上限是它的 1.9 倍。

- 字节由渲染结果决定，与硬件无关，上限取基线加 10%，任何放置都判定。回执超限说明列表页渲染或导航回执变大了。
- 耗时上限取基线的 2 倍，向上取到 500µs；新路径基线在高负载下测得，按上文的理由上限保持 10,500µs（基线的 1.9 倍）。引入时的基线在 1 分钟负载 40-51 的主机上测得，3 次相差约 40%；上面 5 份 verify-all 的耗时最多相差约 16%（5,157 至 5,990µs），2 倍仍覆盖共享主机的负载波动。
- 耗时上限是校准画像上的绝对值，只在本机放置、画像与校准画像一致时判定。校准画像是 macOS、arm64、机型 `Mac17,6`（Apple M5 Max）、18 逻辑核，取自 `kxed-surfaces` 输出的 `SURFACES_HOST` 行（机型来自 macOS `sysctl hw.model` 或 Linux DMI `product_name`，核数来自 `available_parallelism`），定义在 `budgets.rs` 的 `TIME_REFERENCE`；操作系统、架构、机型或核数任一项不同都记 UNKNOWN，同为 Apple Silicon 的其他机型也一样。换校准主机时按本节口径重测基线并同时改这个常量。AWS c7gd.medium 上 `e3868034` 有一次 S24 实测（[记录](verification/2026-10-07-aws-e386.md)）：N=1 143/s、N=10 倍率 9.93，回执 70,663 至 70,902 B，在字节上限内；服务端耗时在两档之间跳变，登记在[已知问题](KNOWN-ISSUES.md)的「S24 在 AWS 1 vCPU 上的服务端耗时」一行。S24 没有 AWS N=1 下限，不在上面的下限表里。

S16 用同一机制守卫事件往返的回退，判定值同样是 N=1 kxed 各轮的中位数：

| 项 | 上限 | 依据 | 判定范围 |
|---|---|---|---|
| 每操作进程 CPU（`cpu_us_per_op`） | 72.6µs | 回退期间的 revision 为 86.6 至 88.1µs；工作区干净的 `87ebe624` 连续 3 次 perf-smoke 为 60.85、69.23、59.20µs，中位数 60.85µs（[校准记录](verification/2026-10-09-87ebe624-perf-smoke-calibration.md#s16-预算)） | 本机放置、校准画像 |
| 每事件回执字节（`morph_bytes_per_event`） | 359 B | 全部 revision 为 326 至 327 B，上限取加 10% | 任何放置 |

每操作 CPU 是测量窗口内的进程 CPU 除以完成数，S16 的客户端在同一进程，所以含客户端收发帧。主机重负载时这个值会升高：`ba54b834` 在 verify-all 的 release 阶段（1 分钟 load average 15 以上，含其他会话的编译）测得 75.09µs，同一 revision 在 load average 13 左右单独运行 3 次为 66.4、63.5、64.4µs，`20c8bb35` 同条件为 66.1、65.7、68.4µs。perf-smoke 因此在 S16 预算首次 FAIL 时只复跑 S16 一次，以复跑结果判定；回退期间的 86.6µs 一级两次都会超限。上限取实测中位数 60.85µs 与回退下沿 86.6µs 的几何中点（约 72.6µs），是基线的约 1.19 倍。

72.6µs 放过 `4a0a9df6` 的 71.1µs 那一级。要拦它上限就得低于 71.1µs，而 `87ebe624` 校准的第 2 次在主机负载下（同一次的 S10 过载恢复首轮也失败）已测到 69.23µs，离 71.1µs 不到 3%；上限压到这一带，负载就会让首轮与复跑都超限，复跑口径救不回来。这一级回退只能靠 [已知问题](KNOWN-ISSUES.md) 的 `livecell-s16-residual-cost` 与 AWS 参考环境的 S16 N=1 下限发现，冒烟拦的是 86.6µs 一级，以及比基线高约 19% 以上的回退。上面 `ba54b834` 在重负载下的 75.09µs 一级会让首轮超限，verify-all 的 release 阶段因此更可能出现 `INFO rerun S16`，由复跑判定。

回退区间的二分数据见 [2026-10-06 `cc4cbfa9` 记录](verification/2026-10-06-cc4cbfa9-local.md)，上述负载样本与复跑口径见 [perf-smoke 校准记录](verification/2026-10-07-a7edde7c-perf-smoke-calibration.md)。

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

空闲 RSS 与每条空闲 WebSocket 的 RSS 增量这两项的上限按 macOS `phys_footprint` 口径设定，只在 macOS 上判定。Linux 上同一测量取 `/proc/self/statm` 的 RSS，包含共享库常驻页，与 `phys_footprint` 不可比，这两项只报告，其余三项照常判定：2026-10-02 `cb9cede9` 在 AWS 控制机上 kxed 空闲 RSS 23.9 MB，axum 对照 9.1 MB（[记录](verification/2026-10-02-aws-cb9c.md)）；2026-10-04 `65070a3a` 在 OrbStack Linux 容器里 kxed 空闲 RSS 26.4 至 26.6 MB，每连接 151 KB，axum 对照 9.8 MB（[记录](verification/2026-10-04-65070a3a-linux.md)）。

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

基线是 2026-09-30 AWS 10 台 c7gd.medium 上 `0a5057d6` 的一次 2 小时运行（[记录](verification/2026-09-30-soak-aws.md)）。各面最后四分之一的 RSS 峰值与第二个四分之一相差不超过 0.1 MiB，p99 中位数除 S11 外不变，S11 从 10.6ms 到 11.1ms。110 个进程停服后都回到建服前的 9 个描述符与 2 个线程。漂移上限与余量不是从本次数据收紧得到的，而是泄漏与发送落后的判定线：2 小时内 10% 的 RSS 增长或 p99 翻倍都应报告。

构建成本不属于该命令：在独立的 `CARGO_TARGET_DIR` 中冷编译 `kxed-example-hello` 的 release，再 touch 入口重编一次，报告两次墙钟耗时与二进制大小。

S22 测 browser runtime，命令为 `kxed-livecell-browser`。它启动 headless Chrome，经 DevTools 协议打开一个 Livecell 计数器页，同一 profile 连续加载 3 次，第一次是冷缓存。每次加载报告 `livecell:connected` 与 DOMContentLoaded 相对导航起点的时间，以及 Resource Timing 给出的 runtime.js 传输与解码字节。随后在页面里执行 50 次预热和 1000 次点击。每次点击前随机等待 0 至 17ms，使点击均匀落在帧内各相位。报告点击到计数文本在 DOM 中变为预期值的延迟，以及 `kxed:morph.updating` 到 `kxed:morph.updated` 的 morph 耗时。runtime 在下一个动画帧提交 morph，所以 DOM 延迟包含最多一帧的对齐等待；有 vsync 时浏览器只在帧边界绘制，立即写入 DOM 也要等到同一帧才可见。对照是同一页面对 axum WebSocket echo 的 64B 往返。每次点击都得到预期值、没有 `livecell:error` 且浏览器正常退出，判定 PASS；延迟与体积只报告。`KXED_BROWSER_CHROME` 指定浏览器可执行文件。

S22 的体积与 morph 耗时在功能门禁 `browser-regression`（`plugins/livecell/engine/e2e/interactions.test.mjs`）里有固定预算：未压缩 `plugins/livecell/engine/assets/runtime.js` 不超过 122,880 B（120 KiB），计数页 200 次点击的 morph p99 不超过 4ms。页面另加载 vendor 的 Alpine CSP 构建与 Morph，两者是上游发布物，不计入 runtime 预算。Alpine CSP 构建每次求值都重新解析表达式，morph 预算的余量以 `browser-regression` 的实测为准。体积是产物文件的字节数，可用 `wc -c plugins/livecell/engine/assets/runtime.js` 取得，与测试里 `readFileSync(...).length` 一致。实测字节数与 morph p99 属于运行结果，保存在验收记录（首次基线见[记录](verification/2026-09-29-browser-local.md)），本文不维护。体积预算是产物的回归线，逼近时先检查 runtime 的改动，有产品依据才调整预算；morph 预算覆盖 debug 构建与不同机器的抖动，远低于一帧 16.7ms。

### 3.10 perf-smoke

`cargo xtask perf-smoke` 是本机可判定的短时性能冒烟，是 `cargo xtask release` 的最后一步，也可以单独运行；它不进日常 gate。它以 release 构建 `kxed-gates` 与 `kxed-surfaces`，依次运行 3 次 `kxed-gates --single-process`、一次 `kxed-gates --channel-control 16384 32`（第 3.1 节的通道对照，只取 16KiB、窗口 32 这一组，每轮 500ms、3 轮交替），以及 N=1 下的 S1、S2、S3、S4、S5、S7、S9、S10、S13、S15、S16、S25（每面 2 s、3 次），全程约 14 分钟。

`kxed-gates` 失败时把每条失败分两类打印：吞吐与时延的数值门槛（B1、B3 下限，B4 `Busy` 时延，F1、F1d、F2、F3 吞吐下限，F2 到期时延，基线回退）打 `FAIL_RATE`；结果、计数、顺序与准入不对（B2、B4 信用、B4b、已取消的延时 Task 被执行、完成数或校验和不符、MapReduce 顺序与在途上限、framework 指标计数、存储错误、容量 sweep）打 `FAIL_CONTRACT`。冒烟只对 `FAIL_RATE` 按 3 次中多数通过判定，与 B 系列比值取 3 次中位数同一口径：主机瞬时停顿只拖垮一次，稳定的吞吐回退每次都失败。`FAIL_CONTRACT` 出现一次即 FAIL，竞态类缺陷可能 3 次里只现一次，不能表决掉；非零退出却没有任何分类行（崩溃、被杀）也按合同失败处理。放宽为多数通过的样本（`ba54b834` 的一轮 F2 cancel 988/s，其余两次 4,505 与 5,932/s）见 [perf-smoke 校准记录](verification/2026-10-07-a7edde7c-perf-smoke-calibration.md)；稳定回退在放宽后仍判 FAIL 的样本反例与状态见第 1.1 节的 [perf-smoke 拦截能力的反例](#perf-smoke-拦截能力的反例)。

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

比值越大说明 kxed 越慢。上限定义在 `tools/xtask/src/perf_smoke/verdict.rs`，取校准画像主机上工作区干净的 `0c223554` 连续 3 次 perf-smoke，并与上一锚点 `87ebe624` 同机交替对照，按来源分四类：

- B2、S2-16K、S4-plain、S5 按 3 次中位数乘 1.5 收紧；B3、F1d、S10、S15 按中位数乘 1.5 放宽，S3 按 3 次最大值乘 1.5 放宽。放宽的 5 项在锚点对照里比 `87ebe624` 低或高 5% 以内，只有 S15 高 10.1%，已在第 1.1 节归属 CBOR 并接受。S5 的 kxed 与 axum 对照都用 8 KiB 读缓冲（第 3.9 节）。
- B1、F1、S9、S13 按中位数规则会收紧到 `87ebe624` 校准自身的单次值之下（B1 0.0237 低于 0.0325，F1 0.715 低于已知的 0.7204，S9 1.752 低于 1.7869，S13 0.254 低于 0.3147）。这四项都按 B0 归一，`0c223554` 的 3 次 B0 偏低，差来自 B0 而不是代码，所以不按 `0c223554` 重定：B1、F1、S13 保持原上限，S9 按下面 S2、S3 的口径取 `87ebe624` 3 次的最大值乘 1.5。
- S1、S7 按中位数规则会放宽（9.284、1.663），两项不受 CBOR 影响、没有进锚点对照，按下面的重定规则保持原上限。S25 按中位数规则会放宽到 1.634，锚点对照里比 `87ebe624` 高 6.6%，同轮 kxed S25 吞吐反而高 6.8%，3 次 perf-smoke 都在原上限内，不放宽。
- S2 取 3 次最大值乘 1.5，按下面的理由保持引入时（基于 `20c8bb35` 的工作区）的值，上限就是离群值 1.0764 乘 1.5。S2 与 S3 不取中位数，因为两者都出现过单次负载离群（S2 1.0764、S3 1.6169），中位数乘 1.5 会让这类单次 perf-smoke 误报。S3 取 `0c223554` 3 次的最大值 1.2888 乘 1.5，比离群值 1.6169 高约 20%。S9 同样有单次离群（锚点对照里 `87ebe624` 第 4 轮的 2.3673），取 `87ebe624` 3 次的最大值 1.787 乘 1.5，即 2.681。每一项的上限都至少比已知单次样本高 10%，`tools/xtask/src/perf_smoke/tests/mod.rs` 按这个余量核对。

各次原始值、中位数、锚点对照与负载条件见 [2026-10-10 校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md)，上一轮见 [`87ebe624` 校准记录](verification/2026-10-09-87ebe624-perf-smoke-calibration.md)。

校准画像是校准记录里的主机：macOS、arm64、机型 `Mac17,6`（Apple M5 Max）、18 逻辑核。冒烟从 `kxed-surfaces` 输出的 `SURFACES_HOST` 行读画像（机型取自 macOS `sysctl hw.model` 或 Linux DMI `product_name`，核数取自 `available_parallelism`），在判定明细的第一行记 `INFO machine profile`，与 `tools/xtask/src/perf_smoke/profile.rs` 的 `CALIBRATED` 比对。受画像约束的项有三类：S9、S13 的 B0 归一比值由冒烟按 `CALIBRATED` 核对，第 3.9 节 S16 的每操作 CPU 与 S24 的三项服务端耗时由 `kxed-surfaces` 按 `budgets.rs` 的 `TIME_REFERENCE` 核对，两个常量取同一台主机。操作系统、架构、机型或核数任一项不同时，这些项记 UNKNOWN（明细里写实测值，不与上限比较），其余同轮对照比值、S16 回执字节与全部合同项照常判 PASS 或 FAIL；缺 `SURFACES_HOST` 行说明两个 bench binary 不是同一版本，记 FAIL。换校准主机时重跑本节的 3 次校准，同时改这两个常量与校准记录。

B 系列单次之间相差 30% 至 39%，所以冒烟对 B 系列与 F1、F1d 也取 3 次中位数再比较，与上限的取法一致。S 系列只在每次运行内部取 3 轮中位数，每次 perf-smoke 按单次运行判定，比值超限不复跑；已知的单次负载样本因此必须落在上限之内，`tools/xtask/src/perf_smoke/tests/mod.rs` 用各项已知的单次最大值对照上限，样本取自 perf-smoke 校准、verify-all 与锚点对照记录，包括单独运行 `kxed-surfaces` 的锚点对照（[`0c223554` 锚点对照](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md#锚点对照)里 HEAD 的 S2-16K 1.9410、S10 1.5966、S15 3.3294、S25 1.3822，两侧 S9 的最大值是 `87ebe624` 第 4 轮的 2.3673，HEAD 一侧最大为 2.1658）。同一对照第 6 轮 HEAD 的 S10 为 2.5898，那一次 kxed S10 吞吐是 12 次里最高的 773,342/s，tokio 对照却从约 0.9M/s 跳到 2.0M/s，是对照一侧的离群，没有收为样本；同样的对照离群出现在单次 perf-smoke 里会判 S10 FAIL，这时按 S3 的做法先看同一次其他面与负载，再在空闲主机上重跑整轮。

重定规则：如果每次都在新 HEAD 上按中位数乘 1.5 重定，每轮几个百分点的变慢都会被吸收进上限，多轮之后累计回退超过 1.5 倍余量也不会判 FAIL。所以收紧可以直接按干净 HEAD 的 3 次运行重定，但不收紧到已知单次负载样本之下；放宽某一项之前，要在同一台机器上把 HEAD 与锚点 revision `0c223554` 交替运行该项。HEAD 该项比锚点高 5% 以内时可以放宽；高过 5% 时先在第 1.1 节登记这项变慢与归属，再放宽。锚点只在登记过的变慢被接受之后改到新的干净 revision，并写进校准记录；`0c223554` 是 CBOR 成本被接受后的锚点，此前为 `87ebe624`。

F1d 的提交受 fsync 支配，按 B0 归一会把磁盘与 CPU 混在一起，所以按同一次运行的 F1 内存 Task 归一，比值只反映 SQLite 持久路径相对内存路径的额外成本，Task 核心的变化同时作用于分子与分母。`0c223554` 校准中位数 65.95（`87ebe624` 为 51.27），锚点对照里与 `87ebe624` 同机交替的中位数为 58.25 对 59.22，差来自主机负载而不是代码；上限 98.9 是中位数乘 1.5，F1d 吞吐降一半时比值约 132，会被拦下，逐段 2% 的累积回退拦不住。

S4 与 S13 在 AWS 参考环境上都出现过低于 N=1 下限的回退，S9 的 N=1 离下限只剩约 1%（第 1.1 节），冒烟给它们各加一个本机比值：

- S4-plain 为 1.588，取 `0c223554` 3 次 perf-smoke（1.059、1.096、1.049）的中位数 1.0589 乘 1.5；锚点对照里与 `87ebe624` 的中位数为 1.0683 对 1.0710。此前 [`ce0ccf10` 校准](verification/2026-10-08-ce0ccf10-perf-smoke-calibration.md)中位数 1.1128，`87ebe624` 的 3 次为 1.145、1.146、1.099，`de6dbb69`、`e3868034`、`ca70bcb7` 三份 verify-all 的 `bench` 阶段为 1.301、1.178、1.147，都在上限内。分子分母是同一 App 的同一 HTTP 接入，比值只反映 session 读取、认证记录复查与路径授权这条链的成本。本机 18 核上这个比值为 0.86 至 1.30，AWS 1 vCPU 上为 3.16 至 3.34（[`ca70bcb7` 记录](verification/2026-10-08-aws-ca70.md#s4-仍低于下限)）：本机放置的 CPU 有很大一部分花在同进程的客户端上，鉴权链的成本被稀释。`e3868034` 与 `ca70bcb7` 在 AWS 上都低于 S4 下限，本机比值却都在上限内，所以冒烟拦不住那一级回退，也测不到 Graviton3 上随代码量出现的前端停顿；它拦的是鉴权链成本成倍增长的回退。
- S13 为 0.421，取 `87ebe624` 3 次 perf-smoke 的 B0 / S13：0.281、0.315、0.238，中位数 0.281 乘 1.5；此前三份 verify-all 记录为 0.274、0.306、0.311。`0c223554` 的 3 次为 0.161、0.170、0.208。B0 是单线程往返，比多客户端的面更受主机负载影响：锚点对照里 HEAD 一侧的 B0 中位数是 `87ebe624` 一侧的 0.71 倍，代码没有改过的 B0 也降了这么多。按中位数规则收紧会把 `87ebe624` 自身的单次值判 FAIL，所以保持 0.421。S13 没有对照实现，按 B0 归一：两者在不同进程里测，B0 是单线程往返，S13 用 16 条客户端，比值随核数变化，不在校准画像上时记 UNKNOWN。AWS 上 `e3868034` 比 `cb9cede9` 慢约 10% 的那一级在本机三次记录里看不出来（0.306 与 0.311）。拦截灵敏度随同一次运行的 B0 漂移，比值的基数越低，吞吐要降得越多才会超过 0.421：按 `87ebe624` 的中位数 0.281 计，Resident 本机调用慢到原来约 67% 以下判 FAIL；按 `0c223554` 的中位数 0.170 计约为 40%；按 [`0c223554` 校准记录](verification/2026-10-10-0b0f491c-perf-cbor-calibration.md#锚点对照)里 `0b0f491c` 一侧的 6 轮中位数 0.1517 计约为 36%。B0 偏低的运行里，吞吐降到一半的回退也拦不住。
- S9 为 2.681，按 S13 同样的 B0 归一。上限取 `87ebe624` 3 次 perf-smoke 的比值 1.513、1.787、1.579 的最大值 1.787 乘 1.5；`0c223554` 的 3 次为 0.878、1.168、1.233，理由同 S13 不按它重定。锚点对照里 `87ebe624` 第 4 轮的单次 S9 为 2.3673：那一轮按单次 B0 归一，B0 为 131,500/s，B0 越高比值越大；上限比它高约 13%，负载较轻、B0 偏高的单次 perf-smoke 不会因此误报。verify-all `bench` 阶段单次 `kxed-gates` 口径下的比值（`ca70bcb7`、`5acc4b23`、`d12a3841` 为 1.533、1.542、1.491）与它同一量级，但不是 3 次中位数口径，不用来定冒烟上限。拦截灵敏度与 S13 一样随 B0 漂移：按 `87ebe624` 的中位数 1.579 或第 35 轮工作区 6 轮的中位数 1.5554 计，Presence push 与 route 慢到原来约 58% 至 59% 以下判 FAIL；按 `0c223554` 的中位数 1.168 计约为 44%，按第 35 轮工作区单次 perf-smoke 的 1.1222 计约为 42%。AWS 上离下限 1% 的余量本机守不住，只能靠 AWS 复测。这个上限由 `929b16fe` 从 2.369 放宽而来，放宽之后补做了与锚点 `0c223554` 的同机交替：[第 35 轮锚点对照](verification/2026-10-10-46e22bdb-r35-perf-s9-s10-anchor.md)里 B0 归一比值慢 3.7%、吞吐低 2.0%，都在 5% 以内，同一工作区的 perf-smoke 在 2.681 上 PASS。

S25 守 HTTP 在途请求体预算这条热路径：S3 到 S4 的请求都不带请求体，预算的逐帧计量与归还只在带请求体的请求上运行。分子分母是同一 handler，axum 对照没有这项预算，比值含 kxed 公共 HTTP 路径与请求体计量两部分；S3 同轮给出前者，两者同时升高说明是公共路径，只有 S25 升高说明是请求体路径。上限 1.576 是引入时 `83b2a9db` 工作区的中位数 1.0510 乘 1.5（[校准记录](verification/2026-10-08-83b2a9db-s25-calibration.md)）。`87ebe624` 的 3 次为 1.161、1.083、0.996，`0c223554` 的 3 次为 1.163、1.086、1.090，中位数规则会放宽到 1.634。[`82389240` 的同机交替](verification/2026-10-09-82389240-s24-s25-calibration.md#s3-与-s25-锚点对照)里工作区比 `87ebe624` 与 `6366f964` 高 4.9% 与 3.8%，在 5% 以内，记为测量波动，同轮 S3 不高于两者；`0c223554` 的锚点对照里 HEAD 高 6.6%，但同轮 kxed S25 吞吐中位数反而高 6.8%、S3 不高于锚点，单个 revision 6 次之内的离散（0.70 至 1.38）大于差值；3 次 perf-smoke 都在 1.576 之内，所以不放宽，也不在第 1.1 节登记变慢。

S2 与 S2-16K 的取值与已有记录一致：

- S2-16K 为 2.303（`0c223554` 中位数 1.5353 乘 1.5；引入时中位数 1.5621，`87ebe624` 中位数 1.5806，锚点对照里两者中位数为 1.5706 对 1.5658）。[2026-10-06 `3d7190e5` 记录](verification/2026-10-06-d841b260-perf-local.md)中同一组通道对照的 Fabric / TCP 为 0.62 至 0.64，即本比值 1.56 至 1.61。Fabric 加密前约为 1.0，加密已让它升到约 1.6，这一回退登记在 [已知问题](KNOWN-ISSUES.md) 的 `fabric-noise-large-payload`；上限在它之上，拦的是再一次同量级（往返速率再降到 0.67 倍左右）或更大的回退。两种路径在同一进程里交替运行，主机负载同时作用于两边。
- S2 为 1.615（最大值 1.0764 乘 1.5）。[2026-10-04 `43b2dbe8` 记录](verification/2026-10-04-43b2dbe8-local.md)的 N=1 裸 TCP / kxed 为 0.636，加密前的 [`629ed117`](verification/2026-10-03-629ed117-local.md) 为 0.577，64B 载荷上加密只让这个比值升了约 10%；S2 守的是 Fabric 会话层与 Reply lane 的大幅回退，不守 64B 的加密成本。64B 的单轮比值在同一时段内相差到 1.65 倍，按中位数乘 1.5（1.019）定上限时，3 次里的第 2 次 1.0764 已经超过，单次 perf-smoke 约每 3 次误报 1 次；所以 S2 取 3 次最大值乘 1.5。上限由离群值 1.0764 决定，按典型值换算拦截能力：[校准记录](verification/2026-10-07-a7edde7c-perf-smoke-calibration.md)与 [`de6dbb69` verify-all](verification/2026-10-07-de6dbb69-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) 的 7 个 S2 样本为 0.5582 至 1.0764，中位数 0.6630，除离群值外都在 0.56 至 0.71 之间；kxed 的 64B 往返速率要降到原来的约 0.41 倍（按样本区间为 0.35 至 0.44 倍）才判 FAIL，降到一半的回退拦不住。`87ebe624` 校准的 3 次为 0.6048、0.5884、0.6555，最大值乘 1.5 只有 0.983，低于已知离群值 1.0764，按它收紧会重现上述误报，所以 S2 保持 1.615。

任一比值超过上限、任一项没有测到、任一次 `kxed-gates --single-process` 出现 `FAIL_CONTRACT` 或没有分类的失败、3 次中至少 2 次出现 `FAIL_RATE`、通道对照非零退出、`kxed-surfaces` 没有打印 `SURFACES PASS` 或缺 `SURFACES_HOST` 行时输出 `PERF_SMOKE FAIL` 并以非零退出，错误信息逐项列出未通过的原因；没有失败、但因不在校准画像上而有 S9、S13 或 S16 每操作 CPU 记 UNKNOWN 时输出 `PERF_SMOKE UNKNOWN` 并以非零退出，错误信息列出未判定的项；全部判定通过才输出 `PERF_SMOKE PASS`。画像一行、每个比值的实测与上限、S16 每项预算的中位数与上限、每次 `kxed-gates` 的结局与每一行 `INFO rerun` 都由 `cargo xtask verify-all` 写进记录的「perf-smoke 明细」，通过时也写，跨 revision 可以对照趋势。冒烟会清除 `KXED_BENCH_BASELINE`、`KXED_BENCH_RECORD` 与 `KXED_BENCH_BASELINE_TOLERANCE`，不读写历史记录。

perf-smoke 只发现较大的回退，宽松上限放过 30% 至 50% 以内的变化，S2 放过约 59% 以内的变化；S9 与 S13 按 B0 归一，放过的比值升幅随同一次运行的 B0 在约 50%（B0 偏高）到约 180%（B0 偏低）之间漂移，换算见上面这两项。上限以 Fabric 加密之后的状态为基线，拦的是在此之上的再一次回退，不是回到加密前的水平。冒烟内只有默认 SQLite 的持久 Task（F1d）；PostgreSQL、MySQL、TiDB、Redis 与 Valkey 的提交路径不在冒烟内，MySQL group commit 的 N=1 吞吐见 [已知问题](KNOWN-ISSUES.md) 的 `task-mysql-group-commit-throughput`，由第 3.6 节的门禁覆盖。S6、S8、S11、S17、S19、S20、S24 不在冒烟内，它们与 S4、S9、S13 一起由 `verify-all` 的 `bench` 阶段在本机放置下运行（第 1.1 节），判定第 3.9 节里本机可判的部分：正确性、过载与恢复、S20 与 S24 的预算；N=1 下限按 AWS 参考环境校准，本机在 verify-all 记录里单列 `kxed-surfaces N=1 floors` 一行 UNKNOWN；S12、S12b、S18、S23 需要测试服务，只在完整门禁里运行。绝对吞吐与多进程扩容仍以第 3.1 至 3.9 节的门禁与 AWS 参考环境为准。

#### 1 vCPU 容器冒烟

上面的上限按本机 18 核校准，拦不住只在 AWS 1 vCPU 上出现的那一级回退：S4 在 AWS 上降到 `cb9cede9` 的 0.68 倍、S13 慢约 10%、轻量 dispatch 降到 0.75 倍时，本机比值都在上限内（第 1.1 节、[已知问题](KNOWN-ISSUES.md) 的 `dispatch-1vcpu-regression`）。[1 vCPU 容器二分](verification/2026-10-07-perf-1vcpu-bisect.md)表明，Linux 容器限 1 个 CPU 能复现这类回退的方向（S4 0.88 倍、S13 0.90 倍）。`cargo xtask perf-smoke --one-vcpu` 是这一口径的可选步骤，不进 gate、release 与 verify-all，用途是在不跑 AWS 的轮次里提前发现这一级回退：

```bash
KXED_BENCH_DOCKER_IMAGE=<本地 Linux 镜像> cargo xtask perf-smoke --one-vcpu
```

- 前置：Docker 或 OrbStack，`KXED_BENCH_DOCKER_IMAGE` 指向本地已有的 Linux 镜像（与第 3.8 节 docker 放置同一个变量），镜像里有 rustup 与 `rust-toolchain.toml` 固定的 rustc；缺变量或镜像不在本地时直接失败。
- 构建：macOS 产物不能在 Linux 容器里运行，xtask 先起一个不限核的容器，把仓库挂到 `/src`，在 named volume `kxed-perf-smoke-target`（`CARGO_TARGET_DIR=/target`）与 `kxed-perf-smoke-cargo`（`CARGO_HOME=/cargo`）里构建 `kxed-gates` 与 `kxed-surfaces`，不碰本机 `target/`。
- 测量：每个 bench 进程在 `docker run --cpus 1 --cpuset-cpus 1` 的容器里运行，客户端、被测进程与对照实现共用这一个 CPU，与二分记录的限核方式相同；运行内容与本机冒烟相同（3 次 `kxed-gates --single-process`、通道对照与同一组 N=1 性能面），环境变量经 `docker run -e` 传入。S16 的每操作 CPU 在 Linux 上为 UNKNOWN，容器里只守回执字节。
- 判定：`FAIL_CONTRACT`、`SURFACES PASS` 与 S16 预算的判法与本机冒烟相同，`FAIL_RATE` 只记 `INFO`（`kxed-gates` 的绝对速率门槛按多核主机定）；比值对照 `tools/xtask/src/perf_smoke/verdict.rs` 的 `ONE_VCPU_CEILINGS`。容器里的比值与 18 核不可比，这张表须在容器内单独校准；表为空时每个比值打一行 `INFO <名> ... (no ceiling yet)`，其余都通过时输出 `PERF_SMOKE UNKNOWN` 并以非零退出。实测中 `kxed-gates` 的绝对速率门槛在 1 vCPU 里多数不过（[`82389240` 记录](verification/2026-10-09-82389240-perf-1vcpu-container.md)），因此这一模式不按它判定，上限的校准见第 1.1 节。
- 校准：在干净 HEAD 上连续 3 次运行 `--one-vcpu`，每个比值取中位数乘 1.25（比 18 核的 1.5 收紧，目标是拦 20% 一级的回退），写一份以该 revision 命名的校准记录，保存原始输出、OrbStack 与内核版本、宿主机型以及明细第一行 `INFO machine profile` 给出的容器画像，再把上限填进 `ONE_VCPU_CEILINGS`。容器模式只记录画像，不按 `CALIBRATED` 把 S9、S13 改记 UNKNOWN；填上限时要同时给容器画像一个参照常量并接到同一核对上，否则换宿主后的 B0 归一比值会被当作可比。校准前这一步只给出趋势，状态见第 1.1 节。

## 4. 功能门禁

性能数字不能替代以下行为证明：

| 范围 | 必须证明 | 命令入口 |
|---|---|---|
| Benchmark 驱动 | protocol round-trip、trailing field reject、percentile、容量判定和 bounded ask driver | `cargo test --locked -p kxed-bench` |
| Framework 与 plugin | dependency/capability graph、typed state、lifecycle rollback、async abort/join、blocking queued cancel 与有界返回、health 和 request pipeline | `cargo xtask gate --only test` |
| Package consumers | facade私有默认assembly与直接`kxed-core`/`kxed-task`/官方plugin依赖都从真实archive编译运行；两条路径使用同一`TaskPlugin`合同 | `cargo xtask package` |
| Task modes与trigger | Normal、Map、MapReduce恰好三种mode；Now、At、After、Cron恰好四种trigger；过去At立即、After(0)非法；Map只产生Normal child并以固定计数MapReport区分all-success与Children failure；MapReduce复用同一map流程后对mixed child outcomes只做一次ordered bounded streaming reduce | workspace tests、`cargo xtask default-process-smoke` |
| Task typed API与result | opaque TaskId的typed lookup与type mismatch；一次Task返回`TaskHandle<T>`，一次Cron schedule返回`CronHandle<T>`；handle result为共享`Arc<TaskOutcome<T>>`；公开status含Lost；ResultExpired是ResultReadError，另有TaskLookupError::Expired与TaskStatusError::Expired；持久结果、TTL、租约接管与声明版本隔离 | workspace Task contract tests、SQL storage tests |
| Task options与Cron | `Submit` builder 的 execution deadline、retry、idempotency和linked cancellation；UTC 5/6/7 Cron normalization、`CRON_TZ=` 命名时区与夏令时 gap/fold 语义、`TZ=` 与未知时区名拒绝；schedule/occurrence一对多cardinality、typed lookup、稳定occurrence id和schedule cancel边界 | workspace Task contract tests、controlled-clock tests |
| Task竞态与ownership | cancel/deadline/shutdown与最后result/reducer、stale/duplicate settlement、external/internal gate drain、admission预留result ownership、pending非TTL eviction、graph pin、所有terminal与rollback路径permit release、exact byte accounting、input一次encode为Bytes、N=1/N>1 O(1) clone | workspace deterministic race tests、N=2 behavior tests |
| Task capability | `tasks.execution.enabled`与`tasks.scheduling.enabled`独立；execution-only、scheduling-only、全开和全关保持同一TaskPlugin、typed client、lookup、health与metrics合同 | workspace config matrix tests、N=2 behavior tests |
| Task metrics family | 公开`/metrics`的Task指标只使用`kxed_task_*` family，至少覆盖ready/scheduled items和bytes、running、roots、children、result items/bytes/reserved bytes、Cron schedules/occurrences、mode/trigger start、terminal status、reject、attempt、ignored settlement、route、cancel、result read、Cron occurrence/migration与duration，不得用分散任务指标或应用counter代替 | workspace Task contract tests |
| 真实进程产品表面 | 单个零环境 full-backend 进程的协议、Task、Event、Presence、Resident tick 与 `TaskAffinity` 结算回写、placement primed 和 SIGTERM 退出，完整判据见 [`tests/runtime/README.md`](../tests/runtime/README.md) | `cargo xtask default-process-smoke` |
| Livecell 集群表面 | Pinned 归址、跨节点消息代理、三段式上传落共享存储、owner SIGKILL 后 gone 信号携带 `event_id`、带 store 快照的真实重挂与同 `event_id` 重放幂等、48 hex token 换节点与转发指标 | `cargo xtask livecell-cluster-smoke` |
| Task 集群控制面 | 共享持久存储的跨进程 lookup/status/result/cancel、实际执行进程 SIGKILL 后的租约接管与结果、存活进程继续运行及取消 Cron、同内容重建新代次 | `cargo xtask task-cluster-smoke` |
| 带负载的 SIGTERM 停机 | N=1 full-backend 在 2 路每 40 ms 一次的 `GET /`、2 条持续回显的 WebSocket、一个执行中的 2.5 s 持久 Task 与一个在途的 `/tasks/{id}/result` 长轮询下收到 SIGTERM：20 s 内退出码 0；长轮询以 200 拿到 `succeeded`；WebSocket 收到服务端 Close 帧而不是 reset；SIGTERM 之前发出的 HTTP 请求只见 200 或 503，之后发出的还允许连不上或零字节关闭，任何时刻出现其他状态码或被截断的响应即 FAIL；同一 SQLite 库上重启的进程读到两个 Task 均为 `succeeded`，执行中那个的结果值正确 | `cargo xtask shutdown-load` |
| 本地滚动替换 | 按 `deploy/k8s/app`（3 副本、quorum 2、`maxUnavailable: 1`、`maxSurge: 0`）逐个副本：先从进程内负载均衡池摘除，停 1 s 代替 preStop，SIGTERM 后 20 s 内退出码 0，同端口拉起替换进程，三节点收敛且放置面不 degraded 后加回池；全程 2 路负载只见 200，相邻成功响应间隔不超过 2 s，每轮替换前提交的持久 Task 全部 `succeeded` | `cargo xtask shutdown-load` |
| 新旧版本混跑 | 基线 revision 与 HEAD 各一个 full-backend image，三个容器共用同一 named volume 里的 SQLite Task 库与业务库，以及一个 Fabric 集群（quorum 2）。两个 revision 的 `HELLO_VERSION` 与 Task `ENVELOPE_FORMAT` 都相同：逐台 SIGTERM 后换成 HEAD，HEAD 进程加入且全集群 `kxed_fabric_hello_version_mismatch_total` 为 0。`HELLO_VERSION` 不同：第一个 HEAD 进程自身的 mismatch 计数增长且 `/readyz` 持续 503，随后整批替换；基线 revision 已含 gossip 版本诊断时，其余进程的计数同样增长。版本相同却互相拒绝，或版本不同却组成集群，都判 FAIL。只有 `ENVELOPE_FORMAT` 不同：不先换一台观察，先核对一轮让在途 Task 跑完，再停掉全部基线进程、整批换成 HEAD；Hello 与信封格式都不同时，Hello 拒绝确认之后同样先排空再替换其余进程。每个稳定状态的判据见表后的说明 | `cargo xtask upgrade-mix run --base <rev>` |
| kind 滚动发布 | 单节点 kind 集群按 `deploy/k8s/app` 原清单（3 副本、quorum 2、`maxUnavailable: 1`、`maxSurge: 0`、preStop `sleep 5`、宽限 25 s）部署，PostgreSQL Task 存储与 Redis 由 `kustomize-prepare` 提供；宿主经 kind 端口映射与 NodePort（kube-proxy 按连接选 endpoint）持续 2 路每 40 ms 一次 `GET /`，并每 700 ms 提交一个 3 s 持久 Task，执行 `rollout restart` 直到旧 Pod 全部退出：全部请求与提交只见 200，出现其他结局时报告失败数、时间窗及相对 restart 的位置后 FAIL，相邻成功响应间隔不超过 2 s；每个旧 Pod 由 kubelet 记录退出码 0，从删除请求到容器结束不短于 preStop、不长于宽限期，没有 `FailedPreStopHook` 事件；每个旧 Pod 在 EndpointSlice 中失去 ready 的时刻距 watch 看到其删除不超过 preStop；三个 Pod 全部换新，滚动期间提交的持久 Task 在 90 s 内全部 `succeeded` 且结果值正确 | `cargo xtask k8s-rolling` |
| Fabric task 终局失败的进程退出 | 正式 `kxed-smoke` binary 以 `fabric-failure` feature 构建，ready 后注入一次 Fabric 自有 task 失败：进程不等信号自行停机，以非零码退出，日志含 `plugin failed terminally` 与 `fabric: <原因>` | `cargo xtask fabric-failure-smoke`、`cargo xtask gate --only test` |
| 游戏房间集群结算 | full-backend `GameRoom` 在 N=1 冻结与重启、N=3 SIGSTOP 与 SIGKILL 下每分只落账一次，每个回合只有一个结算 Task 且亲和转发全部执行成功，判据见第 3.5 节 C2 | `cargo xtask rooms-cluster` |
| Fly 多租户后台 | `examples/fly-tenant` 在 N=1 与 N=3 下经真实表单与 CSRF 登录，TOTP 码只能使用一次，同一账户按失败次数限流；订单按租户与行级规则读写，总数只统计本租户；SIGKILL 后 session 仍有效，重挂带回表单快照且重放幂等，WebSocket 可经非 owner 进程代理，SIGSTOP 期间重提同一订单只落一行；SIGTERM 的 owner 以 0 退出，代理 WebSocket 收到 remount 信号，重挂后保存只一行；owner 与其他进程 Fabric 分区时重提同一订单只一行，旧 page 在 `resume_ttl` 内回收，判据见第 3.5 节 C3 | `cargo xtask fly-cluster host`、`cargo xtask fly-cluster partition` |
| 全能力混合负载故障 | full-backend 在持续的 Task、Event、push、广播、房间计分与 Cron 负载下，N=1 与 N=3 逐个进程 SIGSTOP 与 SIGKILL：负载只见 200、503、连接失败、Task 提交的 504、离线 push 与确认未知的 push，504 按原键重提只落一个 Task，恢复后 WebSocket 跨进程 push、TCP、UDP 可用，Cron 单点触发，接纳的 Task 全部成功，房间不重复入账，判据见第 3.5 节 C6 | `cargo xtask mixed-cluster` |
| 慢盘 | full-backend 在 N=1 与 N=3 下，SQLite Task 库所在 loop ext4 卷周期 fsfreeze：冻结期间提交在 3s 内以 503 或带 TaskId 的 504 有界失败，`/healthz` 为 200，存活成员数不降；解冻后不重启即恢复，504 按原键重提只落一个 Task，503 的键换内容重提被接纳（放弃的积压不落盘）。只覆盖 Task，Livecell 慢盘路径覆盖不到；仅 Linux root，其余环境 UNKNOWN，判据见 C5；SQL 与 Redis/Valkey 服务器侧慢盘没有运行，登记在 [已知问题](KNOWN-ISSUES.md#缺少验证证据) | `cargo xtask slow-disk` |
| 磁盘写满 | 单进程 full-backend 的 SQLite Task 库所在卷写满后，提交在 2s 内以 503 或带 TaskId 的 504 立即失败，存储错误计数增加，`/healthz` 与 `/readyz` 保持 200，日志有 `Task storage backend call failed`；释放空间后不重启即恢复，504 按原键重提只落一个 Task，判据见 C5b；PostgreSQL、MySQL、TiDB、Redis 与 Valkey 的数据卷写满没有运行，登记在 [已知问题](KNOWN-ISSUES.md#缺少验证证据) | `cargo xtask disk-full` |
| 数据源断连与恢复 | external 模式的 full-backend 在 PostgreSQL、MySQL、TiDB、Redis、Valkey 五个格子与 N=1、N=3 下经历数据源 stop、pause 与黑洞（黑洞需 `KXED_DB_OUTAGE_NETFILTER_IMAGE`）：请求在 12s 内以 503 失败（确认未知时提交为带 TaskId 的 504），`/readyz` 在推导上限内转 503，进程存活；数据源回来后不重启即恢复，持久 Task 各自恰好成功一次，504 按原键重提只落一个 Task，session 计数不丢不重，Cron 恢复后继续接纳且每个 occurrence 只有一个 Task，带 key 的 durable 发布重发后每个订阅者恰好一行；postgres 与 mysql 格子另跑 fly-tenant 的 cookie 登录、保存与撤销，判据见第 3.5 节 C4 | `cargo xtask db-outage` |
| Event 集群传播 | 独立监听者完整序号集合、单/多发布者、慢监听者隔离、队列拒绝计数、panic 后继续处理、SIGKILL 后无重放与重新加入、排空 | `kxed-event-orchestrator` |
| 资源与退出 | queue full、item/精确byte/TTL budget、panic、deadline、async abort/join、blocking 不可抢占边界、PluginManager 先于 Fabric cleanup | workspace behavior tests |
| Livecell browser runtime | `plugins/livecell/engine/browser/index.ts` 单入口产出的 `plugins/livecell/engine/assets/runtime.js` 与 source map 可复现且与仓库内产物逐字节一致 | `cd plugins/livecell/engine && vp check && vp test && vp run bundle && test -z "$(git status --porcelain --untracked-files=all -- assets/)"` |
| Livecell 真实浏览器回归 | foundation example 全部页面在亮色、暗色与 375px 移动视口下无脚本错误、失败请求、横向溢出和 axe-core WCAG 2.1 AA 违规；morph、导航、表格搜索、Resource 保存、主题切换、移动侧栏与匿名 403；SDUI 交互组件在 CSP 下的真实操作；runtime 体积与 morph p99 预算 | `cargo xtask gate --only browser-regression` |
| 部署资产自洽 | Compose、EC2、Kustomize 契约，含运维端口隔离、PSK 只经引用注入、滚动策略与 quorum 的静态不变量 | `deploy/compose/validate.sh`、`tests/deploy/static.sh` |
| 仓库形状 | 每个代码文件 ≤350 行，连续注释块 ≤3 行 | `cargo test --locked -p xtask`、`cargo xtask code-shape` |

`shutdown-load` 的滚动替换代表的是进程侧合同：endpoint 先于 SIGTERM 摘除时，被替换进程把已接纳的请求与 Task 收尾后以 0 退出，替换进程在剩余两个副本保持 quorum 的前提下加入，客户端看不到失败。它不代表真实 Kubernetes 集群：负载均衡池是 xtask 进程内的列表，摘除同步生效，没有 kube-proxy、Ingress 或 Gateway 的传播延迟，因此 preStop 从 5 s 缩到 1 s；没有 kubelet、探针周期、调度、镜像拉取与 Pod IP 变化；替换进程沿用旧进程的端口与共享 SQLite 文件。部署资产本身的静态约束由 `kustomize-contract` 负责。

`k8s-rolling` 补上真实 Kubernetes 的一段：Deployment controller 的替换顺序、kubelet 执行 preStop 后再发 SIGTERM、宽限期计时、readiness 探针把新 Pod 加入 EndpointSlice、kube-proxy 按 EndpointSlice 更新 NodePort 转发，以及新 Pod 换了 Pod IP 后经 DNS seed 重新组成 quorum。它只代表单节点 kind 上的 NodePort 路径：没有 Ingress、Gateway 或云负载均衡器的摘除传播，没有跨节点调度、镜像拉取与节点故障，负载强度低于限流上限，image 是本机构建而不是 digest 固定的 release。云集群的入口传播仍以该环境自己的滚动发布观测为准。

`upgrade-mix` 的每个稳定状态都要满足：替换前提交的 2 s Task 与新提交的 Task 全部 `succeeded`；504 `task_commit_unknown` 按原键重提只落一个；业务账本里 Cron 每个 occurrence 只有一个 TaskId，occurrence 数逐阶段增长（6 s 内触发 3 到 8 次只作辅助）；替换前与稳定状态发出的带 key `POST /audit` 按原 key 重发后，`ledger` 与 `archive` 两个 durable 订阅者各恰好一行；三个房间计分收下且 fence 不回退；停机容器退出码 0；所有日志没有 `panicked`，也没有 `task storage record format is unsupported or corrupt`；信封格式相同时还不能有 `durable Task record uses another envelope format`。信封格式不同的整批替换里，停机前一刻 Cron 刚写下、还没执行的基线格式记录，HEAD 读得懂（基线是前一个格式）时照常执行，读不懂时认出并留着，这条日志不判 FAIL。

`upgrade-mix` 只覆盖 SQLite 后端。基线 revision 早于 `6968fd8d`、没有业务账本路由时，Cron occurrence 与 durable 投递两项只在全部承接进程都是 HEAD 的阶段核对。

两个 revision 的 `HELLO_VERSION` 相同时，full-backend 之后再跑 fly-tenant 一段：三个 fly-tenant 容器共用同一 volume 里的 SQLite 业务库（账户、cookie session、认证记录与订单），image 都按 HEAD 的 `examples/fly-tenant/Dockerfile` 构建。逐台换成 HEAD 时，替换前登录的 cookie 在每个新进程上仍能读到订单列表，新账户能在新进程上登录，经 Livecell 保存的订单跨新旧进程各只一行。

现有 revision 里没有 `HELLO_VERSION` 相同而 `LC_VERSION` 不同的一对，fly-tenant 一段因此另构建一个 HEAD 检出里把 `LC_VERSION` 加一的 image，代表下一个只抬升 Livecell 转发版本的发布。把节点 2 换成它之后，同一 cookie 在三台上取首屏：同版本的两台结论相同，另一版本相反，一边 200、一边 503，即跨版本的转发被拒；节点会话建立之前的 503 按 Retry-After 在 60 s 内重取。其余两台随后整批替换，替换前挂起的旧 page 拿到重挂信号，带表单快照重挂后保存只落一行，cookie 依旧有效。`HELLO_VERSION` 不同时新旧进程组不成集群，这一段不运行。

测试必须调用公开行为或稳定的内部 API。检查源文件文本是否包含某段代码、某个注释或某个字符串，不是产品行为证据。

`tests/deploy/static.sh` 是 deployment example QA，只检查 Compose、EC2、Kustomize、入口隔离和退出窗口示例是否自洽。其结果不进入 framework PASS，也不证明任意实际集群或生产环境可用。

## 5. 可重复运行命令

从仓库根目录运行 `cargo xtask gate`。完整步骤、失败续跑和工具要求见 [贡献指南的本地门禁](../CONTRIBUTING.md#本地门禁)。

需要维护 deployment examples 时单独运行 `tests/deploy/static.sh`。本机 Kubernetes server-side dry-run 只允许显式 `--context orbstack`，不能访问或切换其他 context。

本节是 release 性能与多进程门禁的唯一完整清单，[贡献指南](../CONTRIBUTING.md) 与 bench-gate skill 都引用这里。终端输出包含指标和判定，本地执行不要求为每条命令创建独立日志文件：

直接运行的 binary 与部署模板一样设 `MALLOC_ARENA_MAX=2`（第 2 节），launcher 拉起的进程由它自己设置；macOS 不读这个变量。

```bash
cargo build --locked --release -p kxed-bench --bins
export MALLOC_ARENA_MAX=2
./target/release/kxed-gates
KXED_BENCH_FABRIC_N=10 ./target/release/kxed-fabric-orchestrator
KXED_BENCH_RESIDENT_READYZ=1 ./target/release/kxed-resident-orchestrator
./target/release/kxed-resident-orchestrator rolling
./target/release/kxed-event-orchestrator
./target/release/kxed-task-orchestrator
./target/release/kxed-saturate all
./target/release/kxed-surfaces all
./target/release/kxed-surfaces soak
./target/release/kxed-livecell-browser
```

| binary | 覆盖 | 成功标记 |
| --- | --- | --- |
| `kxed-gates` | 第 3.1、3.2 节单进程与 framework 门禁 | `GATES PASS` |
| `kxed-fabric-orchestrator` | 第 3.3、3.4 节容量与多进程 Fabric 门禁 | `ORCH PASS` |
| `kxed-resident-orchestrator` | 第 3.5 节 R0-R10（R10 只在 docker 放置设置 `KXED_BENCH_DOCKER_NETFILTER_IMAGE`，或 ssh 放置设置 `KXED_BENCH_SSH_NETFILTER=1` 时运行）；`rolling` 子命令跑 R12 | `RESIDENT PASS` |
| `kxed-event-orchestrator` | 第 3.7 节 Event 门禁 | `EVENTS PASS` |
| `kxed-task-orchestrator` | 第 3.6 节持久 Task，PostgreSQL、MySQL、Redis、Valkey 各跑一次 | `DURABLE_TASKS PASS` |
| `kxed-saturate` | 第 2.1 节有界资源的超限 60s 稳定性 | `SATURATE PASS` |
| `kxed-surfaces` | 第 3.9 节 S1-S13、S15-S20、S23-S25（S14 由 `kxed-resident-orchestrator` 承担）；`all` 含只接受本机放置的 S20，ssh 放置下按编号列出 S20 以外的面；S12、S12b、S18 与 S23 需要的连接串见对应行与 [benchmark README](../benchmark/README.md) | `SURFACES PASS` |
| `kxed-surfaces soak` | 第 3.9 节 S21 两小时混合负载，主机由 `KXED_BENCH_SURFACES_SOAK_HOSTS` 给出 | `SURFACES PASS` |
| `kxed-livecell-browser` | 第 3.9 节 S22 browser runtime | `BROWSER PASS` |

`kxed-dispatch-orchestrator` 是 dispatch 与 Tokio 对照的诊断入口，输出 `DISPATCH PASS`，不替代上表任何门禁。

`kxed-gates`、`kxed-task-orchestrator` 与 `kxed-surfaces` 用 `KXED_BENCH_RECORD` 写下的机器可读记录可以离线比较：`cargo xtask bench-compare <基线.json> <本次.json> [--tolerance <0.01..=0.50>]` 逐项输出比值，按 [benchmark README](../benchmark/README.md#基线记录与比较) 的规则判定，默认容差 `0.10`，即越高越好的指标低于基线 0.90 倍、越低越好的指标高于 1.10 倍时 FAIL。它只比较已有结果，不运行负载，也不进入日常 gate；上表的绝对门槛仍由各 binary 在运行时判定。

多机运行时，把 binary 复制到每台机器的同一目录，控制进程从另一目录启动，例如：

```bash
export KXED_BENCH_LAUNCHER=ssh
export KXED_BENCH_SSH_HOSTS=10.50.0.11,10.50.0.12,10.50.0.13,10.50.0.14,10.50.0.15,10.50.0.16,10.50.0.17,10.50.0.18,10.50.0.19,10.50.0.20
export KXED_BENCH_SSH_USER=ec2-user KXED_BENCH_SSH_BINARY_DIR=/data/kxed-bin KXED_BENCH_SHARED_DIR=/data/kxed-shared
/data/kxed-ctl/kxed-gates
KXED_BENCH_FABRIC_N=10 KXED_BENCH_SSH_HOSTS=$KXED_BENCH_SSH_HOSTS,10.50.0.10 /data/kxed-ctl/kxed-fabric-orchestrator
```

AWS 参考环境上的 ssh 授权、NFS 共享目录、binary 分发与摘要核对、PID 起点、数据库启停、ENA 采集与清理由 [benchmark/aws](../benchmark/aws/README.md) 的脚本完成，该文档列出每个子命令对应的门禁。

各 binary 失败时以非零退出码结束并输出 `FAIL` 诊断行；`kxed-gates` 的诊断行在 stdout，按第 3.10 节分为 `FAIL_RATE` 与 `FAIL_CONTRACT`。Event 诊断可用 `--nodes 1` 或 `--nodes 2` 单独复现，单个 N 的结果不能替代完整矩阵。

将 `KXED_BENCH_TASK_DATABASE_URL` 设置为专用 PostgreSQL 测试库连接串后运行：

```bash
./target/release/kxed-task-orchestrator
```

再将该变量设置为专用 MySQL 测试库连接串运行：

```bash
./target/release/kxed-task-orchestrator
```

Redis 与 Valkey 分别设置同一变量为 `redis://`、`valkey://` 专用端点并运行相同 binary，端点使用 AOF `always`、512 MiB `maxmemory` 与 `noeviction`。四种数据源均须输出 `DURABLE_TASKS PASS` 并返回 0，分别统计配置、全部 N 与测量轮次、资源和清理结果。

`kxed-fabric-orchestrator` 默认从同目录解析 `kxed-fabric-node`，`kxed-resident-orchestrator` 默认从同目录解析 `kxed-resident-node`。需要指定已构建 binary 时分别设置 `KXED_BENCH_FABRIC_NODE_BIN` 或 `KXED_BENCH_RESIDENT_NODE_BIN` 为真实文件路径。`kxed-resident-orchestrator` 失败时保留临时目录并打印路径，其中 `node-*.log` 是进程侧 stderr，`store/` 是 Resident 的文件存储。任何非零退出码都必须报告失败原因，不得只复制通过的指标。

## 6. 验收记录

运行结果不在本文和 [benchmark README](../benchmark/README.md) 维护。结果按 revision 保存在 [验收记录目录](verification/README.md)，记录中的机器和数据库配置、实例数、完成数量、吞吐、延迟、内存口径与代码身份只对该次运行有效；核心通道、数据库查询和扩容限制的归因见 [性能分析](../benchmark/ANALYSIS.md)。历史 PASS 不自动延续到当前工作树。

本文件只维护验收方法、预算和阈值。修改门槛需要明确产品依据，不能根据某次失败样本调低要求。

## 7. 结果记录格式

每次可用于产品判定的记录必须包含：

- commit SHA，以及工作树是否包含未提交改动；
- OS、architecture、CPU、logical CPU、memory、`rustc -Vv` 和 `cargo -V`；
- 完整构建和运行命令、影响结果的环境变量、测量日期与退出码；
- 每项负载的实例数、并发数、测量窗口或完成数量、重复次数和聚合方式；
- B/F/C/O/R/D/E 对应的实测指标、门槛与 `PASS`、`FAIL` 或 `INFO`；
- 内存与 CPU 的统计对象，明确是否包含控制进程、数据库及客户端；
- runner contention、CPU governor、container/VM 限额等会影响比较的环境条件。

发布结果直接展示配置、指标和判定，不创建原始日志、逐条输出副本或日志摘要文件，不以本机临时日志路径替代结果。

所有性能表以相同实现、后端、持久化策略、负载、窗口和每实例配置的 N=1 为基准，提供「相对 1 实例」列，计算为 N 实例指标 ÷ 1 实例指标。吞吐越高越好，耗时和资源成本越低越好。Event 发布吞吐与回调吞吐分别比较；不同代码版本的收益不当作实例扩容倍率。缺少匹配的单实例测量标为 `UNKNOWN`，没有单实例等价场景的故障恢复项标为 `SKIP`。

间歇失败的门禁必须记录重复运行次数与每次结果，不能用其中一次成功覆盖失败，也不能只写「偶发」。

没有这些字段的单个吞吐数字、截图、日志摘录或其他 revision 的结果不能证明当前工作树通过验收。
