# 性能与容量验收

先确认[负载和预算](#2-产品预算)，再按[测试项目](#3-release-性能门禁)核对阈值。发布报告保留[运行命令](#5-可重复运行命令)、版本和[实测记录](#7-结果记录格式)。启动方法见[基准测试](../README.md#运行)。

## 1. 证据语义

文档按以下四类信息区分约束与实测记录：

| 类别 | 定义与裁决规则 |
| --- | --- |
| 产品固定预算 | 代码持续强制执行的队列、内存与期限硬上限，主参考见 [容量与限制](../../docs/reference/LIMITS.md) |
| 功能门禁 | 验证生命周期、状态机、错误码与故障恢复语义 |
| 性能门禁 | release 构建在实际运行中必须达到的吞吐、延迟或指令数阈值 |
| 运行证据 | 绑定具体 revision 与硬件环境的实测记录；缺失当前证据一律记 `UNKNOWN`，`INFO` 仅记录不参与裁决 |

`tell`、`tell_acked` 与 `ask` 的完成边界见 [Fabric 传输选择](../../crates/runtime/docs/FABRIC-TRANSPORT.md#传输结论)，发送吞吐与业务完成数严禁混用。

### 1.1 证据边界

本文阈值对所有 revision 生效，某次提交是否达标只看绑定该 revision 的实测记录（最新汇总见 [当前性能结果](../../docs/maintainers/PERFORMANCE.md)，多机取证流程见 [benchmark/aws](../aws/README.md#新-revision-取证)）。

以下三条路径不设独立 release 基准面，按算法复杂度与单测调用计数守护：

| 路径 | 复杂度与调用上界 | 守护位置 |
| --- | --- | --- |
| Livecell 数组字段身份索引 | `Repeater`、`Builder` 与 `KeyValue` 每次渲染建一次身份表，`n` 行 `f` 字段寻址为 `O(n × f)` | [LIVECELL 7.2](../../crates/livecell/docs/LIVECELL.md#72-字段值读写合同)、`crates/livecell/src/store/tests/address.rs` |
| 嵌套集合目标与声明键匹配 | 集合目标在行循环外预计算一次；声明块按 key 哈希查找，1000×1000 匹配求值不超过 `4n` 次 | `crates/livecell/src/sdui/fields/key_value/tests.rs`、`repeater` 与 `builder` 单测 |
| `notify` 与 `search` outbox 领取 | 沿 `(id, lease_until)` 索引按主键序取满一批到期行即停，不做全表到期排序 | [notify 投递](../../crates/plugins/docs/NOTIFY.md#投递)、[search relay](../../crates/plugins/docs/SEARCH-SYNC.md#relay) |

## 2. 产品预算

### 2.1 有界资源

[LIMITS 第 1 节](../../docs/reference/LIMITS.md#1-有界资源) 列出的每项有界容量由 `kxed-saturate` 在单进程内超限并发施压 60s（L5 与 L15 设为 180s，Linux 统一导出 `MALLOC_ARENA_MAX=2`），同时满足以下四项判 `PASS`：

- 接纳与拒绝：窗口内同时观测到正常接纳与有界拒绝，且零非预期错误。
- 内存平稳：每秒采样四等分取中位数 `Q1..Q4`，不出现 `Q3 > Q2 + max(5%, 8MiB)` 与 `Q4 > Q3 + max(5%, 8MiB)` 同时成立（更慢泄漏由 S21 soak 拦截）。
- 句柄回收：后半窗文件描述符峰值不超过前半窗峰值加 16，撤负载 3s 后回落至起点加 16 以内。
- 延迟与恢复：满足各驱动声明的 p99 上限，撤负载后恢复探针在 10s 内成功；前置施压不足时退出并记 `UNKNOWN`。

专项饱和驱动补充口径：

| 驱动项 | 施压配置 | 专项 PASS 判据 |
| --- | --- | --- |
| L24（Livecell 页面上限） | `max_pages = 512`、每会话 4 页，经 `X-Forwarded-For` 模拟多来源 | 仅页面配额满载的 503/413 计为合法有界拒绝，准入限流误拦判 `FAIL` |
| L39-body（在途请求体预算） | 总预算 8MiB，32 路并发持续发送 1MiB 请求体 | 触发 503 `http_request_body_budget_exhausted` 有界拒绝，连接正常回收且内存稳定 |
| L40-redis / L40-sql（终态宽限期） | `tasks.results.ttl = 5s`，持续施压 60s（12 倍 TTL） | 物理留存稳定在约 `2 × 速率 × ttl`，撤负载 20s 后存活记录回落至起点加 256 以内 |
| L49-search（SQLite 并发同步） | 8 路并发写与 relay 共享 WAL 文件库 | 暂时性 `SQLITE_BUSY` 归入 `SearchError::Unavailable` 退回租约，排空后 `pending == 0` 零丢变更 |

### 2.2 生命周期预算

按[生命周期规格](../../docs/reference/SPEC.md#13-生命周期)记录摘流、插件排空、Fabric 收尾与阻塞池退出各阶段的实际耗时。默认预算相加是 22 秒，超时后的保底清理还会占用时间。测试时从信号发送计时到进程退出，记录退出码和重启后持久任务的结果。

包内生命周期测试验证[阶段预算](../../docs/reference/LIMITS.md#2-生命周期预算)。下文 O6、R5、R9、R14 检查各自的多进程退出条件。带 HTTP 和长连接流量时，另按[单机与滚动场景](../../docs/maintainers/RELIABILITY.md#停机滚动发布与新旧版本混跑)判定。

## 3. Release 性能门禁

### 3.1 单进程和双端门禁

`kxed-gates` 基础微基准使用 64B 载荷、每阶段测量 400ms，输出 `GATES PASS` 且退出码为 0 为通过：

| ID | 测量路径 | PASS 阈值 |
| --- | --- | --- |
| B0 | 纯 Tokio `mpsc` + `oneshot` 串行往返对照 | `INFO`（作宿主调度归一基准，不设硬门槛） |
| B1 | `Dest::Local` 本机有界信箱 `tell` | `≥ 1,000,000 tell/s` |
| B2 | 本机 handler + `oneshot` `ask` | 有限正吞吐（功能与比值门禁） |
| B3 | 回环 TCP 双端会话 `tell` | `≥ 100,000 tell/s` |
| B4 | 暂停消费耗尽会话信用窗口 | 精确接纳 255 条（留 1 条给放置探针），第 256 条 `Busy` 延迟 `≤ 1000us` |
| B4b | 双端互发 `ask` 后再填满信用窗口 | 两个 `ask` 均在 2s 内经独立 Reply 通道完成，无死锁 |

`kxed-gates --channel-control` 在单线程运行时上交替对比裸 TCP echo 与加密 Fabric TCP `ask`（载荷 64B / 1KiB / 16KiB，在途窗口 1 / 32 / 256），量化帧封装、流控与 AEAD 开销。

### 3.2 Framework 门禁

`kxed-gates` 随后验证显式内存 `TaskService` 与装载安全、会话、认证、授权四插件的默认 SQLite WAL/FULL 持久化 `App`（16 worker）：

| ID | 固定负载 | PASS 条件 |
| --- | --- | --- |
| F0 | 完整 `App` 启动、未知配置拦截、安全头、Session、多 guard（有状态 token + admin JWT）与 RBAC | 全插件 `Ready` 零故障；权限放行（200）、缺权（403）与跨 guard 隔离（401）断言全部成立 |
| F1 | 显式内存模式执行 8192 个 `Normal + Now` 任务（32 在途） | 全部成功且校验和一致，吞吐 `≥ 20,000 Task/s` |
| F1d | SQLite WAL/FULL 持久化执行同款 8192 个任务 | 全部持久成功且校验和一致，吞吐 `≥ 1,000 Task/s` |
| F2 | 接纳并取消 512 个 `After(60s)` 任务、幂等重取消，再跑 1 个 `After(10ms)` 任务 | 接纳与取消各 `≥ 1,000 Task/s`，被取消任务零执行，到期触发延迟 `≤ 250,000us` |
| F3 | 并发运行 2 个 256 子任务的 `MapReduceTask`（每根 8 在途），第 3 个中途取消 | 前两个根保序归约正确且吞吐 `≥ 200 children/s`；第 3 个为 `Cancelled` 且无残余子协程 |

运行结束后额外断言 `/metrics` 公开计数器吻合、存储错误为 0 且活跃 gauge 全部归零。

### 3.3 N=1/2/4/8/10 容量门禁

容量 sweep 在每档拉起 N 个独立操作系统进程（重复 3 次取聚合中位数），对齐起跑后顺序推进四段负载：

```mermaid
flowchart LR
    tell["tell 700ms"] --> gap1["间隔 100ms"] --> ask["ask 400ms"] --> gap2["间隔 100ms"] --> cpu["CPU 700ms"] --> gap3["间隔 100ms"] --> http["HTTP 700ms"]
```

| 进程档位 | tell 聚合吞吐 | CPU 聚合吞吐 | HTTP 与 ask |
| --- | --- | --- | --- |
| N=2 | `≥ N=1` | `≥ N=1` | 每进程正完成且 1s 内回 200 `ok`，ask 比例记 `INFO` |
| N=4 / 8 / 10 | `≥ N=1 的 90%` | `≥ N=1 的 90%` | 每进程正完成，HTTP 与 ask 比例记 `INFO` |

辅助对照参数：`--http-control` 同条件对比裸 Axum、完整 `kxed` 与带认证的 `kxed-authz`；`--network-control` 测量本机与跨实例裸 TCP 往返，剥离内核网络栈瓶颈。

### 3.4 多进程 Fabric 门禁

`kxed-fabric-orchestrator` 默认拉起 `N=10` 个加密 PSK 进程（范围 `10..=31`，隔离放置需 `N + 1` 个实例位并追加 5000ms 启动余量），输出 `ORCH PASS` 为通过：

| ID | 编排阶段 | PASS 条件（本机放置时限） |
| --- | --- | --- |
| O1 / O1b / O1c | 初始 N 节点全网状汇合，以及追加第 `N+1` 个晚到节点汇合 | 各 `≤ 2000ms`，每节点会话数精确等于存活对端数 |
| O2 / O5 | 初始集群 500ms 全网格 `tell`，以及节点故障收敛后 300ms 重测 | `ok > 0`、新增 `received_delta > 0`、`errors = 0`、最大 `Busy ≤ 10000us` |
| O3 | 集群运行中单对节点 32 在途并发 500ms `ask` | `ok > 0`、`busy = 0`、`errors = 0`、回环 `p99 < 1000us` |
| O4 / O4u | `SIGKILL` Presence 持有节点，等待成员与在线路由收敛 | `≤ 6000ms`；杀前推送成功，收敛后精确返回 `NoRoute` |
| O4b | `SIGSTOP` 冻结一个节点并持续发送 6s `tell` | phi 失效检测在 `≤ 10000ms` 内摘除冻结节点，期间健康流量持续成功 |
| O6 | 向全部存活节点发送停机信号 | `≤ 2000ms` 内全部以退出码 0 结束 |

`kxed-fabric-orchestrator over-limit`（O7，输出 `OVER_LIMIT PASS`）在单台 Linux 上拉起 33 个 `kxed-resident-node` 进程，验证超出 32 节点上限的保护：

| 子阶段 | 预期行为 |
| --- | --- |
| O7-0 -> O7-2 | 32 节点正常汇合（会话 31，Resident 200）；加入第 33 个最大 NodeId 进程后，30s 内全员 `kxed_fabric_over_capacity = 1` 且 `kxed_placement_degraded_reason{reason="over_limit"} = 1`，第 33 节点会话数为 0 |
| O7-3 -> O7-4 | 新键 Resident 调用全回 503，33 个节点的普通 HTTP 路由全回 200；持续超限 40s 后原 32 个节点 `/readyz` 保持 200，第 33 节点 `/readyz` 为 503 |
| O7-5 -> O7-6 | `SIGKILL` 第 33 节点后 45s 内剩余 32 节点恢复正常激活（200），随后 `SIGTERM` 全员 0 退出 |

### 3.5 Resident 多进程门禁

`kxed-resident-orchestrator` 在 `quorum = 2`、带 PSK 的 3 个真实进程上驱动持久化 `Counter` 实体（输出 `RESIDENT PASS`）。全局账本要求计数值严格单调连续，换主时 `fence` 严格递增：

| ID | 故障与操作场景 | 核心 PASS 判据 |
| --- | --- | --- |
| R0 / R0b | 3 节点正常汇合；`cold-start` 单节点孤立启动 8s 后拉起其余两节点 | R0 在 `≤ 15s` 内汇合；R0b 孤立期调用全回 503 且 `/readyz` 非 200，汇合后单实例连续计数 |
| R1 / R2 / R3 | 稳态跨节点调用 -> `SIGSTOP` 冻结 owner -> `SIGCONT` 恢复旧 owner | 稳态单 PID 应答；冻结后 20s 内唯一新主接管；旧主恢复后先卸载残留实例（`relocated`），计数零回退零重复 |
| R4 / R8 / R9 | `SIGKILL` 当前 owner -> 同 `node_id`、`generation + 1` 重启 -> `SIGTERM` 优雅交接 | 20s 内接管延续；重启后 HRW 赢回原键且握手零跳过；`SIGTERM` 时旧主主动释放（`lease_wait == 0`）并 0 退出 |
| R6 | 同时冻结 2 个节点使唯一存活 owner 跌破多数派 | 探针过期后进入 `quorum` 降级、调用全回 503，租约到期自动卸载实例；解冻一节点后恢复延续 |
| R7 | 长 handler 执行中冻结 owner，新主只读激活抬高存储 fence 后解冻旧主 | 排队信封不执行，在途旧 handler 迟到写被存储 fence CAS 拦截（`rejected ≥ 1`）并以 `Superseded` 停用 |
| R10 / R11 | 对称隔离 owner 的五种 TCP/UDP 组合（R10），以及 A-C 断网但 B 双向连通半分区（R11） | 全程零 409、账本连续；单切 TCP 时经静默节点检测（`≥ 15s`）安全接管，旧主停写 |
| R12 / R13 | `rolling` 无固定身份滚动替换 3 节点；`storm` 连续 6 轮每 500ms 轮流 `SIGKILL` 重启 | 滚动与风暴期间仅见合法状态码，风暴平息后 20s 内收敛回唯一实例且存储值一致 |
| R14 / R15 | `self-drain` 不摘池直发 SIGTERM 靠 `/readyz` 自排空；`vm-suspend` 经 QMP 暂停 owner 虚拟机 6s | R14 全程 HTTP 零非 200、WS 以 1012 关闭；R15 恢复后 300ms 内触发对端单调钟领先检测（`clock_stall_total ≥ 1`）且零陈旧读 |

### 3.6 共享数据源的持久 Task 门禁

`kxed-task-orchestrator` 依次连接专用 PostgreSQL、MySQL、Redis 与 Valkey（AOF `always`），在 N=1/2/4/8/10 下验证持久任务吞吐与多机分担，输出 `DURABLE_TASKS PASS`：

| 项目 | 负载规格 | PASS 条件 |
| --- | --- | --- |
| D1 Normal | 每轮 512 个 400 万次整数计算任务，最多 128 在途 | 结果与校验和全部正确，每个新增实例均有实际完成贡献 |
| D2 MapReduce | 每轮 16 个根任务 × 32 子任务，每根最多 8 在途 | 512 子结果保序归约正确，新增实例至少完成子任务或协调根任务 |
| D3 / D4 / D5 | 每档 3 轮中位数对比、资源归零与独立命名空间清理 | 所有 `N > 1` 吞吐高于 `N = 1`，存储零报错，退出后表/键残留精确为 0 |

补充口径：

- MySQL 高持久配置（`innodb_flush_log_at_trx_commit=1` + `sync_binlog=1`）受跨进程 binlog fsync 排队限制，单机 group commit 将每任务 3 次写合并为约 1.02 批；下限为 Normal N=1 `≥ 90/s`（N=4 倍率 `≥ 1.4`）、MapReduce N=1 `≥ 55/s`（N=4 倍率 `≥ 1.6`）。
- `--distribution-control` 额外验证仅单节点开启 `scheduling` 时的 N=10 计算分担。

### 3.7 Event 分发、传播与监听者性能

`kxed-event-orchestrator` 在 N=1/2/4/8/10 个单 worker 进程上注册两个独立 `#[on]` 订阅者，验证广播吞吐、背压隔离与异常自愈，输出 `EVENTS PASS`：

| 项目 | 负载与注入 | PASS 条件 |
| --- | --- | --- |
| E1 / E2 | 单发布者（64B/1KiB 各 65536 条，16KiB 8192 条）与全节点并发发布 | 所有存活节点的两个监听者收齐全部序号，零重复、零损坏、零丢弃 |
| E3 / E6 | 挂起第二个监听者制造满载背压；积压 64 条事件后触发应用停机 | 快监听者零丢包，慢监听者精确触发条数或字节拒绝且 `处理 + 丢弃 == 总数`；停机完整排空已接纳事件 |
| E4 / E5 | 监听者首次回调故意 panic；N=2 下 `SIGKILL` 一节点后拉起新节点 | panic 被隔离且后续事件继续消费；新节点不重放离线历史并正常接收新广播 |
| E7 | 单发布者广播 256 个带 400 万次整数计算的事件 | 全部 `512 × N` 次回调校验和准确，输出发布与完成吞吐及分位延迟 |

### 3.8 实例放置与单实例基线

所有基准二进制拒绝 debug 构建（退出码 2），支持 `local`、`docker` 与多机 `ssh` 三种放置（环境变量见 [benchmark README](../README.md#实例放置)）。多机 `ssh` 验收要求在分发二进制后统一执行一次 `drop_caches`，消除刚落盘文件引发的 iTLB 缺失偏差。

### 3.9 性能面

`kxed-surfaces` 覆盖其余核心协议、插件与存储争用场景，每面默认运行 3 轮 × 3s，并在 N=1 附加 2 倍开环过载与 1s 闭环恢复验证。

#### 3.9.1 协议、连接与核心能力面（S1-S15）

| ID | 性能面 | 单次操作定义（每进程默认 16 路并发） | 对照实现 |
| --- | --- | --- | --- |
| S1 / S2 | Fabric 本机与回环会话 ask | `Dest::Local` 8B ask；同进程双 Fabric 回环 TCP 64B ask | 有界 `mpsc + oneshot`；裸 `TcpListener` echo |
| S3 / S25 | HTTP GET 与带体 POST | keep-alive `GET` 回 `ok`；`POST /ingest` 发送 4KiB JSON 经请求体预算计量 | 同路由裸 hyper HTTP/1 服务（`serve_raw`） |
| S4 | HTTP 完整鉴权链 | 携带登录 cookie 执行会话读取、认证记录复查与 RBAC 路径裁决 | 同策略 JWT（`jwt`）与无鉴权（`plain`） |
| S5 / S6 | WebSocket 回显与主题扇出 | 64B 二进制帧往返；4 组 × 16 订阅连接主题广播（8KiB 读缓冲对齐） | 裸 axum WS；axum + `tokio::sync::broadcast` |
| S7 / S8 | 业务 TCP 与 UDP 回显 | 64B 长度前缀 TCP 往返；64B UDP 数据报往返 | 裸 `TcpListener`；裸 `UdpSocket` |
| S9 / S10 | Presence 推送与 Event 本机投递 | 跨连接按 uid 推送；`ctx.emit` 触发本机 `#[on]` 回调确认 | 无（S9）；有界 `mpsc`（S10） |
| S11 / S12 / S12b | Task 提交与结果读取 | SQLite WAL/FULL（S11）、共享 PG/MySQL/Valkey（S12）与 TiDB（S12b）持久往返 | 显式内存 `TaskService`（S11）；多后端互比 |
| S13 / S15 | Resident 与 dispatch 调用 | 独占实体 ID 递增调用；`#[dispatch]` 回显调用 | 无（S13）；`tokio::spawn` + `JoinHandle`（S15） |

#### 3.9.2 Livecell、官方插件与存储争用面（S16-S28）

| ID | 性能面 | 单次操作定义 | 对照实现或专项指标 |
| --- | --- | --- | --- |
| S16 | Livecell 轻量事件往返 | 单次点击事件至局部 morph 回执 | 额外校验每操作 CPU 与回执字节预算 |
| S17 / S18 / S19 | Cache、Redis 与 SeaORM 插件 | 64B Moka 读写；64B Redis 读写；SQLite WAL 主键 upsert + select | 原生 `moka`、`fred` 与 `sea-orm` |
| S20 / S21 / S22 | 进程资源成本、2 小时 soak 与浏览器 | 启动耗时、空闲 RSS/CPU 与千连接内存（S20）；11 面混合长跑（S21）；Chrome 真机点击 morph（S22） | 裸 axum 进程（S20）与 WS echo（S22） |
| S23 | Search 检索与聚合插件 | 5000 行文档按租户检索分页与分类聚合（PostgreSQL `DatabaseEngine`） | 同数据 Meilisearch、Typesense 与 ClickHouse |
| S24 | Fly Resource 表格交互 | 600 行 5 列后台表轮流执行排序、翻页与筛选并导航整页重绘 | 额外校验本机/容器 CPU 与三类回执字节上限 |
| S26 / S26b | durable Event 可靠发布 | 带 `.key(..)` 发布事件并等待 1 个 vs 4 个 durable 订阅者全部完成（SQLite 与 PG） | 1 订阅者与 4 订阅者互比 |
| S27 | SQLite 业务写与 Task 争用 | 半数客户端执行业务写事务（间隔 20ms），半数并发提交持久 Task | 同库共享文件 vs `split` 独立 Task 文件 |
| S28 | WebSocket 逐帧身份复查 | 每帧执行 `require_identity` 后回显（内存存储、SQLite 实时查库与 `revalidate_every(1s)`） | 无鉴权 `plain` 对照与每帧 SQL 读次数 |

S11、S12、S12b 和 S27 用客户端标识和请求序号生成任务幂等键。只有同一次提交遇到 `CommitUnknown` 后重试才复用该键。共享存储每次启动使用独立命名空间。S11 内存模式为 262,144 个结果各留一个幂等键，保留 1 秒。比较版本时须使用相同的键生成规则和容量配置，避免把其他客户端的已有结果计作一次新任务。

通用判据与 AWS 10 台 `c7gd.medium`（1 vCPU，基线 `bcbec996`）SSH 放置硬下限：

| 维度 | 通过要求 |
| --- | --- |
| 稳态、2 倍过载与恢复 | 基线零错误且零有界拒绝；过载与恢复零错误，过载有效吞吐 `≥ 容量 50%`，撤载后恢复吞吐 `≥ 容量 80%` |
| AWS N=1 吞吐下限 | S4 `32,000/s`、S5 `59,000/s`、S6 `3,400/s`、S7 `89,000/s`、S8 `133,000/s`、S9 `49,000/s`、S13 `290,000/s`、S16 `21,000/s`、S17 `330,000/s`、S18 `14,000/s`、S19 `18,000/s` |
| AWS N=10 聚合扩容倍率 | S6 `≥ 7.0`（16 路跨连接扇出），S18 `≥ 3.0`（单实例 Redis AOF 瓶颈），其余各面统一 `≥ 9.0` |

S26、S27 与 S28 的成本结论：

- S26（durable 事件批量入组）：无 `.within` 时经 `TaskStore::admit_all` 单批 savepoint 原子写入，4 订阅者相对 1 订阅者 p50 比值从 3.39 降至约 2.08，差额来自 4 条独立持久 Task 的领取与结算。
- S27（共享 SQLite 写锁）：双池 `BEGIN IMMEDIATE` 加 `busy_timeout` 保持零 `database_busy` 报错，但 Task 连续提交使业务写吞吐降至分库模式的 0.10..0.31 倍；高写负载应配置 `tasks.storage.url` 拆库。
- S28（WS 身份复查）：SQLite 实时复查每帧需 3 次读（读记录、验账户、防撤销复活重读）；开启 `revalidate_every(1s)` 后吞吐追平无鉴权连接，单会话撤销最多延迟 1s 生效。

S16、S20、S21、S22 与 S24 的固定预算线：

| 面与指标项 | 硬上限 | 适用画像与说明 |
| --- | ---: | --- |
| S16 每操作 CPU / 回执字节 | `72.6us` / `359 B` | CPU 限校准画像（M5 Max 18 核），5% 细粒度回退由 `--icount` 拦截；字节全环境生效 |
| S24 每事件 CPU（本机 / 1 CPU 容器） | `6,000us` / `3,000us` | 分别在 `TIME_REFERENCE` 本机画像与单核 Linux 容器画像判定 |
| S24 排序 / 翻页 / 筛选回执字节 | `142,000 B` / `143,800 B` / `142,000 B` | 全环境生效（25 行表格带查看、编辑与更多菜单的完整导航 HTML） |
| S20 启动耗时 / 空闲 CPU / 10 进程内存比 | `400ms` / `3%` / `1.2` | 本机放置全平台生效；macOS 另判空闲 RSS `≤ 13.5 MiB`、每空闲 WS `≤ 192 KiB` |
| S21 两小时混合 soak | 末段 RSS `≤ 二段 × 110% + 4MiB` | 零 WARN/ERROR 日志，末段 p99 不超二段 2 倍，停服后句柄回落起点 |
| S22 浏览器运行时代码 / `MORPH_RATIO` | `320,000 B` / `≤ 8.0` | 日常 `browser-regression` 检查核心与基础表单脚本的总字节数和更新耗时。`kxed-livecell-browser` 按表单实际加载的全部框架脚本判定 `form.withinBudget` |

S22 在计数页测量点击更新，在独立的同源页测量 WebSocket 往返，最后打开 `/form` 渲染掩码输入、级联选择、数字和标签输入。脚本按 URL 去重，合计 `runtime.js` 和实际加载的 `kxed-*.js` 的未压缩字节。表单探针同时核对脚本注册和手机号提交值。`form.withinBudget` 为假时，程序打印测量值及 `BROWSER_FAIL`，退出码为 1。

S22 的 `MORPH_RATIO` 记录计数页 200 次点击，每次只采集计数器所在页面的一次更新，排除通知区和时钟。每次更新后对同一段 HTML 调用 20 次 `Kxed.patchDomTree`，取平均耗时作为空操作基线。增量 Patch 没有完整 HTML 时，基线使用更新后节点的 `outerHTML`。两组样本各去掉最慢的一成，再计算均值之比，上限为 8。脚本体积单独按未压缩字节数验收。

以下历史读数使用 `Alpine.morph`，与增量更新的计时口径不同。

- 第 i 至 k 批：第 i 批合入在 load average 5.4 到 7.5 下 3 次是 5.76 至 6.13，第 i 批集成的完整 gate 一次是 6.05，第 j 批集成的完整 gate 一次是 5.98，第 k 批集成的修复前首轮与最终 gate 各一次是 5.70 与 6.29。
- 第 l 至 p 批：第 l 批集成的首轮与走查修复后重跑各一次是 5.44 与 5.53，第 m 批集成的首轮与走查修复后重跑各一次是 6.01 与 6.11，第 n 与 o 批合并后集成的完整 gate 一次是 7.05，第 p 批集成的首轮、用例修复后与最终重跑各一次是 7.00、6.19 与 6.55。
- 超限排查顺序：先检查 leaving 节点保留、morph 钩子与字段存储失效逻辑，再核对宿主机负载。

### 3.10 perf-smoke

`cargo xtask perf-smoke` 是本机约 14 分钟的短时回归守卫，包含 3 次单进程 `kxed-gates`、16KiB 通道对照与 12 个核心性能面：

- 表决与复跑：`kxed-gates` 的数值波动（`FAIL_RATE`）按 3 次多数表决容忍瞬时毛刺，契约错误（`FAIL_CONTRACT`）出现一次即判 `FAIL`；S16 预算或单面过载恢复首次超限时自动单面复跑一次确认。
- 同轮归一：所有吞吐采用同轮对照比值消除宿主快慢差异（值越大表示 kxed 相对越慢，校准画像外 B0 归一项记 `UNKNOWN`）。
- 阈值调整：放宽任一上限前必须在同机与锚点 `0c223554` 交替运行对照；差异在 5% 以内才允许按波动重定，超出 5% 须先归因确认对应的新增契约成本。

| 比值项 | 计算口径 | 上限阈值 |
| --- | --- | --- |
| B1、B2、B3、F1 | 同轮 `B0 host_round_trip / kxed 速率`（3 次中位数） | B1 `0.0437`、B2 `1.710`、B3 `0.0900`、F1 `0.824` |
| F1d / S2-16K | `F1 内存速率 / F1d SQLite 速率`；`裸 TCP echo / Fabric 16KiB ask` | F1d `98.9`；S2-16K `2.303` |
| S1、S2、S3、S5、S7、S10、S15、S25 | 外部对照实现吞吐除以 kxed 吞吐（`ratio_vs_kxed`） | S1 `8.121`、S2 `1.615`、S3 `1.933`、S5 `1.445`、S7 `1.466`、S10 `1.846`、S15 `4.081`、S25 `1.576` |
| S4-plain / S3-secured / S4-secured | 无鉴权相对完整鉴权链；不带与带 `SecurityPlugin` 的吞吐比 | S4-plain `1.588`；S3-secured `1.808`；S4-secured `1.592` |
| S9、S13 | 3 次 `B0` 中位数除以该面 N=1 吞吐中位数（仅校准画像判定） | S9 `2.681`、S13 `0.421` |

#### 1 vCPU 容器冒烟

`cargo xtask perf-smoke --one-vcpu` 在绑定单核（`--cpus 1`）的 Linux 容器中运行同组测量，对照 `ONE_VCPU_CEILINGS` 独立阈值（中位数 × 1.25），提前拦截多核本机被客户端稀释的单核吞吐回退。

### 3.11 框架固定开销

相对裸 Axum 与裸 TCP 的固定差额来自有界准入、请求 ID、期限与 panic 边界、指标直方图、会话撤销复查及 Noise AEAD 加密。细粒度回归由 `cargo xtask perf-smoke --icount` 基于 Valgrind Cachegrind 统计每操作指令数（Ir）与 L1 指令缓存缺失（I1 miss）守卫，屏蔽宿主机负载干扰。

#### HTTP 每请求指令数

通过 4s 与 12s 双窗口差分抵消启停开销，并扣除同树裸 `S3/raw` 得到纯框架净增指令数（后台 SQLite 轮询静默），硬上限如下：

| 探针 | 涵盖的框架路径 | 净 Ir 上限 | 净 I1 miss 上限 |
| --- | --- | ---: | ---: |
| `S3/kxed` | 请求准入、request id、`RequestContext`、期限、panic 与审计作用域、直方图、维护快照与 ETag | 17,700 | 1,020 |
| `S3/secured` | `S3/kxed` 叠加合并手写 Tower `SecurityPlugin` 全套防线与限流 | 32,700 | 1,670 |
| `S4/plain` | 带登录路由装配但走匿名公开路径的基准开销 | 16,300 | 970 |
| `S4/kxed` | `S3/kxed` 叠加惰性 Cookie 解析、Session 读取、认证复查与 RBAC 路径裁决 | 91,000 | 3,850 |
| `S4/secured` | `S4/kxed` 叠加完整 `SecurityPlugin` 防线 | 110,000 | 4,650 |

#### Livecell 每事件指令数

`S16/kxed` 以开环 250 次/秒驱动同进程客户端与 Livecell 运行时以消除闭环合批抖动，全进程每事件硬上限为 Ir `175,500`、I1 miss `6,700`（锚点 `bcbec996` 的 1.05 倍），拦截本机计时放过的 5% 级退化。

#### dispatch 与 S9 每调用指令数

- `dispatch/kxed`：本机 `#[dispatch]` 往返（含原生 CBOR 四次编解码、panic 与操作者边界）扣除裸 Tokio 调度后的净上限为 Ir `3,900`、I1 miss `300`。
- `S9/kxed`：16 条闭环连接下 Presence 按 uid 推送的全进程每操作上限为 Ir `39,500`、I1 miss `2,500`。

## 4. 功能门禁

各层契约单测与集成测试归属见 [仓库布局第 10 节](../../docs/maintainers/LAYOUT.md#10-测试所有权)，真实应用进程故障注入判据见 [可靠性场景](../../docs/maintainers/RELIABILITY.md)。

## 5. 可重复运行命令

完整 release 性能与多进程门禁套件及成功标记清单如下（运行命令与环境变量见 [benchmark README](../README.md#运行)）：

| 二进制入口 | 覆盖章节与子命令 | 成功标记 |
| --- | --- | --- |
| `kxed-gates` | 第 3.1 至 3.3 节单进程微基准、框架持久任务与多进程容量 | `GATES PASS` |
| `kxed-fabric-orchestrator` | 第 3.4 节多节点汇合与故障收敛；`over-limit` 子命令跑 O7（`OVER_LIMIT PASS`） | `ORCH PASS` |
| `kxed-resident-orchestrator` | 第 3.5 节 R0-R14（含 `rolling`、`storm`、`cold-start`、`self-drain`）；`vm-suspend` 跑 R15（`VM_SUSPEND PASS`） | `RESIDENT PASS` |
| `kxed-event-orchestrator` | 第 3.7 节多节点 Event 扇出、背压与故障隔离 | `EVENTS PASS` |
| `kxed-task-orchestrator` | 第 3.6 节四后端共享存储持久 Task 与 MapReduce 扩容 | `DURABLE_TASKS PASS` |
| `kxed-saturate` | 第 2.1 节全部有界资源 60s 超限施压稳定性 | `SATURATE PASS` |
| `kxed-surfaces` / `soak` | 第 3.9 节全协议与插件性能面、过载恢复及 S21 两小时混合长跑 | `SURFACES PASS` |
| `kxed-livecell-browser` | 第 3.9 节 S22 无头浏览器首连与点击 morph 测量 | `BROWSER PASS` |

补充入口与抽检范围：

- `kxed-dispatch-orchestrator`（输出 `DISPATCH PASS`）用于开销拆解与 D-F 故障验证，不替代上表门禁。
- `verify-all` 的 `bench` 阶段自动抽检完整 `kxed-gates`、N=10 Fabric、10 个核心 N=1 性能面及 3 次 L17/L49 饱和测试。

### 5.1 基线记录与比较

`kxed-gates`、`kxed-task-orchestrator` 与 `kxed-surfaces` 支持写出 `format = 1` 的 JSON 基线记录，并经环境变量或 `cargo xtask bench-compare` 按默认 `10%` 容差（范围 `0.01..=0.50`）逐项比对：同硬件画像核对全部指标，异构主机仅核对 `host_independent` 比值指标并将绝对吞吐记为 `UNKNOWN`。

以同一主机、相同工具和测量范围的两份报告为例，容差取 `0.10`。

| 指标方向 | 基线 | 本次 | 比较结果 |
| --- | ---: | ---: | --- |
| 吞吐越高越好 | 1000 次/秒 | 900 次/秒 | 恰好达到下界，`PASS` |
| 尾延迟越低越好 | 100 ms | 111 ms | 超过 110 ms 上界，`FAIL` |
| 只做观测 | 200 个连接 | 280 个连接 | `INFO`，不参与裁决 |

换机器后绝对吞吐缺乏可比性，即使对照比值通过也不能给整次运行标 `PASS`。工具名或范围不同会直接报错，先统一运行参数。边界用例见[基线测试](../src/baseline/tests.rs)。

## 6. 验收记录

本文与 `benchmark/README.md` 不保存具体运行输出；每次实测记录必须绑定明确的 git commit、操作系统、CPU 与数据库配置，历史 `PASS` 不自动顺延至新提交。

## 7. 结果记录格式

正式性能验收报告遵循以下记录口径：

- 区分轻量调度吞吐与带 400 万次计算负载的扩容吞吐，区分瞬时批次耗时与稳态饱和吞吐，并附内存、尾延迟与拒绝计数。
- 多实例表格统一以同配置 `N=1` 计算「相对 1 实例」倍率；缺失单实例基线标 `UNKNOWN`，不适用单实例的故障项标 `SKIP`；间歇失败如实记录全部运行次数与每次结局。
