# 核心链路性能分析

本文是性能归因文档，各节的多机数字只代表所标 revision 的代码，不随版本刷新。AWS 参考环境上最近的完整批次与定向复测、每个门槛项的最新状态只记在 [BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)，容量规划以那里为准；本文不重复这些状态。

每个实例独占一台 1 vCPU 主机时，HTTP、本机调用和整数计算的完成量随实例数接近线性增长。macOS 同宿主测量中出现的 HTTP 平台期，在分机放置下没有出现，也同时存在于裸 Axum 对照，属于共享宿主的限制。剩余限制来自以下几处：

- Fabric 每条消息的 CPU 成本，体现在单发布者 Event；Noise 加密后大载荷的加密成本随对端数增长，16 KiB 单发布者在 N≥8 低于加密前，见下文「Event 单发布者扇出」。
- 单发布者 16 KiB 广播在 N≥4 时超过测试机的出站带宽配额。
- 轻量 dispatch 的本机帧往返成本：多 peer 的选路成本已消除，本机执行保留参数与应答的业务载荷编解码往返（`977d90d9` 起为 CBOR）。`812f7512` 在 postcard 时期测得去分配后在 macOS 宿主上为同轮 Tokio 对照的 0.78 至 0.82 倍，CBOR 下 `0c223554` 为 0.619 倍，编解码往返为 0.678us（postcard 时期 0.09 至 0.12us）。CBOR 这组数字只跑了一次，没有与 postcard 时期同机配对，只说明方向与量级，不是 CBOR 成本的定量结论，见下文「Dispatch 轻量调用」。
- SQL 图任务的领取成本。child 统计改为聚合语句后，SQLite 与 MySQL MapReduce N=1 已恢复，MySQL MapReduce N≥4 与 Normal 仍低于领取修复前。N≥4 的瓶颈是领取事务持有到提交的 root 行锁，领取的配额锁已改到图记录行，之后的 AWS 复测结果见下文。本机 MySQL 持久 Task 的 admission 延迟以提交 fsync 为主因，`storage_poll_interval` 默认 100ms 不限制扩容，见 [2026-10-05 判别试验](../docs/verification/2026-10-05-mysql-task-probe.md)；MySQL 的接纳、检查点与结算已改为 group commit，AWS 上 N=4 与 N=10 的 MapReduce 结果与瓶颈归属见 [已知问题](../docs/KNOWN-ISSUES.md) 的 `task-mysql-group-commit-throughput`，机制见下文「SQL 连接往返与提交」。
- 小 N 的 Event 吞吐受编排控制 IPC 的位置影响。环境见 [benchmark README](README.md#测试配置)，各 revision 的指标见 [验收记录](../docs/verification/README.md)，负载与判定见 [BENCH](../docs/BENCH.md)。标注为 macOS 宿主的设计对照在 18 核 Apple M5 Max 上测得，对应 [2026-09-24 验收记录](../docs/verification/2026-09-24.md) 的代码与环境。

## 通道对照

同一个 current-thread runtime 中，裸 TCP echo 与 Fabric ask 都使用 TCP_NODELAY，逐项校验完整载荷和序号。下表在 1 vCPU 测试机上运行，每组 3 轮交替执行，取中位数，吞吐只统计成功应答。表中数据按 `ef4629c9` 实测（2026-09-27），早于 Fabric 的 Noise 加密（`c37450f1`，2026-10-04），不含加密成本。加密后同一对照在 1 vCPU 上的全表见 [2026-10-07 `e3868034` 记录](../docs/verification/2026-10-07-aws-e386.md#容量与对照)，16 KiB 的成本见 [已知问题](../docs/KNOWN-ISSUES.md) 的 `fabric-noise-large-payload`，容量规划不使用下表的 16 KiB 行。

| 载荷 / 在途 | 实例数 | 裸 TCP，往返/s | Fabric，往返/s | Fabric / TCP | 裸 TCP / Fabric p50，us | 裸 TCP / Fabric p99，us | Fabric Busy |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 B / 1 | 1 | 126,580 | 67,199 | 0.531 | 7 / 14 | 7 / 17 | 0 |
| 64 B / 32 | 1 | 346,370 | 202,631 | 0.585 | 54 / 136 | 72 / 158 | 0 |
| 64 B / 256 | 1 | 356,308 | 166,429 | 0.467 | 191 / 1,492 | 237 / 1,619 | 1,574 |
| 1 KiB / 1 | 1 | 123,625 | 65,568 | 0.530 | 7 / 14 | 8 / 17 | 0 |
| 1 KiB / 32 | 1 | 289,295 | 183,721 | 0.635 | 69 / 150 | 88 / 176 | 0 |
| 1 KiB / 256 | 1 | 289,568 | 147,603 | 0.510 | 231 / 1,674 | 297 / 1,815 | 1,402 |
| 16 KiB / 1 | 1 | 67,709 | 48,356 | 0.714 | 14 / 18 | 14 / 22 | 0 |
| 16 KiB / 32 | 1 | 81,193 | 58,114 | 0.716 | 296 / 522 | 534 / 599 | 0 |
| 16 KiB / 256 | 1 | 78,645 | 49,004 | 0.623 | 3,173 / 4,865 | 3,420 / 5,982 | 1,240 |

两种实现在每轮 0.5s 内都用满一个核，吞吐差异就是每次往返的 CPU 成本差异。小载荷时 Fabric 每次往返约需裸 TCP 的 1.7 至 1.9 倍 CPU，16 KiB 时约 1.4 倍；载荷越大，系统调用和复制占比越高，framing、信用、队列与 handler 的固定成本占比越低。256 在途时 Fabric 触发信用耗尽的 `Busy`，吞吐低于 32 在途，p50 升到 1.5 至 4.9ms。

18 核 macOS 宿主上同一对照的 64 B、32 在途结果是 Fabric 高于裸 TCP：那里客户端、服务端和 writer 分布在多个核上，合批收益大于固定成本。1 vCPU 上这些任务共用一个核，只剩每条消息的 CPU 成本。两种结果都不能单独概括 Fabric 相对 TCP 的快慢；多核合批收益与单核固定成本需要分别报告。

## 写入策略

writer 合并就绪帧，不等待合批定时器。未满的纯 Tell 批次让出一次 runtime 调度，再追加就绪帧；只有帧数增加才继续合批，没有新增就写出，次数受批次帧数上限约束。Ask、Reply 和 control 直接写出。Event 广播和 Task 存储变更提示都会经过 Tell 路径，取消、应答和信用归还保留各自的优先级、容量与关闭语义。

批量门槛为 64 KiB，最多 32 帧。一个批次拷贝进连续缓冲，按 record 上限切开加密后一次 `write_all` 写出，多个 16 KiB 帧因此共享一次写出。以下对照数据是 Fabric 加密之前在 vectored write 上测得的；在 macOS 宿主上的设计对照中，16 KiB、256 在途的完成吞吐比 8 KiB 门槛提高约 40%，p99 下降约 37%；1 KiB、32 在途的吞吐下降约 7%。字节门槛在追加完整帧后判断，不改变单帧上限；读取缓冲不随写入门槛预分配。

满 mesh 的 Tell 饱和负载还有调度合批成本。消息分散到 9 个 peer 时，每条连接只有少量帧，立即写空队列会拆成大量小 write。macOS 宿主上 N=10、64 B、500ms 的独立样本中，立即写出、只让出一次、按新增帧继续合批分别送达 336,392、531,127、1,498,059 条，错误均为 0。协作合批也有代价：同一宿主的 N=10 单发布者 Event 中，64 B 回调吞吐从约 264 万/s 降到约 219 万/s。

读路径直接分派接收帧。reader 解码出应用帧后，如果该 session 没有交给 consumer 且尚未处理完的帧，也没有暂停应用消费，就在 reader 中直接执行 Tell，或在两级 Ask 额度都能立即取得时直接交给执行器。否则帧进入 consumer 队列，保持同一 session 的 Tell 顺序和 Ask 排队顺序。这一路径省去一次队列投递和 consumer 唤醒；它不改变信用、字节预算或执行额度。

底层仍使用 Tokio TCP 与有界队列，加密后的批次经一次 `write_all` 写出。[Tokio TcpStream 文档](https://docs.rs/tokio/latest/tokio/net/struct.TcpStream.html)和 [AsyncWrite 文档](https://docs.rs/tokio/latest/tokio/io/trait.AsyncWrite.html)支持当前的 readiness 与 partial write 用法。现有证据支持继续降低每条消息的固定成本，没有支持替换网络库或放弃背压。

## HTTP 扩容

同一份客户端分别驱动完整 App 和原生 Axum，实例数、连接数、路由、返回内容、预热和测量时间相同。原生 Axum 对照没有 Fabric、Task、Event 或其他默认 capability。下表与本节的单实例比例来自 AWS 10 台分机的 [2026-09-27 `0bcf2b0d` 记录](../docs/verification/2026-09-27-aws-0bcf2b0.md)，早于 Fabric 加密；HTTP 请求不经过 Fabric 加密路径。之后各 revision 的 `--http-control` 复测结果见 [BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)与 [已知问题](../docs/KNOWN-ISSUES.md) 的 `http-1vcpu-fixed-cost`，下表倍率只代表 `0bcf2b0d`。

| 每实例连接数 | 实现 | N=1 QPS | N=10 QPS | 相对 1 实例 |
| ---: | --- | ---: | ---: | ---: |
| 1 | kxed | 80,847 | 802,834 | 9.930 |
| 1 | Axum | 100,373 | 1,011,500 | 10.077 |
| 16 | kxed | 95,676 | 955,732 | 9.989 |
| 16 | Axum | 120,745 | 1,215,116 | 10.063 |

分机放置下两种实现都接近 10 倍，N=10 时 kxed 仍维持 full mesh、membership 和默认 capability。18 核 macOS 宿主上的同机测量中，kxed 与 Axum 的 N=10 倍率分别只有 2.294/2.230（1 连接）和 1.185/1.044（16 连接）。两种实现在同宿主上同时出现平台期、分机后同时消失，平台期来自共享宿主，不来自 full mesh 或框架锁；宿主内具体是 CPU 调度、回环网络还是内存带宽没有拆分，仍为 UNKNOWN。

单实例附加成本仍然存在：kxed 的 QPS 为 Axum 的 80.5%（1 连接）和 79.2%（16 连接），RSS 多约 12 MiB。它是每个请求的固定成本，不随实例数放大。`ef4629c9` 的对应比例为 76.5% 和 75.3%；`00f2f582` 把最外层请求准入从 `axum::middleware::from_fn` 改为手写 tower `Layer`，同一放置下 kxed 单实例 QPS 升到 1.029 与 1.043 倍，同轮 Axum 为 0.977 与 0.992 倍。加上 JWT 认证与授权中间件后，单实例 QPS 降到 kxed 的 56.1% 和 52.9%，N=10 为 9.875 与 9.973 倍。独立压测机、公网与 TLS 条件下的服务端饱和容量是 UNKNOWN。

## 框架开销的取舍

相对裸 Axum 与裸 TCP 的固定开销按设计保留，不作为缺陷修改：

| 对照 | 当前比例 | 开销来自 |
|---|---|---|
| HTTP 单实例 QPS | Axum 的约 80%；加 JWT 认证与授权后约 56% | 请求准入 semaphore、request id 与 `RequestContext`、handler 期限、panic 边界、按路由的耗时直方图，以及认证时对服务端记录的复查 |
| 空闲 RSS | Axum 的约 2.6 倍，绝对值多约 12 MiB | Fabric membership 与 mesh、Task 存储连接池与调度器、Presence、Event 与 Resident 的预分配表、Prometheus recorder |
| Fabric 单在途往返吞吐 | 加密前 1 vCPU 上为裸 TCP 的 0.531 倍（64 B，`ef4629c9`）；加密后 `e3868034` 为 0.491 倍（[记录](../docs/verification/2026-10-07-aws-e386.md#容量与对照)） | framing、信用、mailbox 与 handler 调度；加密后另加 Noise record 加密，64 B 上影响小，16 KiB 上见上文「通道对照」 |

这些成本换来的是有界准入、可观测性、停机合同和多进程能力，每一项都对应 SPEC 里的一条合同；去掉其中任何一项都要同时放弃对应的保证。它们是每个请求或每个进程的固定成本，不随实例数放大，HTTP 在分机放置下 N=10 仍接近 10 倍。需要更高单实例吞吐的路由用 `App::axum_router` 挂入时同样经过准入层；固定成本的进一步下降按热点逐项做，前提是不削弱上述合同。

## Dispatch 轻量调用

计算负载的 dispatch 在 N=10 达到 Tokio 均分对照的 95%，在途负载预占能把计算分到全部实例。轻量调用始终留在发起端执行，吞吐却从 N=1 的 449,498 次/s 降到 N=10 的 201,711 次/s，p50 从 51us 升到 300us，App CPU 秒从 0.016 升到 0.039。

执行位置和工作量都没有变，增加的是发起端每次调用的成本。在 kxed-test-01 上单机运行 N=10 复现了这一现象：

- 发起进程每次调用的 CPU 从约 2.0us 升到约 4.0us。
- 9 个空闲 peer 每轮合计只占 2 到 5ms CPU。
- 只含轻量阶段的 `perf` 采样中，发起进程约 28% 的样本落在选路上，其中 `eligible_task_load_snapshot` 16.9%、按负载取最小值 7.8%、快照插入 2.6%、`reserve` 1.2%。

原因是每次调用都要为全部 peer 构造负载快照、锁住预占表，再逐个比较。

本机空闲时，它的排序键已是最小值。选路因此先检查这一情况，命中后直接选本机，不再读取远端负载，也不锁预占表。修复后在同一台机器上与修复前交替各运行 3 轮，每轮 8,192 次调用：

| 指标 | 修复前 | 修复后 |
| --- | --- | --- |
| N=10 吞吐 | 193k 到 233k 次/s | 316k 到 432k 次/s |
| N=10 p50 | 205 到 287us | 47 到 51us |
| N=10 发起进程 CPU | 0.032 到 0.035s | 0.0165 到 0.0176s |
| N=1 吞吐 | 441k 到 464k 次/s | 446k 到 467k 次/s |

修复后 N=10 的发起进程 CPU 与 N=1 相同。10 台分机的 [2026-09-27 记录](../docs/verification/2026-09-27-aws.md) 确认 1 线程 N=10 为 N=1 的 1.025 倍。

同一记录中 N=1 本身从 449,498 降到 191,549 次/s，每次调用 CPU 从约 2.0us 升到约 4.9us，p50 为 306us。`8c025604` 让本机 dispatch 也执行与远端相同的请求帧：参数和应答各做一次 postcard 编解码，信封携带当前操作者。在 test-01 上本机放置交替运行：

| 代码 | N=1、1 线程轻量 dispatch，次/s |
| --- | --- |
| `8c025604^` | 450,885、460,193 |
| `8c025604` | 203,893、199,590 |
| `272b04a` | 434,834、457,439 |
| `ef4629c9` | 202,619、194,794 |

2 与 4 线程时轻量 dispatch 为 33 万至 35 万次/s，与旧记录接近，帧往返的 CPU 由另一个线程分担。各项成本的拆分见本节末尾去分配之后的测量。

`00f2f582` 让本机 dispatch 不再构造请求信封与应答帧，只按信封长度判定帧上限；参数与应答仍各做一次 postcard 编解码，调用在 `run_local_until` 内执行。[2026-09-27 `0bcf2b0d` 记录](../docs/verification/2026-09-27-aws-0bcf2b0.md#b585本机-dispatch-轻量调用)中，同一放置的结果：

| 代码与放置 | N=1、1 线程轻量 dispatch，次/s |
| --- | --- |
| `1ce46acf`，10 台分机矩阵 | 212,792（3 轮 209,915 至 217,869） |
| `1ce46acf`，test-01 本机放置 | 221,685、213,720 |
| `4ce8a5ab`，10 台分机矩阵 | 220,007 |

吞吐为 `ef4629c9` 的 1.11 至 1.15 倍，仍只有 `8c025604^` 的约 0.47 至 0.49 倍，每次调用 CPU 约 4.3 至 4.4us，同轮 Tokio 对照约 2.0us。`4ce8a5ab` 的结果见 [2026-09-27 `4ce8a5ab` 记录](../docs/verification/2026-09-27-aws-4ce8a5a.md#b585本机-dispatch-轻量调用)。

`8c025604^` 的本机路径已经经过 `run_local_until` 的期限计时器与 `catch_unwind`，450k 基线包含这部分成本，回退来自之后新增的工作：

- 参数与应答各一次 postcard 编码。每次编码分配一个 `Vec`，转成 `Bytes` 时长度与容量不等，还要再分配一个共享头。
- 按信封长度判定帧上限时，对空信封做一次 `Size` 序列化，并克隆一次操作者。
- 执行体外包 `within_actor`，`within_actor` 与 `run_local_until` 都是按值接收 future 的 async fn。每层状态机既在参数区保存 future，又在等待点保存一份，任务的 future 因此变大。

本机路径按以下方式去掉这些成本：

- 参数与应答写进线程内复用的缓冲区，解码后放回，稳态下编解码不分配。
- 信封长度按 postcard 规则直接计算，单元测试逐字节对照真实信封。
- `within_actor` 直接返回 task-local 作用域 future。`run_local_until` 只持有调用方就地 pin 的引用，首次挂起时才创建计时器，首个 poll 就完成的调用不访问 timer driver。

参数与应答的编解码往返本身保留，不能省掉。往返可能改变值，例如 `#[serde(skip)]` 字段与自定义 serde 实现，也可能在编码或解码阶段失败，例如自定义实现返回错误或超过帧上限。只做类型检查或尺寸计算，本机就会得到远端不会得到的值或结局。`dispatch_parity` 在本机与远端对照以下结局：帧上限两侧的边界值（system 与已登录操作者各一组）、参数解码 panic、handler panic、应答编码 panic，以及交错创建的调用。

`kxed-dispatch-orchestrator --local-breakdown` 在 1 个 1 线程 App 上交替测量四种方式，按每次调用的 App CPU 差值拆分。[2026-10-06 本机记录](../docs/verification/2026-10-06-d841b260-perf-local.md#dispatch-本机拆分与-s15)在 macOS 宿主上的两次结果。这次测量早于 `977d90d9` 把业务载荷从 postcard 改为 CBOR，当时的输出键是 `postcard_round_trip`，现在的 `payload_codec` 是 CBOR 成本。两者按同一口径拆分，但不是同机配对测量，相隔数天、主机负载不同，只能看量级：

| 方式 | 次/s | 每次调用 CPU，us |
| --- | --- | --- |
| Tokio 直接执行 | 910,901、919,451 | 1.519、1.516 |
| Tokio 加参数与应答 postcard 往返 | 868,621、865,729 | 1.609、1.632 |
| `#[dispatch]`，结构体参数 | 743,328、715,032 | 1.895、1.987 |
| `#[dispatch]`，`u64` 参数 | 798,340、781,595 | 1.769、1.820 |

`812f7512` 上测得去分配之后，本机 dispatch 为同轮 Tokio 对照的 0.78 至 0.82 倍。postcard 往返只占 0.09 至 0.12us，其余 dispatch 路径（信封长度计算、操作者作用域与 `run_local_until`）占 0.29 至 0.36us，结构体参数比 `u64` 参数多 0.13 至 0.17us。1 vCPU 测试机上同一入口的倍数见 [BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)的 dispatch 一行。

CBOR 之后的基线是 [`0c223554` 校准记录](../docs/verification/2026-10-10-0b0f491c-perf-cbor-calibration.md#dispatch-本机拆分)里同一台 macOS 宿主上的一次运行（1 分钟负载约 9）：

| 方式 | 次/s | 每次调用 CPU，us |
| --- | --- | --- |
| Tokio 直接执行 | 870,220 | 1.536 |
| Tokio 加参数与应答 CBOR 往返 | 609,586 | 2.214 |
| `#[dispatch]`，结构体参数 | 539,061 | 2.489 |
| `#[dispatch]`，`u64` 参数 | 729,274 | 1.820 |

完整 dispatch 为同轮 Tokio 的 0.619 倍。按差值拆分，`payload_codec` 为 0.678us，`dispatch_without_codec` 为 0.275us，`struct_arguments` 为 0.669us；CBOR 按字段名编码结构体参数。这一次只跑了一次，与上面 postcard 时期的两次没有配对：`payload_codec` 约为 postcard 时期的 6 倍、`struct_arguments` 约多 0.5us、`dispatch_without_codec` 相当，这三个比较只说明方向与量级，不是 CBOR 成本的定量结论。要定量时在同一台主机上把 `87ebe624` 与 `0c223554` 交替各跑 3 次 `--local-breakdown`。这一成本按体验优先接受，不追优化。

本机有负载时仍走完整选路。每 App 2 或 4 线程时 N=2 没有下降，单核上任何额外工作都会直接降低吞吐。

指定 peer Ask 在 1 线程时高于本机 Ask，4 线程时低于本机 Ask。1 线程的本机 Ask 与发起端控制逻辑共用一个核，远端 Ask 把执行移到另一台机器；多线程时远端往返成本占主导。两种比较都只有一个接收进程，不表示计算分担。

## Event 单发布者扇出

单发布者负载中，一个 1 vCPU 进程为全部 peer 写出同一事件并处理回执，发布端单核成本是主要限制，与前文通道对照的每消息 CPU 成本一致。全发布者把发布成本分到各实例。

2026-09-24 记录中 1 KiB N=2 与 16 KiB N=8 的 callback/s 低于 N=1，主要原因在驱动。App 内的等待命令原先在主线程上执行，每个回调都唤醒它一次。10.50.0.12 作为接收端时，按线程读取 `/proc` 的切换次数与 CPU 时间：

- 1 KiB N=2 的一轮耗时 2.83s。主线程自愿切换 61,049 次，用掉 1.05s CPU。执行 Event 的 Tokio worker 只用 0.44s CPU，被抢占 58,799 次。
- 16 KiB 的一轮里，主线程用 0.90s CPU，worker 用 0.46s。
- 64 B 的一个窗口通常一次读完，主线程平均每个事件切换约 0.2 次，1 KiB 约 1.1 次。

同一 binary 的结果波动也很大：1 KiB N=2 的三轮在 79k 到 132k callback/s 之间。

另一组对照也指向同一机制：只把唤醒条件改成达到窗口目标、等待仍留在主线程时，N=2 的 64 B 从 326k 降到 27k callback/s。最后一个回调唤醒主线程时 inflight 字节还没释放，主线程随后以 `yield_now` 自旋，占满唯一 vCPU 的时间片。

现在等待在 Event 回调所在的 worker 上执行，只在计数达到窗口目标或出现无效、重复回调时唤醒。同一 AWS 环境中，修正前的 binary 运行 4 次完整矩阵，修正后运行 3 次，其中各两次交替进行。下表为各次 3 轮中位 callback/s 的范围：

| 载荷 | N | 修正前 | 修正后 |
| --- | ---: | ---: | ---: |
| 64 B | 1 | 224k 到 237k | 239k 到 242k |
| 64 B | 2 | 314k 到 334k | 346k 到 363k |
| 64 B | 10 | 897k 到 914k | 921k 到 942k |
| 1 KiB | 1 | 130k 到 138k | 118k 到 131k |
| 1 KiB | 2 | 125k 到 138k | 175k 到 186k |
| 1 KiB | 4 | 165k 到 226k | 315k 到 333k |
| 1 KiB | 10 | 234k 到 295k | 586k 到 608k |
| 16 KiB | 1 | 13.3k 到 16.0k | 15.7k 到 17.9k |
| 16 KiB | 2 | 12.9k 到 13.3k | 21.2k 到 23.3k |
| 16 KiB | 4 | 23.6k 到 25.6k | 37.9k 到 39.0k |
| 16 KiB | 8 | 19.8k 到 25.5k | 14.9k 到 19.0k |
| 16 KiB | 10 | 9.1k 到 30.9k | 39.0k 到 43.4k |

全发布者 64 B 的 N=10 在修正前后分别为 2.57M 到 2.69M 与 2.60M 到 2.65M，范围重叠。修正后 1 KiB N=1 略低于修正前，范围有重叠。

16 KiB 在 N≥4 时受实例出站带宽配额限制。在发布机 10.50.0.11 上每 0.25s 采样一次 ENA 计数，再按各轮起止时间归属：

- `bw_out_allowance_exceeded` 只在 16 KiB 阶段明显增加：N=4 每轮 2.8 万到 3.5 万次，N=8 约 9 万次，N=10 11 万到 12 万次。
- 1 KiB 阶段每轮不超过 3,244 次，其余阶段不超过 2,400 次。
- N≥4 的 16 KiB 阶段发布机出站 94 到 305 MB/s。c7gd.medium 为 `Up to 12.5 Gbps` 规格，按 [EC2 带宽说明](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/ec2-instance-network-bandwidth.html)有基线带宽并靠 I/O 积分突发；[第三方规格表](https://calculator.holori.com/aws/ec2/c7gd.medium)列出的基线为 0.52 Gbps，约 65 MB/s。
- N=8 与 N=10 的 16 KiB 阶段 TCP 重传每轮 1,759 到 4,279 次，其中约 97% 为 fast retransmit，RTO 超时每轮至多 1 次。

N=8 的 16 KiB 慢于 N=4 与 N=10，机制尚未拆清：

- 空闲 20s 后先单独运行 N=8，再紧接着运行 N=10。N=8 仍是每轮 9 到 10s、12.8k 到 14.7k callback/s，随后的 N=10 为 37.7k 到 41.3k，所以不是前面阶段耗尽突发积分造成的。
- 换掉 10.50.0.13 与 10.50.0.14 后 N=8 为 16.2k，不是某台接收机造成的。
- N=8 时 App CPU 合计只有 52% 到 59%，每个 32 事件窗口耗时 35 到 40ms；N=10 约 16ms。

窗口停顿与丢包恢复、配额整形之间的具体关系为 UNKNOWN。2026-09-27 的矩阵中 16 KiB N=8 为 64,482 callback/s，高于 N=4 的 35,664，发布机 `bw_out_allowance_exceeded` 在整次运行中增加 249,972 次。

Fabric 改用 Noise record 加密后，单发布者向 N-1 个对端各加密一次同一个 16 KiB 事件。macOS 宿主上与加密前的 `629ed117` 按 N 交替配对各 2 次：N=2 为加密前的 1.04 至 1.14 倍，N=8 为 0.76 至 0.80 倍，N=10 为 0.77 至 0.83 倍。同批 binary 的通道对照里，16 KiB 有窗口时 Fabric 往返只有加密前的 0.61 至 0.64 倍，64 B 不变。N≥8 的下降来自发布端随对端数增长的加密量，见 [2026-10-06 本机记录](../docs/verification/2026-10-06-d841b260-perf-local.md#fabric-加密对照)。

小 N 的小载荷结果还受编排控制 IPC 的位置影响。驱动每个窗口都要与控制进程往返一次，控制进程经 ssh 管道连接 App。在 test-01 上运行 64 B 单发布者 `--nodes 1`：

| 放置 | 代码 | callback/s |
| --- | --- | --- |
| 控制进程在数据库机，ssh 放置 | `f74e0e26` | 108,203、109,202 |
| 控制进程在数据库机，ssh 放置 | `272b04a` | 108,211、108,966 |
| 控制进程在数据库机，ssh 放置 | `ef4629c9` | 107,388、106,307、108,528、109,516 |
| 控制进程在 test-01，ssh 放置 | `ef4629c9` | 175,322、178,405 |
| 本机放置 | `272b04a` | 389,197、402,815 |
| 本机放置 | `ef4629c9` | 402,895、425,805 |

同一放置下三个版本没有差异。控制进程在数据库机时 App CPU 只有 24%，等待控制往返占主要时间。2026-09-24 记录的 234,951 callback/s 与本组任何放置都不一致，那次的控制进程位置为 UNKNOWN。

## SQLite 延迟 Task

F2 在 10 台测试机上全部低于 1,000 Task/s 的门槛：接纳均值 912/s，取消均值 954/s。同一 binary 的即时持久 Task F1d 为 1,469/s，MapReduce F3 为 274 child/s，均通过。F2 每个接纳和取消都是一次独立的 SQLite 写事务，`synchronous=FULL` 下每次提交都等待落盘；驱动逐个 await，group commit 同一时刻只有一个写入可合并。

限制来自测试机本地 NVMe（instance store）的写入带宽。在 kxed-test-01 上用 fio 做 `O_DIRECT` 同步顺序写，每档持续 4 秒：

| 块大小 | NVMe `/data` | EBS 根分区 |
| --- | --- | --- |
| 4 KiB | 23.9 MB/s，167us/次 | 4.2 MB/s，950us/次 |
| 40 KiB | 38.9 MB/s，1,027us/次 | 46.8 MB/s，854us/次 |
| 1 MiB | 39.0 MB/s，26.2ms/次 | 757.8 MB/s，1.3ms/次 |

NVMe 的小块延迟低，但持续写入被限制在约 39 MB/s。空闲 30 秒后的第 1 秒可以写到 73.5 MB/s，紧接着的 1 秒是 45.9 MB/s，5 秒平均回到 38.5 MB/s，行为类似带突发额度的令牌桶。

F2 接纳窗口内（512 次接纳，563ms），`/data` 设备完成 959 次写、共 20.6 MiB，每次接纳约 40.4 KiB：一次插入修改行表、主键、幂等唯一约束和三个二级索引共 6 棵 B-tree，约 9 个 WAL 帧，另有一次 XFS 日志写。折算约 36.7 MB/s，已贴近持续上限。只记录 `fsync` 进出两个 tracepoint 时，窗口内 524 次 `fsync` 平均 903us，其中 600 到 1,000us 占多数；EBS 上为 597us。同一窗口内全部线程的 on-CPU 时间合计约 95ms，其余时间在等 IO。`TMPDIR=/dev/shm` 时单次接纳 p50 为 121us，这就是不含落盘的 CPU 成本。

早先 NVMe 慢于 EBS 与挂 strace 后变快的现象也由此解释。EBS gp3 的单次同步写慢，但带宽更高，40 KiB 的提交不会排队。strace、`perf trace` 与带调用栈的调度采样都会拖慢 F2 之前写入量更大的 F1d，令牌桶在 F2 开始时仍有突发额度，F2 接纳因此升到 1.4k 到 2.3k/s。只采样 `sched_switch` 或 fsync tracepoint 时开销小，F2 仍在 900/s 左右。

已用对照排除的因素：`SCHED_IDLE` 自旋进程占住 CPU 后 F2 不变，排除 vCPU 空闲唤醒；F2 窗口内 `nanosleep` 为 0，SQLite busy handler 没有休眠；`LIBSQLITE3_FLAGS=-DHAVE_FDATASYNC=1` 把 5,587 次 `fsync` 全部换成 `fdatasync` 后，交替各 3 次，NVMe 为 902 对 902/s、EBS 为 1,303 对 1,377/s，写入字节不变，没有采用。

该记录保留 F2 FAIL。之后的 SQL Task schema 做了三处改动：

- 删除 lease 索引。领取窗口的执行中分段依赖它，现已恢复为部分索引，见下文 MySQL Normal 的分析。
- 幂等唯一索引在 SQLite 和 PostgreSQL 上改为部分索引，见 [Task 存储协议](../capabilities/task/STORAGE.md)。
- 保留索引同样改为部分索引。

改动后，无幂等键的接纳只修改 3 棵 B-tree。用 sqlite3 CLI 对 512 次单行插入计数，每次提交的 WAL 帧从 8.06 个降到 3.97 个。

在 kxed-test-01 上，release `kxed-gates --single-process` 与改动前的 binary 交替运行，每次运行前空闲 30 秒。`/data` 各 3 次，EBS 各 2 次：

| 指标 | 改动前 | 改动后 |
| --- | --- | --- |
| F2 接纳，`/data` | 896 到 912/s | 5,453 到 6,196/s |
| F2 取消，`/data` | 955 到 961/s | 3,059 到 3,095/s |
| F1d，`/data` | 1,630 到 1,648/s | 1,860 到 1,885/s |
| F3，`/data` | 367 到 387 child/s | 505 到 515 child/s |
| F2 接纳，EBS | 1,252 到 1,298/s | 1,471 到 1,483/s |
| F2 取消，EBS | 1,061 到 1,090/s | 1,169 到 1,175/s |

另在 `/data` 上各做一次整轮计数，改动前后对比如下：

- 设备写入：300.4 MiB 降到 188.5 MiB。
- `pwrite64`：133,283 次降到 80,749 次。
- `fsync`：5,549 次对 5,641 次，基本不变。

EBS 受单次同步写延迟限制，F2 接纳提升约 15%。`/data` 上 F2 的增幅远大于写入量的降幅，设备层机制没有单独测量，记为 UNKNOWN；门槛是否通过以实测为准。

F2 的 due latency 从 14 到 23ms 变为 45 到 56ms，仍在 250ms 门槛内。到期的延迟任务只由 100ms 周期轮询领取，latency 取决于提交时刻落在轮询周期的哪个位置。F2 前段耗时从约 1.1s 缩短到约 0.25s，这个位置随之改变。按 F2 开始时刻推算，两组内部各自的轮询相位在 3 轮中保持一致，偏差不超过 2ms。

## 相对 272b04a 的单实例回退

test-01 上本机放置、每个版本 3 次 `kxed-gates --single-process`，每次前空闲 30s。表内为 3 次均值，完整数据与交替顺序见 [2026-09-27 `0bcf2b0d` 记录](../docs/verification/2026-09-27-aws-0bcf2b0.md#b587272b04a-与-0bcf2b0d-同机-ab-与二分)。

| 代码 | 序号 | B1，tell/s | F1d，Task/s | F2 接纳，Task/s | F3，child/s |
| --- | ---: | ---: | ---: | ---: | ---: |
| `272b04a` | 0 | 2.400M | 1,860 | 6,078 | 489.6 |
| `d1bf3b1a` | 6 | 2.371M | 1,875 | 6,074 | 486.4 |
| `dc39ec3a` | 7 | 2.387M | 1,831 | 5,699 | 496.0 |
| `dbc1ffc7` | 83 | 2.385M | 1,791 | 5,639 | 479.6 |
| `6833a6ea` | 163 | 2.347M | 1,777 | 5,634 | 478.3 |
| `ef4629c9` | 165 | 2.296M | 1,791 | 5,659 | 484.9 |
| `0bcf2b0d` 去掉 `1d3c0249` | 173 | 2.345M | 1,800 | 5,552 | 483.5 |
| `0bcf2b0d` | 173 | 2.309M | 1,757 | 5,584 | 414.2 |

- F2 接纳在 `dc39ec3a` 下降 6.2%。该提交让 Task 与 Cron 按提交者身份执行，Task 存储增加审计列，每次接纳多写这些列。
- 在 SQLite 上，`dc39ec3a` 让每次接纳的 INSERT 多出 6 列：两个 `strftime` 生成的约 30 字节 TEXT 时间戳、两个 actor id，以及两个 actor type 字符串，每行增加约 90 字节。领取和完成的 UPDATE 各多写 `updated_at`、`updated_by_id` 和 `updated_by_type`。每次读取记录时，还要多解码 `created_by_*` 并还原 `Actor`。接纳没有增加语句，但每次接纳会重复计算两次 actor stamp。主键是随机 UUID 文本，行变大后每页容纳的行数变少，页分裂更多，WAL 的写入量也随之增大。这是 F2 接纳和 F1d 第一段下降的候选机制，各项的实际占比为 UNKNOWN。
- F1d 的下降分三段：`dc39ec3a` 约 2.3%，`dc39ec3a` 之后到 `dbc1ffc7` 之间约 2.2%，`1d3c0249` 约 2.4%。中间一段的提交没有定位，为 UNKNOWN。
- 静态审阅中间一段后，只有 `8135b059`（settle 改为事件驱动）在 F1d 的每个 Task 上增加了固定工作。每次执行都要向 `Signals` 登记一个 reader，包括一次加锁、一次 HashMap 插入和一个 `watch` channel 分配，释放时再加锁移除。执行开始时对刚领取的记录做的一次 `inspect` 在该提交之前就存在。`731c750c` 与 `9aa03634` 只改变失败重试与 linked watch 的唤醒方式，F1d 的成功路径不经过这些分支。这段下降来自哪一个提交仍需二分，为 UNKNOWN。
- F3 在 `1d3c0249` 下降 14%。该提交恢复 lease 索引，并让领取按 ordinal 分段读取图。`4ce8a5ab` 把 SQLite 的分段读取改为一条带 ordinal 范围的聚合语句后，10 台 `--single-process` 的 F3 均值从 410.1 升到 499.4 child/s，见 [2026-09-27 `4ce8a5ab` 记录](../docs/verification/2026-09-27-aws-4ce8a5a.md#sqlite-f3)。该次没有在 test-01 上做同机 A/B，相对 `272b04a` 的差异是否消除为 UNKNOWN。
- B1 到 `dbc1ffc7` 为止都在 2.37M 以上，`6833a6ea` 及之后的 4 个版本为 2.30M 至 2.35M。下降约 2% 至 4%，发生在 `dbc1ffc7` 之后、`6833a6ea` 及之前的 80 个提交里，具体提交为 UNKNOWN。`6833a6ea` 之后各版本的差异在 3 次测量的范围内。
- 这 80 个提交里，B1 热路径（`tell(Dest::Local)` 的接纳、flume 入队、local worker 出队与 route）只有 `64cbf37e` 一处代码变化：local worker 的每次 route 改经 `route_tell_contained`，多一层 `catch_unwind`。无 panic 时它只多一次参数搬运，不含原子操作、锁、分配或时间调用。同一区间的 metrics 新字段、ask/ack 表、seed 刷新与 session 关闭原因都不在 B1 路径上，依赖锁文件没有变化。
- B1 对不相关代码的变化也敏感：`6833a6ea` 到 `ef4629c9` 只改了 livecell，B1 仍从 2.347M 变为 2.296M；去掉 `1d3c0249` 这个 Task 提交后，`0bcf2b0d` 从 2.309M 变为 2.345M。约 2% 的差异可以只来自 binary 布局，B1 的回退有多少来自 `64cbf37e` 为 UNKNOWN。
- local worker 每处理一条消息都要经过一次 `tokio::select!`，并新建一个 `close_notify` 的 `Notified`；被轮询到时它要对 Notify 的状态字做 CAS，并加锁登记、注销 waiter。现在 worker 被唤醒一次后用 `try_iter` 连续处理最多 64 条，`Notified` 在循环外只登记一次。Tell 仍由同一个 consumer 按 FIFO 执行，byte budget 与 inbound lease 仍在每条消息 route 时释放，队列容量与 Busy 语义不变。该改动（`1ac493d1`）在本机 macOS 18 核上做了配对实测（2026-10-07）：`1ac493d1^` 与 `1ac493d1` 的 release `kxed-gates --single-process` 交替各跑 3 次，B1 分别为 3.467M、3.553M、3.408M 与 4.499M、4.836M、4.726M tell/s，中位数 3.467M 对 4.726M，升 36%，三对的比值为 1.30 至 1.39。

二分共 6 个测量点，序号为 `272b04a..0bcf2b0d` 中的位置。受步数限制，F1d 中间段与 B1 的范围没有继续缩小。

本节相对 `272b04a` 的 B1 约 2% 至 4%、F1d 约 7%、F3 同机 A/B 是已接受的回退，只记录、不再二分。之后相对 `cb9cede9` 的 F1d、F3 下降没有同机 A/B，登记在 [BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)，不属于这里的已接受范围。perf-smoke 的比值上限以之后的状态为基线，只拦在此之上的较大回退。`1ac493d1` 的 `try_iter` 批处理是改进而非回退，本机配对实测见上文。

## S16 Livecell 事件往返的回退

AWS `cb9cede9` 的 S16 N=1 低于下限，当时怀疑的是 `18f73438`（WS 命令接收确认帧）、`43d95048`（推送通道字节预算与共享载荷）与 `579b769d`（通知渲染移出 sessions 锁）。本机二分的结论是这三个提交都不在 S16 的每事件路径上，回退来自更早的命令执行面与 WebSocket 读泵改动。测量方法与原始数据见 [2026-10-06 `cc4cbfa9` 本机记录](../docs/verification/2026-10-06-cc4cbfa9-local.md)。

- 确认帧只在 connect 帧的 payload 带 `ack: true` 时才发送。浏览器 runtime 会带上这个字段，S16 驱动的 connect payload 是 `{}`，所以 S16 每个事件仍只有一次写出，确认帧不在计时路径里。确认帧必须早于 handler 执行写出，浏览器的命令期限据此区分半开 socket 与慢 handler，因此不能并入随后的 morph 回执。
- `43d95048` 只改推送路径，S16 不产生推送；`579b769d` 改的是每条连接一次的 connect，以及导航时传入的期限参数。

本机吞吐受同一主机其他会话的负载影响，load 从 8 升到 38 时同一 binary 的 3 次中位数可以相差一倍。二分因此以每操作退休指令数为主：S16 worker 跑 5s 窗口，`/usr/bin/time -l` 给出进程的退休指令数，除以窗口内完成数。指令数含 warmup 与启动，各 revision 口径相同；它在 load 25 至 41 之间的 3 次运行相差不超过 3%。

| 代码 | 序号 | 每操作指令（千条，3 次中位数） | 与上一行之差 |
| --- | ---: | ---: | ---: |
| `bcbec996` | 0 | 294 | |
| `a1df8e2a^` | 15 | 291 | -3 |
| `a1df8e2a` | 16 | 315 | +24 |
| `359ec3ea^` | 38 | 333 | +18 |
| `359ec3ea` | 39 | 352 | +19 |
| `e07745e2` | 47 | 353 | +1 |
| `ef1a5ed0` | 55 | 359 | +6 |
| `df44e3bc` | 58 | 379 | +20 |
| `041fce6d^` | 62 | 391 | +12 |
| `041fce6d` | 63 | 385 | -6 |
| `18f73438^` | 103 | 398 | +13 |
| `18f73438` | 104 | 389 | -9 |
| `43d95048` | 126 | 394 | +5 |
| `579b769d` | 182 | 398 | +4 |
| `4a0a9df6` | 1032 | 351 | -47 |
| `cc4cbfa9` | 1033 | 323 | -28 |

- `a1df8e2a` 让 WS 命令在 `tokio::spawn` 出的独立 task 里执行，调用方 await 它的 JoinHandle，每个事件多一次 task 创建与跨 task 唤醒。
- `359ec3ea` 让连接 owner 驱动读泵，入站帧经一条容量为 1 的 mpsc 交给 handler，每帧多一次 channel 往返与唤醒。
- `df44e3bc` 把 Remount 等写命令也登记进 task group，`ef1a5ed0` 给每条命令加了页锁与执行两个 `tokio::time::timeout`。
- `df44e3bc..041fce6d^` 与 `041fce6d..18f73438^` 两段各多约 12k，区间内与 S16 路径直接相关的提交没有找到，可能来自 binary 布局，归因为 UNKNOWN。
- `18f73438`、`43d95048`、`579b769d` 三步的差在 ±9k 内，与 3 次运行的波动同量级。
- `579b769d..4a0a9df6` 下降 47k，主要来自 `7c14d89b`：写命令改用 `PluginTasks::detachable` 在调用方 task 里执行，只在调用方离开时才转交 task group。

`4a0a9df6` 的 `sample` 采样中，`kxed_core::plugin::task_group` 的 `detachable` 与 `finish_task` 每个事件各取一次 `TaskGroup.state` 的 parking_lot 锁，16 条连接并发时进入 `lock_slow` 后 `cthread_yield`。`swtch_pri` 占去掉等待类后活跃样本的 9.1%，基线为 0。`_platform_memmove` 占 9.0%，基线为 2.3%，来自命令 future 按值经过 `catch_unwind`、tracing span 与 `detachable` 时的整块拷贝。

`cc4cbfa9` 在 plugin 内消除了两处：

- 命令 future 在创建时装箱，之后各层只搬一个指针。同负载下 memmove 的活跃样本份额从 9.7% 降到 5.8%。
- WS 入站的每条命令帧原来都先按探活帧做一次整帧 JSON 反序列化（`a62da427` 引入），现在先查 `"$kxed"` 键名，不含时直接跳过。

线格式与浏览器 runtime 没有变化。修复后每操作指令数比 `4a0a9df6` 少 8%，仍比 `bcbec996` 多 9.8%。剩余部分的归属：

| 来源 | 位置 | 估计 | 结论 |
| --- | --- | --- | --- |
| task group 每事件两次加锁、HashMap 插入删除与并发下的锁让出 | `crates/core/src/plugin/task_group/` | 本机约 5% 的活跃样本在锁让出上；AWS 1 vCPU 上约 1.3% | 功能补齐（`df44e3bc`）：写命令登记进 task group，drain 才能等到调用方中途离开后转交的命令跑完，不截断已写 store 的副作用。两次加锁分别是准入加登记与摘除，准入必须与登记在同一把锁内，否则 `request_stop` 之后仍可能插入晚到的 task；去掉其中一次要换掉 task group 的在途集合，保留 |
| 读泵的每帧 mpsc 往返 | `crates/core/src/transport/ws/pump.rs` | 本机约 +19k 条每操作；AWS 约 0.6% | 功能补齐（`359ec3ea`）：tungstenite 只在读 socket 时写出 pong 与 close 回复，读泵由连接 owner 驱动，只推送不读取的 handler 也能应答 ping 与 close；mpsc 是读泵与 handler 之间唯一的交接，容量 1 同时承担背压，保留 |
| 两个命令期限的 timeout 包装与 `LivecellRuntime::handle` 内部的 future 拷贝 | `plugins/livecell/engine/src/runtime/dispatch/` | 本机约 +6k 条每操作，engine 内 memmove 仍占约 3% | 功能补齐（`ef1a5ed0`），期限已合并：页锁等待与命令执行共用一个截止时刻，命令总耗时以 `command_timeout` 加 100ms 裁决宽限为界，等锁不再另取时钟与另起一段期限。等锁与执行仍各有一层 timeout：等锁超时只拒绝等锁者，执行超时要摘除 page，两者结局不同。本机 S16 `cpu_us_per_op` 各跑一次对照（与下表请求侧单次解码同一批改动）：`6178835d` 58.13µs，改后 56.98µs，低 2.0%，测量时负载均值 8 至 11，单次差距在噪声内；AWS 数字 UNKNOWN |
| 响应侧：`remember_processed` 的响应计长、`finalize_command_response` 成功路径的整份校验、去重环保存的整条响应克隆 | `plugins/livecell/engine/src/runtime/dispatch/mod.rs`、`plugins/livecell/engine/src/runtime/budget.rs` | AWS 约 2.2% 与 2.6%，克隆未单列 | 已改，AWS 未复测：成功路径只调用一次 `encode_response`，去重计长用这次编码的长度，去重环与返回值共享同一个 `Arc<ServerMessage>`；`LivecellRuntime::handle_decoded` 把这份字节交给宿主发送，每事件只编码一次、不克隆整条响应 |
| 请求侧：解码后 `handle` 再跑一遍字段校验并对整条 `ClientMessage` 计长，`remember_processed` 再对它计长一次 | `plugins/livecell/engine/src/protocol/client.rs`、`plugins/livecell/engine/src/runtime/dispatch/mod.rs` | 未单列，两次都是只计数不分配的序列化 | 已改，AWS 未复测：`LivecellRuntime::decode_command` 校验一次并记下原始字节长度，`handle_decoded` 不再校验，去重环与退役回放的计长直接用这个长度。`kxed-plugin-livecell` 的 HTTP、WebSocket 与跨节点转发都走这条路径；宿主自建的 `ClientMessage` 经 `handle` 或 `handle_encoded` 时校验并计长一次。每连接一次的 connect 与 remount 仍在解码后由 runtime 再校验一次，不在事件路径上 |
| 未定位的两段 | `df44e3bc..18f73438^` | 约 +25k 条每操作，UNKNOWN | UNKNOWN |

每事件 ack 帧不在这张表里：S16 驱动不请求确认帧（见上），它不在 S16 的计时路径上。

吞吐对照只能在负载低时比较。第一次二分在 load 8 至 17 下运行，`bcbec996` 3 次中位数为 96,165/s，`4a0a9df6` 为 82,821/s，比值 0.86。修复后的配对测量开始时 load 9.1，运行中升到 34，`bcbec996` 为 77,754、72,669、59,991/s，`cc4cbfa9` 为 84,753、56,437、58,957/s。各轮负载不同，这组数据不能给出可信的比值，「`cc4cbfa9` 不低于 `bcbec996` 的 0.95 倍」为 UNKNOWN。按每操作指令数折算的比值约为 0.91，前提是两者 IPC 相同、吞吐受 CPU 限制。每事件回执在全部 revision 上都是 326 至 327 字节，没有变化。

S16 的回退守卫是 BENCH 第 3.9 节的每事件预算，判定值是 N=1 各轮的中位数：
- 每操作进程 CPU 上限只在本机放置、校准画像（`Mac17,6`，18 逻辑核）上判定，其他机型或核数记 UNKNOWN；它拦得住 86.6µs 以上的回退，拦不住 71.1µs 那一级，取值与理由见 [BENCH 第 3.9 节](../docs/BENCH.md#39-性能面)。
- 每事件回执字节上限 359 B，任何放置都判定。

perf-smoke 也运行 S16 并检查这两项。AWS 下限的基线 26,908/s 测于确认帧引入之前，S16 驱动不请求确认帧，所以基线与当前代码的每事件写出次数相同。

AWS c7gd.medium 上的 profile 见 [2026-10-08 AWS S4 与 S16 profile](../docs/verification/2026-10-08-aws-s4-s16-profile.md#s16)。`5ee01122` 去掉了三处：tungstenite 每次读 socket 前把 128 KiB 默认读缓冲清零（memset 占 3.07%），读缓冲改为 8 KiB；`encode_response` 在校验时与编码时各序列化一次响应，现在只序列化一次；`validate_with_limits` 为比较长度分配整份 JSON，现在只计数。S16 从 17,604/s 升到 19,284/s，仍低于 21,000/s。每事件指令比 `cb9cede9` 少 54k，前端停顿多 15k 至 20k 周期，与 S4 的第二层同源。剩余可去掉的序列化（`remember_processed` 的两次计长约 2.2%，`finalize_command_response` 的校验约 2.6%）不足以补上 8% 的差距；基准驱动的客户端占 25.7%，task group 的两次加锁约 1.3%，读泵 mpsc 约 0.6%。

`d12a3841` 的 AWS 3 轮中位数 20,603/s，比 21,000/s 下限低 1.9%（[BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)）。下限按第 3.9 节的规则取基线 26,908/s 的 80%，基线来自 2026-09-29 的 AWS 运行。下限暂不调整，理由如下：
- `remember_processed` 计长与 `finalize_command_response` 校验在 AWS 上合计约 4.8%，已大于 1.9% 的差距。这两项与请求侧的重复校验、重复计长都已在 engine 里改掉（上表），改后的 AWS 复测 `c0474457` 没有测到回升，S16 仍低于下限，数字见 [S16 下限的证据与复测](../docs/BENCH.md#s16-下限的证据与复测)。
- 两层命令期限已合并为一个截止时刻，改后只有上表的一次本机对照，差距在噪声内；AWS 占比 UNKNOWN，不计入这 4.8%。
- 还有一段约 25k 条每操作的来源是 UNKNOWN。

剩余部分没有全部归到已接受的功能补齐，按「门禁 FAIL 要追」保留登记。复测流程：达到下限则删除已知问题里的 `livecell-s16-residual-cost`；仍低于下限，且剩余部分只剩上表的功能补齐与 UNKNOWN 段，就以那次实测为新基线，按第 3.9 节的 80% 规则重定下限，并写明旧下限 21,000/s 来自 2026-09-29 的基线。

## 相对 cb9cede9 的 1 vCPU 单实例回退

AWS `e3868034` 记录中 S4、S13 的 N=1 低于下限，单实例 HTTP 与轻量 dispatch 也下降。OrbStack 容器限 1 个 CPU 做了同机二分，测量方法与原始数据见 [2026-10-07 1 vCPU 二分记录](../docs/verification/2026-10-07-perf-1vcpu-bisect.md)。

| 面 | 容器内 `d4e17c46` / `cb9cede9` | 来源 | 修复后 / `cb9cede9` |
| --- | ---: | --- | ---: |
| S13 | 0.905 | `b797d009` 约 7.6%，`efe29e85` 约 2% | 1.054 |
| 单实例 HTTP（1 连接） | 0.834 | `b61515b8` 约 3%，`cb6aa339..6c3fb552` 约 5%，`b32fb342` 约 7% | 0.886 |
| S4 kxed | 0.882 | 分散在多个区间，约四分之三与 plain 同源；AWS 上另有缓存缺失一层，见下文 | 0.913 |
| dispatch | 0.93 | 未定位；AWS 上的下降更大，见 [已知问题](../docs/KNOWN-ISSUES.md) 的 `dispatch-1vcpu-regression` | 未修改 |

- `b797d009` 把 Resident 本机调用从 `#[resident]` 生成的类型化枚举改为「消息键加 postcard 消息体」，经登记表找到处理函数。每次调用多出消息与 reply 的编码、一次装箱的处理函数 future、一次 SipHash 查表和 reply 转 `Bytes` 时的共享头分配。
- `efe29e85` 的慢 poll 计数让每次 handler poll 多读两次时钟。容器里时钟读取占 S13 全部样本的 29%。
- `b32fb342` 让 HTTP 对照组开启 management 端口，与生产部署一致。此时公网端口多一层 `from_fn`，每个请求克隆并装箱下游 service、再装箱两层 future。
- `b61515b8` 起每个 HTTP 请求有 request id、trace 解析、handler 期限、延迟直方图和慢 poll 计时，比 `cb9cede9` 多 5 次时钟读取、多次头查找与分配。这些是功能补齐，只收回了头名解析一项。`cb6aa339..6c3fb552` 的 110 个提交没有继续二分，归属为 UNKNOWN。

修复：

- `b37455b4`：业务端口的 operations 路径隔离改在 `HttpAdmission` 内、准入之前判断，去掉 `from_fn` 层，行为不变。
- `72442e05`：`x-request-id` 与 `traceparent` 用预构造的 `HeaderName` 查找与写入。
- `1b2a8ae1`：重试退避的熵在第一次退避时才计算，成功的调用少一次 blake3 key digest；本机调用的应答等待与 owner 侧 handle 期限复用已读的时刻；消息与 reply 按编码长度一次分配；处理函数表改为有序表二分。
- `eca4d8a2`：只有一个 cookie guard 时直接等待会话认证，不分配 `join_all` 槽位。

[2026-10-08 AWS 记录](../docs/verification/2026-10-08-aws-ca70.md) 在 `ca70bcb7` 上复测：S13 N=1 为 323,996/s，是 `cb9cede9` 的 1.027 倍，回到 290,000/s 下限之上；单实例 HTTP 的 kxed 为 Axum 的 70.4% 与 68.8%（`e3868034` 为 66.0% 与 62.6%）；S4 与 `e3868034` 持平，原因见下文。

AWS 上 S4 在 `e3868034` 为 `cb9cede9` 的 0.68 倍，含上面四个修复的 `ca70bcb7` 为 0.654 倍，容器里只有 0.88 倍。[2026-10-08 AWS S4 与 S16 profile](../docs/verification/2026-10-08-aws-s4-s16-profile.md) 在 c7gd.medium 上同机交替计数，给出多出的部分：

| 每请求，S4 kxed | `cb9cede9` | `ca70bcb7` |
| --- | ---: | ---: |
| 周期 | 85k | 122k |
| 指令 | 146k | 164k |
| 前端停顿周期 | 36k | 66k |
| L1i refill | 8.0k | 10.2k |
| L1i TLB refill | 233 | 512 |
| L2 refill | 410 | 780 |
| 内核周期（内核指令两边都约 32k） | 26k | 35k |

- 第一层是多出的约 17k 条指令，与容器里的 12% 对应。
- 第二层是缓存缺失：每请求经过的代码变多后超出 Graviton3 的 64 KiB L1i 与 1 MiB L2，前端停顿多约 30k 周期，内核执行同样的指令也慢约 40%。容器所在的 Apple M 系列 L1i 为 192 KiB，看不到这一层。
- fat LTO 只收回 11%，用 1.98.1 重编 `cb9cede9` 不变慢，所以布局与编译器都不是主因。

修复是 `88ed7a11`（`serve` 前 `with_state`，handler 不再每请求转换成 `Route` 并重放 layer）与 `d48d3375`（session、auth、authz 的 `from_fn` 改为手写 tower Service，session 三层收口合成一层）。S4 每请求分配从 205 次降到 119 次，指令降到 131k，c7gd.medium 本机放置的吞吐为 `cb9cede9` 的 0.90 至 0.99 倍；前端停顿仍比 `cb9cede9` 多约 5k 周期，同一 binary 相邻几分钟相差约 10%。再加上下一段 `c32bea97` 的公共路径修复后，`d12a3841` 的 ssh 放置达到 32,000/s 下限，余量与测量前提见 [BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)的 S4 一行。

无鉴权公共路径的增量有三处：每请求读 6 次 vDSO 时钟（`cb9cede9` 为 1 次）；`DefaultBodyLimit` 单独一层 route，每请求多 3 次分配并让 axum 多深拷贝一次下层 service；准入 service 每请求被克隆时 `CancellationToken` 的克隆与析构各加一次锁，连接每次唤醒还要 poll 停机与 goaway 两个 future。`c32bea97` 让准入只读一次时钟并复用到慢 poll、直方图与期限，body 上限并入准入层，取消 token 按需分配，连接信号只在自身被唤醒时 poll，冷路径标 `#[cold]`。修复后 S3 每请求 malloc 从 34.0 次降到 28.7 次（`cb9cede9` 30.1），S4 指令 111k 至 113k、malloc 94.8 次（`cb9cede9` 133k、157.9）；c7gd.medium 本机放置五轮交替中，S3 为 `cb9cede9` 的 0.984 倍，HTTP 对照 0.961 与 0.965 倍，S4 kxed 为 1.093 倍。剩余差距在前端停顿与 iTLB 缺失（S3 用户态 104 对 84 次/请求）。测量时刚写入磁盘的 binary 未经页缓存预读，iTLB 缺失是预读后的 3 到 4 倍，A/B 前要先清页缓存；`benchmark/aws/run.sh` 的 `push-bin` 结束时清一次，见 [BENCH 第 3.8 节](../docs/BENCH.md#38-实例放置与单实例基线)。数据见 [HTTP 公共路径记录](../docs/verification/2026-10-08-aws-http-path.md)。ssh 放置的复测结果见 [2026-10-08 `d12a3841` AWS 记录](../docs/verification/2026-10-08-aws-d12a.md)；单实例 HTTP 与轻量 dispatch 相对 `cb9cede9` 剩余的差距登记在 [已知问题](../docs/KNOWN-ISSUES.md) 的 `http-1vcpu-fixed-cost` 与 `dispatch-1vcpu-regression`。

`d12a3841` 之后公共路径又加了每请求与每响应的工作，主体在 `f44105c8`（提交说明见 `3f9ce0ca`），`c558e69b` 与 `7bda5753` 有后续修改：每个非 operations 请求查一次来源 extension、构造长响应并发闸门，有请求体时接上进程级请求体字节计量（`7bda5753` 起为原子计数）；每个非 gRPC 响应读 Content-Type 比较前缀，`AdmittedResponse` 多一个字段，future 随之变大；连接 IO 外加写期限包装。这些是功能补齐，按上文的机制在 Graviton3 上可能再增加前端停顿。改后只有本机同轮比值，AWS 上没有测量，状态见 [BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)的 S4 一行。

AWS 的 dispatch 拆分每个样本只有 8,192 次调用，在 1 vCPU 上窗口只有十几毫秒，结构体参数的 2.165us 在容器里是 0.29us，可信度为 UNKNOWN。

## 持久 Task 等待

持久 Task 的计算在领取实例执行，结果写入共享存储。提交端必须从存储读到终态，不能把某条网络提示当成执行成功。没有跨进程提示时，空闲领取者和远端结果等待者依赖默认 100ms 轮询。

在 macOS 宿主上使用相同 Redis、binary、CPU handler 与固定 512 次计算，只改变轮询间隔。100ms 时 N=10 Normal 为 N=1 的 4.107 倍，10ms 时为 7.946 倍；N=10 的结果可见性 p95 分别为 103.7 至 131.2ms 和 21.5 至 27.0ms。这证明轮询等待是可观测限制，默认轮询仍为 100ms。

接纳和完成后，框架通过现有 Fabric 连接发送有界、可丢的存储变更提示。接纳标记只轮转给一个额外成员，包含完成 TaskId 的批次发给其他全部成员。提示不传送结果、不改变租约，不重试或再次转发；拥塞和断线仍依靠轮询。

持久领取分为两个 lane：lane 0 领取 Normal 与图子任务，lane 1 领取图根。接纳只唤醒对应 mode 的 lane。到期时间晚于当前时间的接纳不唤醒领取，因为此刻领取只会读到空集，并把下一次轮询推后一个完整间隔。结果等待者先订阅完成提示再读取状态，读取期间到达的提示不会丢失。

## SQL 连接往返与提交

`cb9cede9` 的 PostgreSQL Normal N=10 比 `cde83589` 低约 15%。在加了 pg_stat_statements 与 150us netem 的专用 PostgreSQL 上与 `cde83589` 交替运行，按每 Task 的语句次数与 `xact_commit` 定位：Normal N=1 每 Task 的提交由 8.0 升到 15，其中 7.7 至 7.8 个是回池探测 `SELECT now() = statement_timestamp()`。探测之后 sqlx 还按原样 ping 一次，PostgreSQL 连接池又在每次取出前 ping 一次，每次借用连接在语句之外多付 3 个往返，原先是 2 个；回退前的 binary 能跑完 N=1 各段，回退后的 binary 5 次中 4 次在首批接纳上因拿不到连接而失败。修复保留探测，探测通过后不再 ping，PostgreSQL 只对空闲 1s 以上的连接在取出前探活；Normal N=1 由 35.3 升到 56.7 至 67.5 Task/s，两项只带一项时为 44.6 至 47.1。探测仍是每次交还一个只读隐式事务，不写 WAL。

MySQL 的接纳、开始检查点与结算合并为 group commit。默认落盘的专用 MySQL 上，N=1 每 Task 的 redo fsync 为改动前的 0.54 至 0.62 倍，`Com_commit` 为 0.68 倍，没有死锁；Normal N=1 吞吐为 0.65 至 0.76 倍。默认 4 条连接时只有 2 条批次通道，批内语句依次执行，而改动前的写入分散在 4 条连接上，MySQL 自身也会合并并发事务的 fsync；本机提交 fsync 不是 N=1 的限制。[`3d7190e5` 记录](../docs/verification/2026-10-06-d841b260-perf-local.md)中两组 binary 的 N=4、N=10 在本机都在首批接纳上失败；随后的 [`29290e3b` 记录](../docs/verification/2026-10-06-29290e3b-local.md#第-36-节kxed-task-orchestrator-mysql)在 group commit 下第一次跑完 N=1、4、10，但用的是与其他负载共用的测试实例，本机倍率不判阈值。AWS 参考环境的专用 MySQL 上，[`e3868034` 记录](../docs/verification/2026-10-07-aws-e386.md#mysql-group-commit-后的-n1-与-n10)的 Normal N=1 与 N=10 与 `cb9cede9` 持平（N=10 为 N=1 的 5.443 倍）；MapReduce N=10 只有 N=1 的 1.929 倍，N=4 与 N=10 为 `cb9cede9` 的 0.70 与 0.74 倍，行锁等待反而减少，瓶颈是否为批次通道排队见 [已知问题](../docs/KNOWN-ISSUES.md) 的 `task-mysql-group-commit-throughput`。

## SQL 领取

领取在一个事务内完成选取、图配额核对和租约写入。候选来自有界窗口，每个未结束状态沿 `(namespace, state, due_unix_millis, id)` 索引有序读取后归并，首页窗口为领取上限的 4 倍；被图配额或其他领取者挡住时按 keyset 读下一页，PostgreSQL 与 SQLite 的后续页逐页翻倍到 64。PostgreSQL 在候选键内 `FOR UPDATE SKIP LOCKED`，MySQL 按主键分批加锁，SQLite 在 group commit 的写事务内领取。完整合同见 [Task 存储](../capabilities/task/STORAGE.md)。

AWS 上首轮 PostgreSQL 矩阵在 N=1 出现 1 次 `operation="claim"` 存储错误，D4 判为 FAIL。开启 `auto_explain` 后，39 条 100 至 515ms 的慢语句全部是候选扫描。候选的图统计用关联子查询从 child 查任务记录，新 namespace 的统计把 namespace 条件估计为 1 行，所有以 namespace 开头的索引代价相同。优化器为每个 child 选择只有 namespace 条件的幂等键索引：一条语句中 `loops=448`，每次 `Rows Removed by Filter: 1071`，单条耗时 509.6ms。一次领取累计超过 1s 的 `control_timeout`，领取以 `Unavailable` 结束并记录存储错误。

本机用只含 1 行的 ANALYZE 复现了同一计划。修复不使用 planner hint、不关闭 nested loop、不增加连接或延长期限。图归属、图配额和子任务分页改为只带常量键的单表语句；PostgreSQL 的 child 统计也拆成 child 链接与任务状态两条单表语句，由进程配对。同样的过期统计下，每条语句至多扫描一次 namespace，不再随候选数或 child 数放大。

之后的交替 A/B 中 PostgreSQL 矩阵仍间歇出现 `operation="claim"` 错误，多在 N=8 与 N=10。逐页计时显示慢领取为 650 至 700ms，由 8 至 10 页组成，每页约 45ms。执行槽只剩 1 个时每页只锁 1 行；这一行常是某张图的 child，而该图 root 正被其他领取者锁住，整页因此被跳过，下一页又挑到同一张图的 child，`CONTENDED_RETRIES` 再把整次扫描重复。本机把 4096 个 child 排在一个就绪任务之前并锁住 root，旧实现的领取直接返回空，就绪任务被饿死。修复让领取在同页继续对其余候选取行，并把被跳过的 root 在本次领取的后续页整图排除。交替 5 次中基线 4 次 FAIL，修复 5 次全部 PASS，N=8 MapReduce 固定批次中位数从 328.7 升到 606.3 child/s，见 [验收记录](../docs/verification/2026-09-25-claim-contended-root.md)。

MySQL 在 REPEATABLE READ 下沿用领取事务首次读取的快照，root 锁之后读不到上一个持有者刚提交的租约，因此领取事务使用 READ COMMITTED。存储测试也暴露了相同的锁语义：测试在共享库上用 REPEATABLE READ 做范围 UPDATE，会在相邻 namespace 的首行加 `X,GAP` 锁，阻塞其他测试的接纳与 `SKIP LOCKED` 领取。测试改为按 namespace 过滤并在 MySQL 上使用 READ COMMITTED，`performance_schema.data_locks` 中只剩表级 `IX` 锁。

## SQL 领取修复的代价

修复让 PostgreSQL 矩阵从 FAIL 变为 PASS，存储错误为 0，但 MySQL 与 SQLite 的吞吐下降。下表在同一 AWS 环境、相同负载与配置下对照同日较早的 binary。MySQL 两个 binary 之间的产品代码差异只有上一节的图候选统计改写；SQLite 的较早数据来自更早一次构建，其间还有其他 Task 改动。

| 测量 | 较早 binary | 最终 binary | 最终 / 较早 |
| --- | ---: | ---: | ---: |
| MySQL Normal N=1，Task/s | 109.00 | 102.40 | 0.939 |
| MySQL Normal N=10，Task/s | 790.38 | 731.94 | 0.926 |
| MySQL MapReduce N=1，child/s | 105.92 | 80.87 | 0.763 |
| MySQL MapReduce N=4，child/s | 372.13 | 182.74 | 0.491 |
| MySQL MapReduce N=10，child/s | 385.53 | 236.37 | 0.613 |
| SQLite F1d，Task/s，10 台均值 | 1,602 | 1,469 | 0.917 |
| SQLite F3，child/s，10 台均值 | 354.1 | 274.5 | 0.775 |
| SQLite F2 接纳，Task/s，10 台均值 | 1,150 | 912 | 0.793 |

较早 binary 的 PostgreSQL 矩阵因领取超时没有完成，无法给出同口径对照；最终 binary 的 PostgreSQL N=1 Normal 与 MapReduce 分别为 125.07 Task/s 和 116.43 child/s。较早的 MySQL 结果只有一次完整矩阵，SQLite 为同样 10 台机器的均值。

本机 MySQL 8.4 的全量语句日志给出了分项成本。表中最终 binary 在一次领取里读两遍整图 child：root 锁之前的配额预过滤读一遍，锁住 root 之后的配额核对再读一遍。一次完整矩阵中，child 链接读取 99,951 次、返回 7,766,238 行，child 状态读取 55,805 次、返回 7,423,680 行，平均每次约 78 行和 133 行。root 锁持有到领取事务提交，这些读取与进程内解码直接延长同一张图其他 child 的领取与结算等待。

MySQL 与 SQLite 随后改为一条聚合语句：child 表按主键左连接任务记录，再按 root 分组，每张图只返回一行。EXPLAIN 显示 MySQL 以主键 range 读取 child、以主键 eq_ref 读取任务记录，4 张图读 128 个 child 与 128 条任务记录；SQLite 在 ANALYZE 前后都走两张表的主键。PostgreSQL 保留两条单表语句。

本机对照在 Docker 中的 MySQL 8.4.11 上进行，binlog 与每次提交刷盘均开启，改动前后的 release binary 交替各运行 2 次：

| N | MapReduce 固定批次，child/s，改动前 -> 改动后 | 稳态，child/s，改动前 -> 改动后 |
| --- | --- | --- |
| 1 | 124.3 -> 130.6（+5.1%） | 135.8 -> 141.7（+4.3%） |
| 2 | 215.0 -> 233.4（+8.6%） | 219.8 -> 243.2（+10.6%） |
| 4 | 313.2 -> 328.5（+4.9%） | 314.2 -> 352.2（+12.1%） |
| 8 | 391.4 -> 446.6（+14.1%） | 401.8 -> 461.5（+14.9%） |
| 10 | 401.4 -> 453.6（+13.0%） | 411.2 -> 462.7（+12.5%） |

每个 N 下，改动后的每一次结果都高于改动前的每一次结果。Normal 不经过图统计，差异在噪声内。记录见 [2026-09-25 child 统计](../docs/verification/2026-09-25-child-stats.md)。

AWS 复测见 [2026-09-27 记录](../docs/verification/2026-09-27-aws.md#b11sql-领取修复后的恢复幅度)。相对 2026-09-24 最终 binary：

- SQLite F1d、F3、F2 接纳的 10 台均值为 1.121、1.717、5.804 倍，都超过领取修复前的较早 binary。F2 的提升主要来自 schema 的部分索引，见上文 SQLite 一节。
- MySQL MapReduce N=1/4/10 为 1.313、1.091、1.287 倍。N=1 回到较早 binary 的水平，N=4 与 N=10 只有较早 binary 的 0.536 与 0.789 倍。
- MySQL map 阶段在 N=10 从 354.64ms 降到 240.86ms，仍是 PostgreSQL 的 4.0 倍。root 锁等待与读取成本的拆分为 UNKNOWN。
- MySQL Normal N=1/10 为 0.937、0.828 倍，接纳 p50 从 11.2ms 升到 28.6ms。同机对照中 `272b04a` 与 `ef4629c9` 的 MySQL Normal 相同，下降发生在两者之前，具体提交为 UNKNOWN。

静态比对 `f74e0e2..272b04a` 的 Task 存储改动，候选是 `644df07d` 删除的 lease 索引。领取窗口的 Running、Mapping、WaitingChildren、Reducing 分段条件是 `state = ? AND due_unix_millis <= now AND lease_until <= now`。执行中的行 due 都已到期，只剩 due 索引时每个分段要沿 due 索引读完该状态的全部行并逐行回表检查租约。每次领取和空轮询的预检都这样读一遍，读取量随集群内执行中的 Task 与图 root 数增长：N=10 比 N=1 下降更多，MapReduce 的 root 在整个 map 阶段持有租约，下降也更大。该提交之前 MySQL 可以按 lease 索引的 `lease_until <= now` 范围只读过期的行。Normal 路径上其余改动（领取改在独立 task 中完成、释放与续约的状态 CASE、日志限流）不增加语句或往返。修复恢复租约索引，SQLite 与 PostgreSQL 上建成只收录 `lease_until > 0` 的部分索引，执行中分段带上同一字面谓词，接纳不写这棵 B-tree。

修复以 `1d3c0249` 合入，该提交同时让领取按 ordinal 分段读图。AWS 复测见 [2026-09-27 `0bcf2b0d` 记录](../docs/verification/2026-09-27-aws-0bcf2b0.md#b586mysql-与-postgresql-mapreduce)。同一放置、同一 MySQL 实例上，含该提交的 binary 与只去掉该提交的 binary 对照：

| 测量 | 含 `1d3c0249` | 去掉 `1d3c0249` | 上一记录 `ef4629c9` |
| --- | ---: | ---: | ---: |
| 矩阵结果 | 3 次 FAIL，`operation="claim"` 存储错误，2 次在 N=4、1 次在 N=8 | PASS | PASS |
| Normal N=1，Task/s | 106.39、104.98、105.75 | 93.74 | 95.91 |
| Normal N=10，Task/s | 无结果 | 641.71 | 606.14 |
| MapReduce N=1，child/s | 35.80、39.35、42.50 | 104.91 | 106.18 |
| MapReduce N=4，child/s | 60.99（1 次） | 191.55 | 199.44 |
| MapReduce N=10，child/s | 无结果 | 258.71 | 304.27 |
| MapReduce N=1 children 阶段，ms | 12,860.81、11,932.52、10,874.25 | 4,630.87 | 4,558.75 |

- Normal N=1 从约 94 升到约 105 Task/s，提交到执行 p50 从 1,316.5 降到 1,041.6ms，接纳 p95 从 84.2 升到 187.4ms。
- 同一提交让 MySQL MapReduce 在 N=1 降到约三分之一，children 阶段延长约 2.5 倍，并在 N≥4 出现超过领取期限的存储错误。同一 binary 的 PostgreSQL MapReduce N=1 为 101.25 child/s，Redis/Valkey 约 153 child/s，PostgreSQL 的 40 个 N=8/N=10 矩阵全部 PASS。
- slow log（`long_query_time=0.2`）在一次失败运行中记录 25 条语句，都是按主键的单行写入或 `SELECT … FOR UPDATE`：结果结算的 `UPDATE … SET state = 6`、map 完成的 `SET state = 2` 与租约核对。`Rows_examined` 都是 1，`Lock_time` 为 0.20 至 0.49s，几乎等于 `Query_time`，时间花在等待行锁。领取语句本身没有超过 0.2s。持锁的事务与超过期限的领取由哪些语句组成为 UNKNOWN，需要在 MySQL 上对领取事务逐语句计时或采集 `performance_schema.data_lock_waits`。

去掉 `1d3c0249` 后 MapReduce N=4 与 N=10 仍只有领取修复前较早 binary 的 0.515 与 0.671 倍，N≥4 的扩容问题没有修复。

`4ce8a5ab` 保留 ordinal 分段，但 MySQL 与 SQLite 每段改用一条带 ordinal 范围的聚合语句：child 链接左连接任务记录后按图分组，每张图每段只返回一行，用条数与首尾 ordinal 核对范围内没有缺失；PostgreSQL 仍读两条单表结果。同一 AWS 环境、新建的 MySQL 实例上连续运行 3 次完整矩阵，见 [2026-09-27 `4ce8a5ab` 记录](../docs/verification/2026-09-27-aws-4ce8a5a.md#b589mysql-领取分段聚合)：

| 测量 | `0bcf2b0d` | `0bcf2b0d` 去掉 `1d3c0249` | `4ce8a5ab`，3 次 |
| --- | ---: | ---: | ---: |
| 矩阵结果 | 3 次 FAIL | PASS | 3 次 PASS，存储错误 0 |
| Normal N=1，Task/s | 104.98 至 106.39 | 93.74 | 115.37 至 117.17 |
| Normal N=10，Task/s | 无结果 | 641.71 | 574.63 至 611.50 |
| MapReduce N=1，child/s | 35.80 至 42.50 | 104.91 | 107.17 至 111.07 |
| MapReduce N=4，child/s | 60.99（1 次） | 191.55 | 169.74 至 180.10 |
| MapReduce N=10，child/s | 无结果 | 258.71 | 246.11 至 293.62 |
| MapReduce N=1 children 阶段，ms | 10,874.25 至 12,860.81 | 4,630.87 | 4,381.20 至 4,577.70 |
| 稳态 MapReduce N=1 的 App CPU，% | 23.2 | 无同口径结果 | 81.3 至 84.2 |

- `1d3c0249` 在 MySQL 上引入的领取存储错误与 N=1 回退没有复现，MapReduce N=1 为 `0bcf2b0d` 的约 3.1 倍，prepare、map、reduce 阶段回到 PostgreSQL 同一 N 的水平。
- `0bcf2b0d` 的 App 在 MapReduce N=1 只用 23% CPU，slow log 显示结算与状态写入在等待行锁；`4ce8a5ab` 的 App CPU 升到 81% 以上。本次没有开启 slow log，聚合语句如何缩短这些行锁等待没有直接测量，为 UNKNOWN。
- MapReduce N=4 与 N=10 仍只有领取修复前较早 binary 的 0.46 至 0.48 与 0.64 至 0.76 倍，N=4 只有 N=1 的 1.53 至 1.64 倍；N=10 的 map 阶段为 158.62ms，是 PostgreSQL 同 N 的 3.0 倍，稳态 App CPU 在 N=4 只有 174.7%。N≥4 的扩容问题在 `4ce8a5ab` 上仍存在，锁与语句的分项为 UNKNOWN；根因与修复见下文图配额锁移到图记录行的改动，修复后的吞吐为 UNKNOWN。

对 `4ce8a5ab` 的 MySQL 领取、结算与图进度 SQL 逐条核对，本地 MySQL 8.4 上的 EXPLAIN 没有发现错误计划：候选加锁走主键范围，root 加锁走主键常量，统计聚合走 child 主键范围加任务主键等值，窗口分段分别走 `kxed_task_due` 与 `kxed_task_lease`。领取事务是 READ COMMITTED，不取间隙锁。与 PostgreSQL 的差别集中在两处：

- root 行锁的持有时间。MySQL 不整窗加锁，窗口不放大，每页只推进几十个候选键；root 锁一直持有到最后一页提交，同图的其他领取者整轮 SKIP LOCKED 跳过，3 次短退避后等下一次轮询。慢日志中 0.2 至 0.49s 的行锁等待也落在 root 与 child 的单行写入上。
- 每个事务的额外往返。MySQL 的 `SET TRANSACTION` 在 `BEGIN` 前单独发送，每个事务还单独执行一次 `SET SESSION` 等待上限，连接池每次取出连接都 ping。

据此改为：MySQL 领取在已有 child 经 root 锁放行、未领满且还有后续页时先提交，余额在新事务里领取；`connect` 创建的 MySQL 连接池在建立连接时设置一次会话上限，事务开始不再执行 `SET SESSION`，只对空闲 1s 以上的连接 ping。

`cb9cede9` 在 AWS 上新建的 MySQL 实例连续运行 4 次完整矩阵，同时采集 slow log 与每 0.5s 一次的 `performance_schema.data_lock_waits`，见 [2026-10-02 `cb9cede9` 记录](../docs/verification/2026-10-02-aws-cb9c.md#b65mysql-mapreduce-扩容复测)：

| 测量 | 领取修复前较早 binary | `4ce8a5ab`，3 次 | `cb9cede9`，4 次 | 同批 PostgreSQL |
| --- | ---: | ---: | ---: | ---: |
| MapReduce N=1，child/s | 105.92 | 107.17 至 111.07 | 95.78 至 107.14 | 113.00 |
| MapReduce N=4，child/s | 372.13 | 169.74 至 180.10 | 220.01 至 244.30 | 359.22 |
| MapReduce N=10，child/s | 385.53 | 246.11 至 293.62 | 243.16 至 302.58 | 595.53 |
| N=10 map 阶段，ms | | 158.62 | 67.30 至 120.75 | 60.18 |
| N=10 children 阶段，ms | | | 1,290.1 至 1,769.8 | 737.7 |
| 稳态 MapReduce N=10 的 App CPU，% | | | 231.5 至 273.0 | |

- N=4 比 `4ce8a5ab` 高 22% 至 44%，N=10 持平，N=8 到 N=10 只增长 -1% 至 11%。N=4 与 N=10 仍只有较早 binary 的 0.59 至 0.66 与 0.63 至 0.78 倍，扩容问题在 `cb9cede9` 上仍存在，修复见本节末尾。
- map 阶段已接近 PostgreSQL，差距转到 children 阶段，为 PostgreSQL 的 1.7 至 2.4 倍。10 个 App 合计只用 2.3 至 2.7 核，大部分时间在等数据库。
- 每次矩阵约 410 个采样里有 49 至 56 个出现行锁等待，合计 140 至 148 行，全部是 `kxed_task_records` 主键的 `X,REC_NOT_GAP` 记录锁。被阻塞的语句约三分之二是 root 记录的检查点 `UPDATE ... SET input`（`checkpoint.rs`），其余主要是 `UPDATE ... SET state` 的结算与状态写入。64% 至 84% 的等待行里持锁事务处于两条语句之间，其余持锁方是领取窗口、候选加锁与图 child 统计这三条领取语句。
- slow log 每次 2 至 14 条，都是按主键的单行写入，`Lock_time` 0.20 至 0.27s 几乎等于 `Query_time`；领取语句本身没有超过 0.2s。

领取提前提交与会话上限只设置一次缩短了每次领取的往返，让 N=4 回升，但领取事务仍持有 root 行锁直到提交，同图的检查点与结算排在后面，这是 N≥4 的串行点。

根因在图配额的互斥方式。领取 child 时，原 `lock_claim_roots` 对 `kxed_task_records` 里 root 的任务行执行 `SELECT id, incarnation ... WHERE namespace = ? AND id IN (...) AND (id, incarnation) IN (...) AND format_version = ? AND state IN (0, 1, 2, 3, 4, 5) FOR UPDATE SKIP LOCKED`，InnoDB 在主键上加 `X,REC_NOT_GAP`，READ COMMITTED 下持有到领取事务提交。这把锁只用于在领取者之间串行化 `max_in_flight` 与 `reorder_window` 的核对，与任务行的内容无关；但 root 的检查点 `UPDATE ... SET input`、续租与状态写入都要同一行的 X 锁，于是排在每个领取了该图 child 的事务之后。MySQL 每页只推进几十个候选键，领取事务比 PostgreSQL 长，排队更明显，与采样中「持锁方处于两条语句之间」和领取语句持锁的分布一致。

修复把领取侧的配额锁移到 `kxed_task_graphs` 中这张图的记录行：按图主键 `FOR UPDATE SKIP LOCKED`，同一条语句读回图记录，再无锁读取 root 任务行判断 root 是否仍在推进。领取不再锁 root 任务行，root 的检查点、续租与结算不等待领取事务；领取者之间仍经图行互斥，打开图、接纳、封口、map 检查点与进入 reduce 写图行时与领取互斥，锁序与 fence 不变。PostgreSQL 与 TiDB 走同一算法，同样不再让 root 写入排在领取之后；SQLite 的领取仍在 group commit 写事务内完成。修复与 group commit 之后，AWS `e3868034` 的 MySQL MapReduce N=4 与 N=10 行锁等待减少，吞吐仍低于 `cb9cede9`，瓶颈是否为批次通道排队为 UNKNOWN，数字与解除条件见 [已知问题](../docs/KNOWN-ISSUES.md) 的 `task-mysql-group-commit-throughput`。

## PostgreSQL 的双峰吞吐与 root 锁

PostgreSQL MapReduce 的扩容随 N 不单调，例如一次矩阵的稳态 N=8 为 1.608 倍，低于 N=4 的 2.697 倍。原因是同一个 N 在不同运行里有高低两种水平，取决于测量窗口内的统计信息与死索引条目，与 N 无关。

每个 N 使用新 namespace。上一次 ANALYZE 后 `pg_stats` 只记录上一个 namespace，新 namespace 被估计为 1 行。按主键读取 child 状态的 `namespace = $1 AND id IN (…)` 在这种统计下，PostgreSQL 18 给 `kxed_task_due`（namespace, state, due_unix_millis, id）的 skip scan 估价 6.21，低于主键的 81.80，因此选择 due 索引。AWS 上在测量间隙用回滚事务复现：同样 96 个 id，due 索引 6.7ms、757 个 buffer，主键 0.5ms、457 个 buffer。`state` 是索引列，状态更新都不是 HOT，每次更新都在每个索引留下死条目，due 索引路径的成本随两次 autovacuum 之间积累的死条目增长。autovacuum 每分钟唤醒一次，autoanalyze 是否落在某个 N 的窗口内，决定这个 N 走哪条计划。Normal 同样受影响：下表 10 次运行中，N=4 的 Normal 有 4 次为 353 至 443 Task/s，其余为 503 至 522 Task/s。

新建的表把 `kxed_task_due` 建为只含未结束状态的部分索引（`WHERE state < 6`，PostgreSQL 与 SQLite；MySQL 不支持部分索引，仍为完整索引）。领取窗口带同一条字面谓词继续使用它；不带状态谓词的按主键读取无法选用部分索引，只能走主键。本地 PostgreSQL 18.6 上在 100 万行的新 namespace、统计过期的条件下，96 个 id 的读取走主键，0.088ms。

部分索引只解决了按主键读取，领取反过来会误选主键。新 namespace 被估为 1 行时，主键 `(namespace, id)` 以 namespace 为索引条件的方案估价 6.20，due 部分索引方案 6.19。两者之间的选择随统计变化翻转，走主键时领取的 6 个状态分支都逐行扫描整个 namespace。AWS 上开启 `auto_explain` 后，低档窗口有 27 条超过 100ms 的领取计划，高档窗口为 0 条；低档窗口数据库活动会话的 CPU 采样是高档的 2.4 倍。

新建的 `kxed_task_records` 与 `kxed_cron_schedules` 因此把主键改为 `(id, namespace)`。唯一性不变，按 id 读取仍走主键；只给 namespace 的条件无法再用主键，同一复现中主键方案估价约 3,410，领取固定走 due 索引。AWS 上同一 PostgreSQL 实例连续 20 次矩阵，修复前 N=8 有 11 次低于 400 child/s，修复后 N=8 为 457 至 566 child/s，N=10 为 457 至 623 child/s，没有低档，记录见 [2026-09-29 `6d3ac394`](../docs/verification/2026-09-29-aws-b633-6d3ac394.md)。`cb9cede9` 用同样方法连续 20 次，N=8 为 461 至 555 child/s，N=10 为 465 至 616 child/s，最低值与中位数之比分别为 0.936 与 0.865，仍没有低档。N=10 分成 465 至 525 与 551 至 616 两段，同一次矩阵的 N=8 与 N=10 常一高一低，两段之差远小于修复前的低档，原因为 UNKNOWN，见 [2026-10-02 记录](../docs/verification/2026-10-02-aws-cb9c.md#postgresql-mapreduce-连续-20-次)。

已有部署的表保留原索引与主键，启动时不做 DDL。PostgreSQL 上要消除双峰，在维护窗口依次执行：

```sql
CREATE INDEX CONCURRENTLY kxed_task_due_pending ON kxed_task_records (namespace, state, due_unix_millis, id) WHERE state < 6;
DROP INDEX CONCURRENTLY kxed_task_due;
ALTER INDEX kxed_task_due_pending RENAME TO kxed_task_due;
CREATE UNIQUE INDEX CONCURRENTLY kxed_task_records_id_key ON kxed_task_records (id, namespace);
ALTER TABLE kxed_task_records DROP CONSTRAINT kxed_task_records_pkey, ADD CONSTRAINT kxed_task_records_pkey PRIMARY KEY USING INDEX kxed_task_records_id_key;
```

最后一条短暂持有 ACCESS EXCLUSIVE 锁。`kxed_cron_schedules` 按同样方式替换主键。MySQL 与 TiDB 的旧表没有观测到这个双峰，不需要迁移。

另一项成本是 root 锁。协调者每 100ms 对每个 root 调用一次 `graph_progress`，此前它与 `graph_children` 都先取阻塞的 root `FOR UPDATE`。领取对 root 使用 `FOR UPDATE SKIP LOCKED`，被进度读取持有的 root 会让整张图在这一轮被跳过；进度读取也要排在持有 root 的领取事务之后。两者现在在 REPEATABLE READ 只读事务里读取，同一快照内先核对租约与 fence，不取 root 锁。打开图、接纳、封口、检查点与进入 reduce 仍取 root 锁，SQLite 不变。领取后来改为锁图记录行，见上文 MySQL 的根因段。

AWS 上改动前后的 release binary 交替各运行 5 次完整矩阵，锁统计来自 `pg_stat_statements` 中阻塞的 root 锁语句：

| 测量 | 改动前 | 改动后 |
| --- | --- | --- |
| N=8 root 锁语句次数 | 3,344 至 4,066 | 790 至 1,125 |
| N=8 root 锁累计耗时 | 25.6 至 47.7s | 2.4 至 4.3s |
| N=10 root 锁语句次数 | 2,884 至 4,010 | 780 至 1,120 |
| N=10 root 锁累计耗时 | 35.6 至 78.6s | 4.6 至 7.3s |
| MapReduce 固定批次中位数，child/s，N=1/2/4/8/10 | 102.4 / 197.1 / 294.5 / 401.0 / 286.8 | 109.4 / 207.6 / 294.1 / 389.5 / 264.0 |
| MapReduce 稳态中位数，child/s，N=1/2/4/8/10 | 108.3 / 197.3 / 256.7 / 444.0 / 298.3 | 100.3 / 196.7 / 271.7 / 435.8 / 200.3 |
| 因领取存储错误 FAIL 的矩阵 | 2 / 5，均在 N=10 | 1 / 5，在 N=8 |

root 锁次数减少约 70% 至 80%，锁累计耗时减少约 90%。吞吐变化落在双峰范围之内：N=10 固定批次改动前为 284.0 至 445.2，改动后为 256.0 至 482.6。失败的矩阵在失败的 N 没有吞吐，中位数只来自完成的运行。

两个 binary 都出现过领取超过 1s 的 `control_timeout`，记为 `operation="claim"` 存储错误，D4 判为 FAIL，都发生在 N≥8。失败率不能区分两个 binary。这批运行没有开启 `auto_explain`，超过期限的具体语句为 UNKNOWN。记录见 [2026-09-25 图读取快照](../docs/verification/2026-09-25-graph-read-snapshot.md)。

## 图结果与批量接纳

Map 汇总与 Reduce 使用有界分页，最多 64 条，额外内存不足时缩小到逐条读取。预算允许整页时，32 个 child 的结果读取从 33 次存储请求降为 2 次。完成提示在接收进程按 TaskId 唤醒等待者，重复提示合并，丢失提示仍由轮询恢复。

`MapCtx::emit_children` 把一批 child 按 64 个与 1 MiB 分块，每块一次存储往返原子接纳；`emit_child` 是单个 child 的同一路径。批量接纳减少 mapper 的逐个持久往返，不改变 ordinal、TaskId 派生或重放语义。`KXED_BENCH_TASK_EMIT=each` 可切回逐个接纳做对照。

## 分担稳定性

macOS 宿主上的一次 Redis N=10 MapReduce 测量中，9 个实例完成全部 512 个 child，另一个新增实例完成数为 0，持久结果和 checksum 正确，该轮判为 FAIL。该样本没有记录 root 协调归属，零 child 实例承担了什么工作仍是 UNKNOWN。

按进程采集公开的 Task started 与 succeeded 指标后，受控对照让一个新增实例独占 root 调度。该实例没有执行 child，却成功协调了 16 个 root；只检查 child 的验证器仍把它判为闲置。这证明验证器遗漏了 root 协调角色，不构成修改产品调度器的依据。

分担验证分别核对 512 个 child 结果与 16 个成功 root。每个新增实例必须完成 child 或成功协调 root，仅 started 增长不算完成；未知 PID、缺失结果、计数回退和完全未参与工作的实例都判为 FAIL。吞吐的分子始终是 512 次 child 计算，root 不计入 child/s。

## 扩容结果的含义

Task 的 512 次计算由所有实例分担。Event 纯计算的 256 个事件会在每个实例的两个监听者执行，总工作量为 `512 × N`。Event 的 callback/s、发布 Event/s 和 Task/s 表达不同成本，不能混用增长倍数。Task 还包含持久接纳、租约和结果提交，不能与 best-effort Event 的完成吞吐直接比较。

性能判定同时保留完成数量、结果校验、实际执行 PID、延迟、CPU 和 RSS。只提高接纳速率、扩大缓冲或忽略丢弃，不能证明业务执行能力提高。本次结果用于固定负载回归，不给出任意业务的线性扩展保证。本文的扩容倍率都属于各自标注的 revision；最近的多机运行与容量规划依据以 [BENCH 第 1.1 节](../docs/BENCH.md#11-证据边界)为准。
