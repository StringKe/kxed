# 当前性能结果

本页给应用开发者与运维看：kxed 在参考环境上每一类请求、任务和连接实际能跑多快、占多少资源。每个数字都写出取自哪份验收记录和哪个 revision；判据、负载定义与门槛数值在 [性能与容量验收](BENCH.md)，怎么运行在 [benchmark README](../benchmark/README.md)，历次运行在 [验收记录](verification/README.md)。

## 1. 这页回答什么

参考环境是 AWS ap-south-1a 的 10 台 c7gd.medium（Graviton3，每台 1 vCPU），每台跑 1 个 kxed 进程，由控制机 c7gd.2xlarge 经 ssh 启动，外部数据库也在控制机上。标为「本机」的数字来自 macOS Apple M5 Max（18 核）。环境细节见 [benchmark README](../benchmark/README.md)。

时间点：最近的 AWS 运行是 2026-10-12 的 `c0474457` 与 `fac7c6e6`，只测不需要外部数据库的面；最近一次完整多机批次（含数据库、Event、有界资源）是 2026-10-07 的 `e3868034`。

与当前 HEAD 的差距是 UNKNOWN：2026-10-12 之后又改过 HTTP 接入、Task 信封与出站预算路径，这些改动之后没有在 AWS 上复测，候选提交与解除条件见已知问题的 [perf-after-restructure](KNOWN-ISSUES.md#perf-after-restructure) 与 [bench-unknowns](KNOWN-ISSUES.md#bench-unknowns) 两行及其后以 S、perf-smoke 开头的各行。下次复测后用新记录整体替换本页数字。

读数时注意两点：

- N=10 的倍数说明十台机器合起来能承接多少负载，不说明单个 Resident、房间或 Task 图能跑多快，这类单实体的上限看 N=1 一列。
- Task 按「提交并取回结果」计数，Event 按发布数计数，一次发布会触发多个监听者回调，两者的倍数不能互相换算。

## 2. 一眼看的数字

| 问题 | 结果 | 来源 |
| --- | --- | --- |
| 一个进程每秒能处理多少普通 HTTP GET | 81,150 次/s（S3） | [`c0474457` 记录](verification/2026-10-12-aws-c0474457.md)，2026-10-12 |
| 同条件下 kxed 是裸 Axum 的多少 | 1 条连接 77.8%，16 条连接 75.4% | 同上 |
| HTTP 加到 10 个进程 | 1 条与 16 条连接分别为 N=1 的 10.099 倍与 10.195 倍 | 同上 |
| 带登录 cookie、经 session 与授权的 GET | 28,455 次/s（S4），低于门槛 | [`fac7c6e6` 记录](verification/2026-10-12-fac7c6e6-aws-targeted.md)，2026-10-12 |
| WebSocket 64 B 往返 | 86,665 次/s（S5） | [`c0474457` 记录](verification/2026-10-12-aws-c0474457.md) |
| 每条空闲 WebSocket 占多少内存 | macOS 上约 139 KiB；Linux 容器里约 151 KB | macOS：[`f7bec0c8` 本机记录](verification/2026-09-29-cost-local.md)；Linux：[`65070a3a` 记录](verification/2026-10-04-65070a3a-linux.md) |
| 进程从入口到可以接请求 | macOS 上约 203ms；Linux 上约 4 至 6ms | macOS：[`f7bec0c8` 本机记录](verification/2026-09-29-cost-local.md)；Linux：[`cb9cede9` 记录](verification/2026-10-02-aws-cb9c.md)、[`65070a3a` 记录](verification/2026-10-04-65070a3a-linux.md) |
| 空闲进程占多少内存 | macOS 上 5.9 至 6.9 MiB；Linux 上 23.9 MB（AWS 控制机）与 26.4 至 26.6 MB（OrbStack 容器），Linux 口径含共享库常驻页 | macOS：同上；Linux：[`cb9cede9` 记录](verification/2026-10-02-aws-cb9c.md)、[`65070a3a` 记录](verification/2026-10-04-65070a3a-linux.md) |
| 单进程本地 SQLite 持久 Task | 约 1,333 Task/s（F1d） | [`c0474457` 记录](verification/2026-10-12-aws-c0474457.md) |
| 10 个进程共用一个数据库时的持久 Task | PostgreSQL 781、MySQL 648、Redis 1,273、Valkey 1,298 Task/s（Normal，N=10） | [`e3868034` 记录](verification/2026-10-07-aws-e386.md)，2026-10-07 |
| 跨进程 Fabric 往返比裸 TCP 慢多少 | 64 B 为裸 TCP 的 0.42 至 0.51 倍，16 KiB 为 0.27 至 0.39 倍 | [`e3868034` 记录](verification/2026-10-07-aws-e386.md) |
| 浏览器里点一下到页面更新 | p50 9.7ms，p99 18.5ms（本机 headless Chrome） | [`2ea088fd` 本机记录](verification/2026-09-29-browser-local.md) |
| 跑 2 小时内存会不会涨 | 最后半小时与第二个半小时的 RSS 峰值相差不超过 0.9 MiB，停服后描述符与线程回到建服前 | [`cb9cede9` 记录](verification/2026-10-02-aws-cb9c.md) |

16 KiB 的 Fabric 往返差距大，是因为 1 vCPU 上加密与收发共用同一个核；大载荷放对象存储、消息里只传引用，见 [已知问题](KNOWN-ISSUES.md#fabric-noise-large-payload)。

## 3. 各面结果

列的含义：

- 并发：每个进程内同时发请求的客户端数，N=1 与 N=10 都按这个数。
- 倍率：N=10 吞吐除以 N=1 吞吐。
- 对照：同一负载交给 axum、tokio 等直接实现时的吞吐，写成「对照 / kxed」，大于 1 表示对照更快；两个数分别是 N=1 与 N=10。
- 门槛：「达到」或「低于」，数值与判据见 [BENCH 性能面](BENCH.md#39-性能面)；「无下限」表示这个面只判过载与恢复，不判 N=1 吞吐。
- 吞吐单位都是每秒完成的操作数（次/s），一次操作含校验结果。

### 3.1 Fabric、HTTP、WebSocket、TCP 与 UDP

| 场景 | 编号 | 并发 | N=1 | N=10 | 倍率 | 对照 / kxed | 门槛 | 状态 | revision 与日期 | 记录 |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- | --- | --- | --- |
| 同进程内的一次 Fabric ask（8 B） | S1 | 16 | 300,975 | 2,991,050 | 9.94 | tokio 4.51、4.53 | 无下限 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 两个 Fabric 之间经 TCP session 的 64 B ask | S2 | 16 | 81,774 | 827,063 | 10.11 | tokio 1.67、1.67 | 无下限 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 长连接上的普通 HTTP GET | S3 | 16 | 81,150 | 813,363 | 10.02 | axum 1.33、1.35 | 无下限 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 带登录 cookie 的 GET，经 session 读取、认证复查与路径授权 | S4 | 16 | 28,455 | 281,010 | 9.88 | JWT 1.08、1.19；不装鉴权 2.87、2.97 | 低于 | FAIL | `fac7c6e6`，2026-10-12 | [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s4) |
| 4 KiB JSON 请求体的 POST | S25 | 16 | UNKNOWN | UNKNOWN | UNKNOWN | 本机比值见记录 | 无下限 | UNKNOWN | AWS 上没有运行；本机 `82389240`，2026-10-09 | [本机记录](verification/2026-10-09-82389240-s24-s25-calibration.md) |
| WebSocket 64 B 二进制帧往返 | S5 | 16 | 86,665 | 880,132 | 10.16 | axum 1.48、1.47 | 达到 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 一条 64 B 消息扇出到 16 个 WebSocket 订阅者 | S6 | 4 组 | 4,820 | 48,427 | 10.05 | axum 2.15、2.17 | 达到 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 业务 TCP 64 B 帧往返 | S7 | 16 | 93,056 | 953,616 | 10.25 | tokio 1.48、1.45 | 达到 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 业务 UDP 64 B 数据报往返 | S8 | 16 | 150,609 | 1,526,262 | 10.13 | tokio 1.32、1.32 | 达到 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |

### 3.2 进程内调用、Presence 与 Event

| 场景 | 编号 | 并发 | N=1 | N=10 | 倍率 | 对照 / kxed | 门槛 | 状态 | revision 与日期 | 记录 |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- | --- | --- | --- |
| 从一条连接按用户 id 推送到另一条连接 | S9 | 16 | 43,406 | 428,129 | 9.86 | 无 | 低于 | FAIL | `fac7c6e6`，2026-10-12 | [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s9) |
| 发一个 Event，本进程监听者收到并回送 | S10 | 16 | 412,511 | 4,145,054 | 10.05 | tokio 2.84、2.83 | 无下限 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 调用一个只属于本客户端的 Resident | S13 | 16 | 297,586 | 2,969,496 | 9.98 | 无 | 达到 | PASS | `fac7c6e6`，2026-10-12 | [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s13) |
| 调用一个 `#[dispatch]` 回显函数 | S15 | 16 | 791,630 | 7,878,782 | 9.95 | tokio 1.57、1.59 | 无下限 | PASS | `fac7c6e6`，2026-10-12 | [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s15) |

dispatch 的另外两个读数：1 线程 App 上的轻量 dispatch N=1 为 168,925 次/s（同轮 Tokio 408,802 次/s，[`c0474457` 记录](verification/2026-10-12-aws-c0474457.md#dispatch)）；带结构体参数的完整 `#[dispatch]` 为 Tokio 直接执行的 0.432 倍（[`fac7c6e6` 记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#dispatch)）。

跨进程 Event 来自 [`e3868034` 记录](verification/2026-10-07-aws-e386.md#event)（2026-10-07），3 轮中位数：

| 场景 | N=1 Event/s | N=10 Event/s | N=10 回调/s |
| --- | ---: | ---: | ---: |
| 每个进程都发布，64 B | 27,383 | 104,971 | 2,099,421 |
| 只有一个进程发布，64 B | 52,807 | 32,788 | 655,758 |
| 只有一个进程发布，16 KiB | 7,216 | 3,262 | 65,237 |

单发布者在 N=10 时更慢：每个 Event 要分别发给另外 9 个进程，瓶颈在发布端那一个 CPU 核和出站带宽。

跨进程 Fabric 往返与裸 TCP 的对比来自同一记录的 [容量与对照](verification/2026-10-07-aws-e386.md#容量与对照)，比值为 Fabric / 裸 TCP：

| 载荷 | 窗口 1 | 窗口 32 | 窗口 256 |
| --- | ---: | ---: | ---: |
| 64 B | 0.491 | 0.506 | 0.422 |
| 1 KiB | 0.469 | 0.485 | 0.412 |
| 16 KiB | 0.389 | 0.364 | 0.266 |

### 3.3 Task

| 场景 | 编号 | 并发 | N=1 | N=10 | 倍率 | 对照 / kxed | 门槛 | 状态 | revision 与日期 | 记录 |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- | --- | --- | --- |
| 提交一个 Task 并等结果，每个进程用自己的 SQLite 文件 | S11 | 16 | 2,519 | 23,534 | 9.34 | 内存存储 25.98、27.80 | 无下限 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| 同上，10 个进程共用一个 PostgreSQL（另测 MySQL 与 Valkey） | S12 | 16 | 952 | 6,230 | 6.55 | MySQL 0.51、0.53；Valkey 4.85、1.08 | 无下限 | FAIL | `e3868034`，2026-10-07 | [记录](verification/2026-10-07-aws-e386.md#性能面) |
| 同上，共用一个 TiDB | S12b | 16 | 298 | 557 | 1.87 | 无 | 无下限 | PASS | `e3868034`，2026-10-07 | [记录](verification/2026-10-07-aws-e386.md#性能面) |

S12 判 FAIL 是因为 MySQL 在 N=10 时出现一次存储不可用，不是吞吐不够，见第 4 节。

固定批次的共享数据源 Task（[`e3868034` 记录](verification/2026-10-07-aws-e386.md#共享数据源的-task)，2026-10-07），Normal 单位是 Task/s，MapReduce 单位是 child/s，括号内是相对 N=1 的倍数：

| 数据源 | 模式 | N=1 | N=10 |
| --- | --- | ---: | ---: |
| PostgreSQL | Normal | 130.87 | 781.04（5.968） |
| PostgreSQL | MapReduce | 111.91 | 539.21（4.818） |
| MySQL | Normal | 119.06 | 648.07（5.443） |
| MySQL | MapReduce | 101.08 | 194.95（1.929） |
| Redis | Normal | 150.04 | 1,273.45（8.488） |
| Redis | MapReduce | 151.50 | 1,193.63（7.879） |
| Valkey | Normal | 149.55 | 1,297.95（8.679） |
| Valkey | MapReduce | 150.91 | 1,206.76（7.996） |

MySQL 上 MapReduce 扩到 10 个进程只有 1.93 倍，原因见 [已知问题](KNOWN-ISSUES.md#task-mysql-group-commit-throughput)。

### 3.4 Livecell 与插件

| 场景 | 编号 | 并发 | N=1 | N=10 | 倍率 | 对照 / kxed | 门槛 | 状态 | revision 与日期 | 记录 |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- | --- | --- | --- |
| Livecell 一次点击到页面更新回执 | S16 | 16 | 18,981 | 207,502 | 10.93 | 无 | 低于 | FAIL | `fac7c6e6`，2026-10-12 | [记录](verification/2026-10-12-fac7c6e6-aws-targeted.md#s16) |
| Fly 列表页的排序、翻页与筛选，每次回执约 70.7 KB | S24 | 16 | 143 | 1,421 | 9.93 | 无 | 无下限 | PASS | `e3868034`，2026-10-07 | [记录](verification/2026-10-07-aws-e386.md#性能面) |
| cache 插件写入 64 B 后读回 | S17 | 16 | 474,527 | 4,746,562 | 10.00 | moka 1.12、1.12 | 达到 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| redis 插件 SET 后 GET，10 个进程共用一个 Redis | S18 | 16 | 19,165 | 59,889 | 3.12 | 无 | 达到 | PASS | `e3868034`，2026-10-07 | [记录](verification/2026-10-07-aws-e386.md#性能面) |
| seaorm 插件在 SQLite 上按主键 upsert 后查询 | S19 | 16 | 22,739 | 225,870 | 9.93 | sea-orm 1.05、1.05 | 达到 | PASS | `c0474457`，2026-10-12 | [记录](verification/2026-10-12-aws-c0474457.md#性能面) |
| search 插件在 PostgreSQL 上检索与分组计数 | S23 | 16 | 472 | 1,013 | 2.15 | Meilisearch 12.78、5.31；Typesense 22.62、11.90；ClickHouse 1.21、0.51 | 无下限 | PASS | `e3868034`，2026-10-07 | [记录](verification/2026-10-07-aws-e386.md#性能面) |

S18 与 S23 的倍率低是因为 10 个进程共用同一个外部服务，倍率反映的是那台 Redis 或 PostgreSQL 的上限。

浏览器 runtime（S22，[`2ea088fd` 本机记录](verification/2026-09-29-browser-local.md)，2026-09-29，headless Chrome）：点击到 DOM 更新 p50 9.7ms、p99 18.5ms，其中 morph 本身 p50 0.2ms，其余是等下一个动画帧；runtime.js 未压缩 95,218 B，gzip 后 28,124 B，这是 `2ea088fd` 上的体积；最近一次 browser-regression 在 [命名第 i 批合入记录](verification/2026-10-17-bc12a8f2-naming-i-merge.md#runtime-体积与-morph-比值)里量得未压缩 130,674 B，预算见 [BENCH 第 3.9 节](BENCH.md#39-性能面) 的 S22。

### 3.5 单实例基线

[`c0474457` 记录](verification/2026-10-12-aws-c0474457.md#单实例-10-台)（2026-10-12）里 10 台测试机各跑一次 `kxed-gates --single-process`，取均值，10 台都通过 [性能与容量验收](BENCH.md) 的单进程门禁：

| 项 | 测什么 | 均值 |
| --- | --- | ---: |
| B0 | 不经过 kxed 的 tokio 往返，只用来衡量这台机器本身的快慢 | 363,810 次/s |
| B1 | 本机 tell | 2,582,400 tell/s |
| B2 | 本机 ask | 181,730 ask/s |
| F1 | 内存存储的 Task | 78,445 Task/s |
| F1d | SQLite 文件持久化的 Task | 1,333.1 Task/s |
| F3 | MapReduce 子任务 | 415.8 child/s |

容量门禁（[`e3868034` 记录](verification/2026-10-07-aws-e386.md#容量与对照)）的 N=1 HTTP 计数为 44,391 次/s，N=10 为 10.145 倍；它与 S3 的负载不同，两者不能直接比较。

### 3.6 进程成本与长时间稳定性

| 项 | kxed | axum 对照 | 来源 |
| --- | ---: | ---: | --- |
| 入口到监听就绪（macOS） | 202.81ms | 0.30ms | [`f7bec0c8` 本机记录](verification/2026-09-29-cost-local.md)，2026-09-29 |
| 空闲 RSS（macOS） | 6,144,504 B；`77b504c7` 上 7,143,976 至 7,258,664 B | 3,359,224 B | 同上 |
| 每条空闲 WebSocket（macOS） | 142,492 B | 133,169 B | 同上 |
| 入口到监听就绪、空闲 RSS 与每连接（Linux，AWS 控制机） | 6.14ms；23,900,160 B；149,631 B | 0.51ms；9,076,736 B；136,831 B | [`cb9cede9` 记录](verification/2026-10-02-aws-cb9c.md#s20-进程成本)，2026-10-02 |
| 空闲 RSS 与每连接（Linux，OrbStack 容器，3 次） | 26,402,816 至 26,599,424 B；151,048 至 151,323 B | 约 9,820,000 B；约 136,400 B | [`65070a3a` 记录](verification/2026-10-04-65070a3a-linux.md)，2026-10-04 |

macOS 上的就绪 200ms 几乎全部是指标 recorder 启动时的时钟校准，Apple Silicon 上每次都跑满上限，见 [本机记录](verification/2026-09-29-cost-local.md#启动耗时分解)；Linux aarch64 上没有这段等待。macOS 的内存数字按 `phys_footprint` 统计，Linux 按 RSS 统计并含共享库常驻页，两者不能互相比较。

长时间稳定性（S21，[`cb9cede9` 记录](verification/2026-10-02-aws-cb9c.md#s21-混合负载-soak)，2026-10-02）：10 台机器共 110 个进程混合跑 11 种负载 2 小时，约 14.6 亿次操作，没有错误与 WARN 日志，PASS。最后半小时的 RSS 峰值与第二个半小时相比，S11（SQLite Task）相差 0.9 MiB，其余面不超过 0.1 MiB；停服后每个进程的描述符与线程数回到建服前。按计划速率发送时，S13 与 S17 单个 60s 窗口里最多有 2 次与 1 次请求到窗口结束都没有发出，其余面为 0。

进程崩溃、冻结、网络分区与数据源中断下的恢复不在本页：场景与判据见 [可靠性场景](RELIABILITY.md)，各场景当前的运行状态见 [故障矩阵](FAULT-MATRIX.md)。

### 3.7 有界资源

有界资源压测检查每个上限在持续超限时是否按合同拒绝、内存与描述符是否不增长，只记 PASS 或 FAIL；每个上限的数值与超限时的行为见 [容量与期限上限](LIMITS.md)：

| 范围 | 状态 | revision 与日期 | 记录 |
| --- | --- | --- | --- |
| L26 以外的 40 个驱动 | PASS | `e3868034`，2026-10-07 | [记录](verification/2026-10-07-aws-e386.md#有界资源超限) |
| L26（Resident 名额） | PASS | `ca70bcb7`，2026-10-08 | [记录](verification/2026-10-08-aws-ca70.md#l26) |

### 3.8 多进程汇合、加入与停止

[`ca70bcb7` 记录](verification/2026-10-08-aws-ca70.md#kxed-orchestrator)（2026-10-08）在 10 台测试机上运行 O1 至 O6，全部 PASS，门槛见 [性能与容量验收](BENCH.md)：

| 场景 | 编号 | 结果 |
| --- | --- | ---: |
| 10 个进程启动后互相连成全连接 | O1 | 3,442ms，每进程 9 条 session |
| 一个后启动的进程加入已有集群 | O1c | 2,078ms |
| 通知全部进程停止并等它们退出 | O6 | 33ms，退出码全为 0 |

## 4. 低于门槛与已知回退

| 项 | 最近值 | 门槛 | 已知问题 |
| --- | --- | --- | --- |
| S4 带鉴权的 HTTP GET | 28,455 次/s，`fac7c6e6` 三轮都低于下限 | [低于](BENCH.md#39-性能面) | [s4-floor](KNOWN-ISSUES.md#s4-floor) |
| S9 Presence 推送 | 43,406 次/s，`fac7c6e6` 三轮都低于下限 | [低于](BENCH.md#39-性能面) | [s9-floor](KNOWN-ISSUES.md#s9-floor) |
| S16 Livecell 事件往返 | 18,981 次/s，`fac7c6e6` 三轮都低于下限 | [低于](BENCH.md#39-性能面) | [livecell-s16-residual-cost](KNOWN-ISSUES.md#livecell-s16-residual-cost) |
| S12 MySQL N=10 | `e3868034` 上出现一次存储不可用 | 基线阶段不允许错误，[判据](BENCH.md#39-性能面)未满足 | [s12-mysql-storage-error](KNOWN-ISSUES.md#s12-mysql-storage-error) |
| 1 vCPU 上单实例 HTTP 的固定成本 | `c0474457` 上 kxed 为 Axum 的 77.8% 与 75.4% | 不判门槛 | [http-1vcpu-fixed-cost](KNOWN-ISSUES.md#http-1vcpu-fixed-cost) |
| 1 vCPU 上轻量 dispatch | `c0474457` 上 168,925 次/s | 不判门槛 | [dispatch-1vcpu-regression](KNOWN-ISSUES.md#dispatch-1vcpu-regression) |

## 5. 未测或已过期的项

| 项 | 状态 | 缺什么 |
| --- | --- | --- |
| 当前 HEAD 上的全部 AWS 数字 | UNKNOWN | 2026-10-12 之后的 HTTP、Task 与出站改动之后没有在 AWS 上复测，见 [已知问题](KNOWN-ISSUES.md#perf-after-restructure) |
| 需要数据库的面（S12、S12b、S18、S23）、共享数据源 Task、Event 与 Resident 多机批次 | UNKNOWN | 停在 `e3868034`（2026-10-07），之后没有多机复测 |
| 多进程汇合、加入与停止（O1 至 O6）、L26 | UNKNOWN | 停在 `ca70bcb7`（2026-10-08），之后没有复测 |
| S21 两小时 soak | UNKNOWN | 停在 `cb9cede9`（2026-10-02） |
| S25 请求体 | UNKNOWN | AWS 上没有运行 |
| S16 每操作 CPU、S24 服务端耗时 | UNKNOWN | 只在本机 macOS 校准画像上判定；AWS 上的 S24 耗时见 [已知问题](KNOWN-ISSUES.md#s24-aws-1vcpu) |
| 1 vCPU 容器冒烟 | UNKNOWN | 比值上限没有校准，首次运行见 [`82389240` 记录](verification/2026-10-09-82389240-perf-1vcpu-container.md) |
| 本机 perf-smoke | UNKNOWN | 最近一次 PASS 在 [`d6784d5e` 的 verify-all 记录](verification/2026-10-12-d6784d5e-verify-all.md)，当前 HEAD 上没有运行 |

## 6. 怎么自己测

- 本机快速对照：`cargo xtask release` 的 perf-smoke 步，或单独 `cargo xtask perf-smoke`。
- 单个面：`kxed-surfaces <编号>`，构建与变量见 [benchmark README](../benchmark/README.md)。
- 多机参考环境：见 [AWS 多机验收](../benchmark/aws/README.md)。
- 判据与门槛：见 [性能与容量验收](BENCH.md)。
- 历次运行：见 [验收记录](verification/README.md)。
