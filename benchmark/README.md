# benchmark

本目录提供 kxed 的 release 性能、容量和多进程行为验证。所有 binary 属于根 Cargo workspace，使用根 `Cargo.lock`，链接产品实现。下列实测数据来自 2026-09-23，运行时代码为 `dbdbb5500a70d5d0370690feaf4cdf0c9edec816`。

## 测试配置

| 项目 | 配置 |
| --- | --- |
| 宿主 CPU | Apple M5 Max，18 个逻辑 CPU，arm64 |
| 宿主内存 | 128 GiB |
| 操作系统 | macOS 27.0，build 26A428 |
| Rust | rustc 1.98.0，cargo 1.98.0，release build |
| 数据库环境 | Docker 29.4.0 / OrbStack，aarch64 VM，18 CPU，35.24 GiB 总内存；容器未另设 CPU 或内存限额 |
| PostgreSQL | 18.6，`shared_buffers=128 MiB`，`max_connections=100`，`fsync=on`，`full_page_writes=on`，`synchronous_commit=on` |
| MySQL | 8.4.11，InnoDB buffer pool 128 MiB，`max_connections=151`，`innodb_flush_log_at_trx_commit=1`，`sync_binlog=1`，binlog 开启 |
| SQLite | 每轮独立本地文件，WAL，`synchronous=FULL` |

App 原生运行于宿主，数据库运行于同一宿主的 VM。性能命令串行执行，期间没有并发构建或测试；其他桌面应用未隔离。宿主和 VM 内存表示机器配置，App 的实际内存以 RSS 单独统计。这里展示固定负载的回归基线，生产容量仍取决于业务 handler、网络、存储与并发模型。

## HTTP 请求吞吐

每个实例是完整的 `kxed::App`，使用一个 Tokio runtime 线程。每个实例有一个本地 keep-alive 客户端，串行请求 `GET /capacity`，验证 `200` 和 `ok` body。每档运行 3 轮，每轮 700ms，取所有实例完成请求数之和的中位数。折算 QPS = 完成请求数 ÷ 0.7s。

| 实例数 | 并发连接数 | 每轮完成请求数，中位数 | 折算 QPS | 相对 1 实例 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 1 | 30,526 | 43,609 | 1.000 |
| 2 | 2 | 45,361 | 64,801 | 1.486 |
| 4 | 4 | 66,806 | 95,437 | 2.188 |
| 8 | 8 | 72,722 | 103,889 | 2.382 |
| 10 | 10 | 68,958 | 98,511 | 2.259 |

全部实例在每轮都有完成请求，错误数为 0。10 实例比 8 实例吞吐低，数据仅支持这组同机负载下的增益，不支持线性扩容结论。HTTP 阶段未单独采集 App RSS 和请求延迟分位数。

## 单进程 Task

即时 Task 使用相同的轻量 handler，验证完成数量、sequence checksum 和 `Succeeded` 结果。每轮完成 8,192 个 Task，执行并发 16，最多 32 个提交与结果等待在途。下表各项测量 1 轮，持久路径包含接纳、执行、结果提交与结果读取。

| 负载 | 实例数 | 完成数量 | 实测 | 门槛 | 结果 |
| --- | ---: | ---: | ---: | ---: | --- |
| 内存即时 Task | 1 | 8,192 Task | 244,500 Task/s | ≥ 20,000 Task/s | PASS |
| SQLite WAL/FULL 即时 Task | 1 | 8,192 Task | 1,642 Task/s | ≥ 1,000 Task/s | PASS |
| SQLite 延迟 Task 接纳 | 1 | 512 Task | 3,515 Task/s | ≥ 1,000 Task/s | PASS |
| SQLite 延迟 Task 取消 | 1 | 512 Task | 4,399 Task/s | ≥ 1,000 Task/s | PASS |
| SQLite `After(10ms)` 完成延迟 | 1 | 1 Task | 103.64ms | ≤ 250ms | PASS |
| SQLite MapReduce | 1 | 2 root，512 child | 223.9 child/s | ≥ 200 child/s | PASS |

MapReduce 每个 root 产生 256 个 child，每个 root 最多 8 个在途。本轮全局 child 最大并发为 15；有序结果、checksum、运行中取消、持久状态和最终执行资源归零均通过校验。

## 共享数据库的 Task 与 MapReduce

PostgreSQL 和 MySQL 使用相同业务代码、同一个 binary 和 Task API。每个 App 使用 1 个 Tokio runtime 线程、8 个 Task 执行槽、上限为 4 的数据库连接池和 100ms 存储轮询间隔。一个 App 同时负责提交和执行，其余 App 自动领取共享库中的任务。

每个实例档位预热 32 个 Task，再各测 3 轮。Normal 每轮完成 512 个 Task，最多 128 个提交与结果等待在途。MapReduce 每轮完成 16 个 root，每个 root 产生 32 个 child，共 512 个 child，每个 root 最多 8 个在途。每个 Normal 或 child 执行 4,000,000 次整数计算。每个数据库、每个档位共测得 1,536 个 Normal、48 个 root 和 1,536 个 child 的成功结果，预热不计入。

吞吐、p50、p95 与 App CPU 秒分别取 3 轮中位数。Normal 延迟从单个 Task 提交前计算至持久结果读取完成；MapReduce 延迟按整个 root 统计。CPU 秒为本轮所有 App 的用户态与内核态 CPU 时间之和。RSS 使用各 App 生命周期的峰值，相加后取 3 轮最大值，包含框架与业务，排除控制进程和数据库；这不是同一时刻采样的集群 RSS。1 MiB = 1,048,576 bytes。

### Normal Task

| 数据库 | 实例数 | Task/s | 相对 1 实例 | Task p50 / p95，ms | App CPU 秒/轮 | App 峰值 RSS 合计，MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| PostgreSQL | 1 | 142.94 | 1.000 | 860.2 / 995.9 | 3.31 | 28.23 |
| PostgreSQL | 2 | 259.12 | 1.813 | 455.7 / 541.3 | 3.31 | 47.70 |
| PostgreSQL | 4 | 428.39 | 2.997 | 271.3 / 340.2 | 3.38 | 88.02 |
| PostgreSQL | 8 | 536.68 | 3.755 | 197.5 / 302.4 | 3.47 | 164.16 |
| PostgreSQL | 10 | 579.21 | 4.052 | 190.3 / 300.1 | 3.51 | 204.08 |
| MySQL | 1 | 139.80 | 1.000 | 904.9 / 991.0 | 3.46 | 29.03 |
| MySQL | 2 | 233.97 | 1.674 | 483.6 / 623.8 | 3.49 | 49.48 |
| MySQL | 4 | 378.41 | 2.707 | 299.8 / 418.3 | 3.48 | 90.69 |
| MySQL | 8 | 487.36 | 3.486 | 234.2 / 368.7 | 3.53 | 172.39 |
| MySQL | 10 | 507.70 | 3.632 | 225.1 / 350.3 | 3.62 | 213.53 |

### MapReduce

| 数据库 | 实例数 | child/s | 相对 1 实例 | root p50 / p95，ms | App CPU 秒/轮 | App 峰值 RSS 合计，MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| PostgreSQL | 1 | 104.70 | 1.000 | 4794.1 / 4889.9 | 3.37 | 28.23 |
| PostgreSQL | 2 | 143.26 | 1.368 | 3486.6 / 3573.8 | 3.53 | 47.75 |
| PostgreSQL | 4 | 167.95 | 1.604 | 2968.7 / 3048.4 | 3.94 | 88.30 |
| PostgreSQL | 8 | 166.49 | 1.590 | 2974.1 / 3075.1 | 4.70 | 164.77 |
| PostgreSQL | 10 | 151.12 | 1.443 | 3379.9 / 3387.9 | 5.24 | 206.03 |
| MySQL | 1 | 109.56 | 1.000 | 4487.8 / 4673.3 | 3.51 | 29.08 |
| MySQL | 2 | 171.07 | 1.562 | 2891.6 / 2992.9 | 3.72 | 49.50 |
| MySQL | 4 | 218.37 | 1.993 | 2252.3 / 2344.5 | 4.04 | 90.88 |
| MySQL | 8 | 235.78 | 2.152 | 2062.0 / 2171.3 | 4.54 | 173.80 |
| MySQL | 10 | 247.58 | 2.260 | 1966.8 / 2067.9 | 4.69 | 214.17 |

D1-D5 全部 PASS。每个新增 App 在每轮都有执行结果，所有持久结果、数量与 checksum 正确，存储错误为 0，执行队列和 running/root/child gauge 最终归零。两种后端各 5 个 namespace 均在 App 退出后清理，每个删除 4,736 行并复核剩余 0 行。

这组 CPU 负载的扩容门槛是各 N>1 的完成吞吐高于 N=1，轻量 handler 的持久化基线见上一节。增加实例同时增加 runtime 线程总数。PostgreSQL MapReduce 在 4 实例达到本轮最高值，8、10 实例未继续提高吞吐；MySQL MapReduce 在 10 实例达到单实例的 2.260 倍。

PostgreSQL 共执行 2 次。第一次在 N=8 出现存储与退出超时，退出码 1；macOS 电源日志记录 15:15:50 UTC 合盖睡眠、15:29:14 唤醒，该次受中断的样本未计入上表。相同 binary 与配置重新运行后，全部档位通过，退出码 0。MySQL 执行 1 次，退出码 0。

## Event 传播与监听回调

Event 数据同样来自 2026-09-23，使用本目录 E1-E6 harness，产品 runtime 与上述 revision 相同。被测 release binary 的 SHA-256 为 `ac3d46ef47dd490e56fcb68310e05b9adb7c3dabe811d854247b01c8d0f12097`。

每个 App 使用 1 个 Tokio worker thread，主线程执行发布和控制 future，声明两个独立监听者。集群汇合由连接状态和所有进程之间的 Event 探针共同确认。单发布者窗口为 32；多发布者由所有 App 同时发布，每个窗口为 16。每档预热 128 个事件，再测 3 轮。监听者逐条核对唯一序号和完整载荷，健康负载的拒绝、丢弃、重复和无效载荷均为 0。

`Event/s` 是发布事件数除以端到端耗时，`callback/s` 是全部监听者实际完成数除以相同耗时。时间包含有界窗口调度、控制 IPC 和等待监听者。每个事件在 N 个进程上产生 `2 × N` 个回调；两种吞吐不能混用。表内吞吐、传播延迟和 CPU 比例各取 3 轮中位数，RSS 合计取最大值。

| 载荷与发布者 | 实例数 | 每轮事件 / 完成回调 | Event/s | callback/s | 传播 p50 / p95 / p99，us | App CPU 合计，% | App 峰值 RSS 合计，MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 B，单发布者 | 1 | 65,536 / 131,072 | 599,725 | 1,199,450 | 5 / 12 / 24 | 117.0 | 18.38 |
| 64 B，单发布者 | 2 | 65,536 / 262,144 | 291,400 | 1,165,602 | 41 / 80 / 91 | 157.3 | 40.94 |
| 64 B，单发布者 | 4 | 65,536 / 524,288 | 210,454 | 1,683,633 | 74 / 112 / 139 | 256.4 | 81.58 |
| 64 B，单发布者 | 8 | 65,536 / 1,048,576 | 129,210 | 2,067,359 | 115 / 187 / 215 | 378.2 | 173.75 |
| 64 B，单发布者 | 10 | 65,536 / 1,310,720 | 115,891 | 2,317,824 | 130 / 203 / 235 | 444.6 | 211.69 |
| 1 KiB，单发布者 | 1 | 65,536 / 131,072 | 229,007 | 458,015 | 6 / 18 / 26 | 151.3 | 18.55 |
| 1 KiB，单发布者 | 2 | 65,536 / 262,144 | 12,138 | 48,552 | 67 / 2350 / 2541 | 36.8 | 43.48 |
| 1 KiB，单发布者 | 4 | 65,536 / 524,288 | 11,929 | 95,431 | 147 / 2499 / 2672 | 64.7 | 82.95 |
| 1 KiB，单发布者 | 8 | 65,536 / 1,048,576 | 10,825 | 173,195 | 301 / 2675 / 2985 | 116.5 | 177.52 |
| 1 KiB，单发布者 | 10 | 65,536 / 1,310,720 | 10,788 | 215,758 | 331 / 2695 / 3023 | 137.9 | 220.14 |
| 16 KiB，单发布者 | 1 | 8,192 / 16,384 | 24,183 | 48,367 | 58 / 70 / 79 | 162.7 | 18.89 |
| 16 KiB，单发布者 | 2 | 8,192 / 32,768 | 23,881 | 95,526 | 81 / 110 / 156 | 240.2 | 45.39 |
| 16 KiB，单发布者 | 4 | 8,192 / 65,536 | 21,112 | 168,898 | 129 / 258 / 405 | 375.2 | 86.61 |
| 16 KiB，单发布者 | 8 | 8,192 / 131,072 | 14,015 | 224,243 | 540 / 1155 / 1384 | 485.7 | 185.70 |
| 16 KiB，单发布者 | 10 | 8,192 / 163,840 | 11,310 | 226,207 | 829 / 1715 / 2048 | 517.6 | 231.05 |
| 64 B，全发布者 | 1 | 65,536 / 131,072 | 362,654 | 725,309 | 5 / 10 / 23 | 99.7 | 18.89 |
| 64 B，全发布者 | 2 | 65,536 / 262,144 | 13,996 | 55,986 | 1097 / 2462 / 2597 | 24.5 | 45.56 |
| 64 B，全发布者 | 4 | 65,536 / 524,288 | 26,863 | 214,905 | 1563 / 2674 / 2883 | 70.8 | 91.34 |
| 64 B，全发布者 | 8 | 65,536 / 1,048,576 | 54,331 | 869,291 | 1635 / 2635 / 2929 | 223.7 | 189.56 |
| 64 B，全发布者 | 10 | 65,440 / 1,308,800 | 66,816 | 1,336,326 | 1737 / 2292 / 2560 | 310.4 | 238.31 |

CPU 合计允许超过 100%，包含 App 的发布、编码、校验和监听账本，排除控制进程。RSS 是 App 生命周期高水位之和，包含基准账本。传播延迟从构造事件前算到监听者收到事件，不包含之后的载荷校验。1 KiB 和多发布者小窗口出现毫秒级尾延迟，与 Fabric 的 `32 帧 / 8 KiB / 1ms` 批量 flush 策略一致；未填满的尾批等待 timer，不能从 64 B 满批吞吐推断其他载荷的吞吐。

| 故障与容量场景 | 实测结果 | 判定 |
| --- | --- | --- |
| 慢监听者，64 B，512 个事件 | 每个进程的快监听者处理 512 个，慢监听者释放后处理 257 个，item drop 255 个 | 全部 N PASS |
| 慢监听者，16 KiB，512 个事件 | 每个进程的快监听者处理 512 个，慢监听者释放后处理 63 个，byte drop 449 个 | 全部 N PASS |
| 监听者 panic | 每进程 panic 1 次；健康监听者处理两次，发生过 panic 的监听者继续处理下一次 | 全部 N PASS |
| N=2，SIGKILL 后重入 | 离线期间发布 48 个，替代进程重放 0 个；重入后两个进程各自的两个监听者都处理新的 48 个 | PASS |
| 接纳后正常退出 | 每进程的两个监听者各完成 64 个；N=1/2/4/8/10 退出耗时分别为 1.631 / 8.373 / 6.399 / 7.604 / 6.889ms；inflight bytes 归零 | 全部 N PASS |

所有进程均已回收。最终运行返回 0 并输出 `EVENTS PASS nodes=[1, 2, 4, 8, 10]`。过载数字按监听回调计数，`完成回调 + drop` 与期望数量一致。Event 保持 best-effort，进程重入不会补发离线事件；可靠业务落库使用持久 Task。

## Fabric 与故障恢复

基础通信样本使用 64 B payload，吞吐阶段为 400ms。`tell/s` 统计发送侧接纳；`ask/s` 统计 handler 应答完成。

| 项目 | 实测 | 结果 |
| --- | ---: | --- |
| 本机 tell | 3,668,000 次/s | PASS |
| 本机 ask | 115,400 次/s | PASS |
| localhost TCP pair tell | 2,241,000 次/s | PASS |
| credit 耗尽后的 Busy 返回 | 接纳 256 条后，0.1us | PASS |
| 10 实例初始汇合 | 1,886ms，每实例 9 个 peer session | PASS |
| 10 实例 mesh ask | 500ms 内完成 193,403 次，p50 65us，p99 144us，错误 0 | PASS |
| late join | 1,592ms | PASS |
| SIGKILL 后 membership 收敛 | 3,435ms | PASS |
| SIGSTOP 后 membership 摘除 | 3,279ms | PASS |
| 集群正常退出 | 22ms | PASS |

Resident 使用 3 实例、quorum 2、`lease_tick=100ms`、`lease_ttl=500ms`、`claim_grace=200ms` 和带 fence 的文件存储。

| Resident 行为 | 实测 | 结果 |
| --- | --- | --- |
| 初始汇合 | 1,670ms | PASS |
| SIGSTOP owner 接管 | 2,379ms | PASS |
| quorum 不足 | 1,416ms 后 degraded；30s 后 readiness=0，HTTP 503 | PASS |
| 旧 owner 恢复后的迟到写入 | 陈旧 CAS 被拒绝 1 次，存储值与 fence 不回退 | PASS |
| SIGKILL owner 接管 | 3,307ms | PASS |
| 同 NodeId、新 generation 重启 | 1,630ms | PASS |
| SIGTERM owner 交接 | 3,517ms，旧进程退出码 0 | PASS |
| 全部进程退出 | 全部退出码 0，成功调用计数 440，fence 单调 | PASS |

网络分区、32 节点上限和生产 Kubernetes 环境不在这些本机测试的覆盖范围内。

## 运行

```bash
cargo build --locked --release -p kxed-bench --bins
./target/release/kxed-gates
KXED_N=10 ./target/release/kxed-orchestrator
KXED_RESIDENT_READYZ=1 ./target/release/kxed-resident-orchestrator
./target/release/kxed-event-orchestrator
```

| 入口 | 用途 | 验收方法 |
|---|---|---|
| `kxed-gates` | 单进程、双端、framework 与 N=1/2/4/8/10 容量验证 | [B/F/C 门禁](../docs/BENCH.md#3-release-性能门禁) |
| `kxed-orchestrator` | 编排 `kxed-node`，验证 Fabric 的真实多进程行为 | [O 门禁](../docs/BENCH.md#34-多进程-fabric-门禁) |
| `kxed-resident-orchestrator` | 编排 `kxed-resident-node`，验证租约、接管、fence 和退出 | [R 门禁](../docs/BENCH.md#35-resident-多进程门禁) |
| `kxed-task-orchestrator` | 验证共享数据源下 Task 与 MapReduce 的完成吞吐和实例分担 | [D 门禁](../docs/BENCH.md#36-共享数据源的持久-task-门禁) |
| `kxed-event-orchestrator` | 验证本机与跨进程的实际监听回调、过载、崩溃重入和排空 | [E 门禁](../docs/BENCH.md#37-event-分发传播与监听者性能) |

持久 Task 门禁需要专用 PostgreSQL 或 MySQL 测试库。将 `KXED_TASK_BENCH_DATABASE_URL` 设为连接串后运行：

```bash
./target/release/kxed-task-orchestrator
```

两种数据库分别验收，每轮使用独立 namespace，进程退出后清理该 namespace 的记录。本次 `kxed-gates`、`kxed-orchestrator` 和 `kxed-resident-orchestrator` 各执行 1 次，退出码均为 0；两种数据库的执行次数与结果见共享数据库一节。

## 编排与诊断

| 环境变量 | 用途 |
|---|---|
| `KXED_N` | Fabric 编排的进程数，正式容量验收使用 10 |
| `KXED_NODE_BIN` | 覆盖 Fabric 节点 binary 路径，默认与 orchestrator 同目录 |
| `KXED_RESIDENT_NODE_BIN` | 覆盖 Resident 节点 binary 路径，默认与 orchestrator 同目录 |
| `KXED_RESIDENT_READYZ` | 设为 `1` 时增加 quorum 降级后的 readiness 检查 |
| `KXED_TASK_BENCH_DATABASE_URL` | 持久 Task 专用测试库连接串 |

Resident 编排失败会保留并打印临时目录。`node-<index>-<generation>.log` 保存进程 stderr，`store/` 保存带 fence 的实体状态。网络分区不在该门禁内。

阈值、负载、资源统计范围与输出格式由 [性能与容量验收](../docs/BENCH.md) 维护，[验收记录](../docs/verification/README.md) 保存历史 revision 的结果。本 README 直接展示实测数据；本机临时日志不是阅读结果的前提。新增 benchmark 必须调用产品公开或稳定的内部实现，使用 release build，以退出码和 PASS/FAIL 输出判定结果。
