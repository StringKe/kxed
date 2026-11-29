# Fabric 传输选择

> [!NOTE]
> 本文定义 Fabric 跨进程加密传输协议、流量分档背压、wire kind 清单、放置视图多数派门控与 PSK 密钥轮换合同。传输基准直接链接产品代码，负载阈值与最近实测分别见 [性能与容量验收](../../../benchmark/docs/BENCH.md)、[benchmark 说明](../../../benchmark/README.md) 与 [性能数据](../../../docs/PERFORMANCE.md)。

## 产品定位

Fabric 是 kxed 运行时的内部通信底座，不是业务 API、Plugin 或独立中间件。`FabricKernel` 在默认装配执行任何 Plugin `build` 前启动，在全部 Plugin 完成停机后才于独立预算内最后关闭。

- **单实例与多实例透明一致**：`N=1` 直走内存 mailbox，`N>1` 按 `fabric.discovery.mode`（`"multicast"` / `"storage"` / `"seeds"`）发现对端并经私网加密会话传输内部 wire kind；业务层不感知 `NodeId` 也不直接调用 `tell` / `ask`。
- **职责分层**：Fabric 负责成员发现、加密传输、放置视图一致性与有界背压；持久任务的租约与至少一次执行由 Task 存储保证，实体串行与版本隔离由 Resident 保证，传输层严格区分「入队接纳」「执行完成」与结局未知的 `Interrupted`。

## 传输结论

`crates/runtime/src/fabric` 在成熟密码学与异步原语之上自主实现帧协议与多级背压：

- **本机短路与单连接加密会话**：本机调用不进网络栈；每对存活节点维护唯一 TCP 连接，交换 5 字节明文头（`KXEN` + `HELLO_VERSION`）、完成 Noise 握手、在 AES-256-GCM 层交换 28 字节 Hello 与至多 4096 项 wire 形状表后互发 1 字节接纳确认（跨 `HELLO_VERSION` 须整批替换升级，Kubernetes 步骤见 [deploy/k8s](../../../deploy/k8s/README.md)）：

| 握手与拨号条件 | 处置行为 | 指标或日志 |
|---|---|---|
| 对端不在视图、代次或能力不符、本机停机、已有同代/新代连接或连接已满 | 回拒绝字节并断开，不安装 session | 出站计 `kxed_fabric_dial_failure_total`，日志仅 debug |
| 网络、密钥或版本错误导致连续拨号失败 | 按 `(NodeId, generation, capability)` 指数退避（200ms 翻倍至 5s，装上或换代清零） | 每次失败照常计数 |
| 因 gossip 未收敛被拒导致拨号失败 | 重拨间隔封顶一个 mesh tick（100ms），不翻倍 | 每次失败照常计数 |
| 对端已发 `Departing` 宣告同代退出 | 停止对该代重拨，直至移出视图或换新代次 | - |
| 写出接纳确认后、安装路由前本机开始停机 | 拒绝安装并关连接，窗口内在途 ask 结算为 `Interrupted` | - |
| preamble 魔数非 `KXEN` 或 `HELLO_VERSION`（当前 18）不符 | 明文头与 gossip 层双重 fail-closed 拦截断开 | 异版本写 warn 并计 `kxed_fabric_hello_version_mismatch_total` |
| 版本不符或密钥不一致日志限频 | 出站在首败与原因变化时打 warn，入站按原因共享 30 秒限频窗口 | 其余降为 debug 并累计 `suppressed` |

- **单条 Session 信用分档与字节双控**：每条连接维护 `0..=256` 条应用信用与 `8MiB` 字节预算，触底或超字节立即回 `Reject::Busy`，最后 1 条槽位（`PROBE_CREDIT_RESERVE`）专留给 24 字节放置探针且免计 8MiB 预算：

```mermaid
flowchart LR
    req["出站应用帧 Tell / Ask"] --> gate{"信用槽位 0..=256 与 8MiB 预算"}
    gate -->|"剩余 > 32 且字节够"| bulk["洪泛与会话类：可用 224 槽 (33..=256)"]
    gate -->|"剩余 > 16 且字节够"| ask["Ask 调用类：可用 240 槽 (17..=256)"]
    gate -->|"剩余 > 1 且字节够"| ctrl["控制面 Tell：可用 255 槽 (2..=256)"]
    gate -->|"剩余 >= 1 (免计 8MiB)"| probe["放置探针保留槽：独占最后 1 槽 (1)"]
    gate -->|"槽位触底或超出 8MiB"| busy["立即返回 Reject::Busy"]
```

| 流量分档 | 可用槽位与地板 | 设计原因 |
|---|---|---|
| Event、广播、Task 结算提示、单连接推送与事件、`KIND_PLUGIN_SESSION`、Resident notify（8 个 kind） | 地板 32，最多用 224 条 | 受外部流量或扇出驱动，防洪泛耗尽控制通道 |
| Ask 帧（Resident call / release、Task 远端执行、业务 dispatch 等） | 地板 16，最多用 240 条 | 信用须等对端应答出队才归还，挂起调用长期占槽 |
| 其余控制面 Tell（Presence 同步、其余 Task 传输） | 地板 1，最多用 255 条 | 洪泛与挂起 Ask 压满后仍保底 15 条控制余量 |
| 放置探针（`KIND_PLACEMENT_VIEW`） | 地板 0，独占最后 1 条保留槽 | 免计 8MiB 预算，确保满载时不被误判静默拆连 |

- **时间轮、直派与隔离**：10ms 最小堆时间轮管理超时（零时限立即回 `Timeout`，超 30 年截断为 30 年）；无积压时 reader 解码后原地直派（`crates/runtime/src/fabric/session/dispatch.rs`）；入站 24 个业务 Ask 前置四条上限 16 的分类队列防慢类别饿死其他请求；正常停机发 `Departing` 帧通知对端停止无谓重试；`tell_acked` 由业务入队与 `AckBatch` 写出共同持信用锁，保证回执必先于 `Credit` 发出。

### 依赖边界

普通应用只依赖 `kxed`，`kxed::prelude` 与根路径均不暴露 `FabricHandle`、`NodeId`、`tell` 或 `ask`；`kxed-runtime` 仅面向完全自建生命周期与 `benchmark/` 开放。

## 哪些流量跨执行面

wire kind 定义于 `crates/runtime/src/fabric/types/mod.rs`（`0..=32` 为保留段，`#[dispatch]` 共用 `DISPATCH_KIND = 33` 并以 64 位函数键区分；HTTP/WS/TCP/UDP 连接本身不跨进程迁移，未注册 kind 回 `NoRoute`）：

| kind | 值 | 语义 | 生产者 -> 消费者 | 传输原语 |
|---|---|---|---|---|
| `KIND_PRESENCE_PUT` / `EVICT` | 3 / 4 | Presence 路由发布与删除 | `kxed-runtime` -> 全部活实例 | `tell`，`Dest::Topic` |
| `KIND_EVENT` | 5 | 领域事件跨实例投递 | `kxed-runtime` -> 每个活实例各一次 | `tell`，`Dest::Topic` |
| `KIND_CONNECTION_PUSH` | 7 | 单连接原始推送 | `kxed-runtime` -> canonical owner | `tell`，`Dest::User` |
| `KIND_PRESENCE_SYNC` | 8 | Presence 对账与退出同步 | `kxed-runtime` -> 指定对端 | `tell` / `tell_acked`，`Dest::Node` |
| `KIND_BROADCAST_EVENT` | 9 | 带 Event 编码的 topic 广播 | facade -> 具备 `PUBLIC_CONNECTIONS` 的活实例 | `tell_tagged`，`Dest::Topic` |
| `KIND_CONNECTION_EVENT` | 10 | 带 Event 编码的单用户推送 | facade -> canonical owner | `tell_tagged`，`Dest::User` |
| `KIND_TASK_EXECUTE` | 15 | Task 远端执行（持久任务附带完整租约） | `FabricTaskAdapter` -> 亲和或低负载执行节点 | `ask`，`Dest::Node` |
| `KIND_TASK_SETTLE` | 16 | 持久 Task 存储变更唤醒提示 | 纯接纳轮转单节点，含结算扇出全节点 | `tell`，`Dest::Node` |
| `KIND_TASK_CANCEL` / `STATUS` / `RESULT` | 17 / 18 / 19 | 显式内存 Task 取消、状态查询与结果等待 | `FabricTaskControlAdapter` -> owner 或候选节点 | `ask`，`Dest::Node` |
| `KIND_TASK_CRON_ADMIT` / `CANCEL` | 21 / 22 | 显式内存 Cron 模板宣告与取消传播 | `FabricCronPlacement` -> 具备 scheduling 的节点 | `ask`，`Dest::Node` |
| `KIND_TASK_PROGRESS` | 24 | 转发执行的任务将 `checkpoint` 进度回送发起节点 | `FabricTaskControlAdapter` -> 发帧节点 | `ask`，`Dest::Node`（drain 期仍接收） |
| `KIND_TASK_CRON_SEEN_HANDOFF` | 25 | 显式内存 Cron 的触发去重窗口交接 | `FabricCronPlacement` -> HRW 新 owner | `ask`，`Dest::Node` |
| `KIND_RESIDENT_CALL` / `NOTIFY` | 26 / 27 | Resident 请求调用与单向通知 | `kxed-runtime` -> HRW owner | `ask` / `tell_acked`，`Dest::Node` |
| `KIND_RESIDENT_RELEASE` | 28 | 接管前向前任索取释放确认与 fence 高水位 | `kxed-runtime` -> 前任 owner | `ask`，`Dest::Node` |
| `KIND_PLUGIN_SESSION` | 29 | 插件会话转发（Livecell 跨节点消息、WS 中继与上传票据） | 宿主 mesh 实现 -> Pinned owner 或公开连接节点 | `ask` / `tell_segmented`，`Dest::Node` |
| `KIND_PLACEMENT_VIEW` | 30 | 24 字节放置视图指纹与双向时钟回显探针 | mesh tick -> 全部成员 | `tell`，`Dest::Node`（mailbox 前拦截吸收） |
| `KIND_NODE_STAT` | 31 | `stat --cluster` 跨节点进程内计数采集 | management 端点 -> 全部存活成员 | `ask`，`Dest::Node`（drain 期仍应答） |
| `DISPATCH_KIND` | 33 | `#[dispatch]` 远端函数调用 | facade -> 按负载与预占选出的执行节点 | `ask`，`Dest::Node` |

多播与按用户寻址的聚合及限流规则：

- **`Dest::Topic` 扇出**：任一对端接纳即回 `Ok`（部分忙碌计 `kxed_topic_partial_busy_total`），全员失败按 `Busy > TooLarge > Closed > PeerDead > NoRoute` 聚合；`tell_acked` 多播失败优先返回 `Timeout` / `Interrupted` 防误当未执行重发。
- **`Dest::User` 收敛扇出两级限流**：已知 owner 单跳直投；路由为空时触发收敛扇出，并实施按 `uid` 窗口限流与否定缓存保护：

| 收敛扇出条件 | 处置行为 | 指标 |
|---|---|---|
| 路由为空触发收敛扇出 | 先试本机 hook，再向至多 31 个远端候选发带 ack 的帧 | `kxed_fabric_user_convergence_fanout_total` |
| 同一 `uid` 在 1 秒内已扇出满 4 次（`FANOUT_BURST`） | 抑制发帧：有否定记录回 `NoRoute`，否则回 `Busy`（`N=1` 直回 `NoRoute`） | `kxed_fabric_user_convergence_suppression_total` |
| acked 扇出候选非空且全员回 `NoRoute` | 写入容量 4096 的否定缓存（收到新 Put 或快照时清除） | 无 |
| 全进程在途 acked 扇出已达 16 个（`ACKED_IN_FLIGHT`） | 立即回 `Busy`，不扣该 `uid` 窗口次数 | `kxed_fabric_user_convergence_acked_full_total` |
| 4096 `uid` 表满且无过期项可清（每 250ms 至多扫一次） | 新 `uid` 共用每秒 256 次溢出池，耗尽回 `NoRoute` 或 `Busy`；已入表 `uid` 保底不变 | `kxed_fabric_user_convergence_suppression_total` |

`FabricHandle::push_user` 的结局映射如下：

| 投递路径 | 传输结局 | 返回 `UserPushError` |
|---|---|---|
| 已知 canonical owner | 仅入队不等 ack；`NoRoute`、`TooLarge`、`Closed` 原样映射，其余归为 `Busy` | `Rejected(Reject)` |
| 收敛扇出 | 任一候选接纳 / 全员 `NoRoute`（或单机无连接） / 载荷超限 | `Ok(())` / `Rejected(NoRoute)` / `Rejected(TooLarge)` |
| 收敛扇出 | 遇 `Busy`、`Overloaded`、`PeerDead` 或断连且无成功节点 | `Rejected(Busy)`（handle 关闭为 `Closed`） |
| 收敛扇出 | 1 秒 ack 超时或中途断连且无成功节点（可能已送达） | `Unconfirmed`（facade 映射为 `push_unconfirmed`） |

### wire 形状表

宏为 `#[task]`、`#[event]`、`#[dispatch]` 与 `#[resident]` 计算的 64 位形状指纹随 Hello 交换（业务载荷按字段名 CBOR 编码，见 [`SPEC.md` 第 7.10 节](../../../docs/SPEC.md#710-载荷编码与兼容)），仅作诊断不阻断收发：

| 比对结果 | 行为 | 指标 |
|---|---|---|
| 两端均声明同一 ID 但指纹不同 | 照常收发；建连打一条 warn 列出至多 16 个不符 ID | gauge `kxed_fabric_wire_shape_mismatch_peers` |
| 仅单端声明某 ID | 正常兼容，不告警 | 无 |

### wire golden

`crates/runtime/src/fabric/tests/wire_golden/mod.rs` 将握手、Hello、全系帧、探针与 gossip 字节钉死在 `HELLO_VERSION`（当前 `0x12` / 18）与 `pinned.rs` 追加表上；Resident、Event、Presence、facade Task/dispatch 与 `kxed-runtime` 内部共十一处 golden 测试同步守护内部 postcard 布局（Livecell 转发单独受 `LC_VERSION` 保护），任何不兼容改动均须同步抬升 `HELLO_VERSION`。

### trace context

帧头 `flags` 第 4 位 `FLAG_HAS_TRACE` 置位时紧跟 25 字节追踪头（16B trace id + 8B span id + 1B flags，仅限 Tell/Ask），由 `FabricHandle::traced(trace)` 注入、接收端交 `otel` 层还原 W3C 上下文。

### 能力校验

`crates/runtime/src/fabric/handle/kind_policy.rs` 在收发两端对称校验节点能力与停机闸门（发送端不满足直接回 `Busy`）：

| 准入要求 | 适用 kind |
|---|---|
| 具备 `TASK_EXECUTION` / `TASK_SCHEDULING` / `PUBLIC_CONNECTIONS` | `1,11,12,15,26,27,28` / `2,14,20,21,25` / `6,7,9,10,29` |
| `accepting` 为真且开启 `EXTERNAL_ROOT` 闸门 | `13, 20, 21, 25` |
| 开启 `INTERNAL_WORK` 闸门（忽略 `accepting`，保障停机释放握手与子任务收尾） | `14, 15, 16, 28` |
| 忽略 `accepting` 与闸门，排空期全程放行 | `17,18,19,22,23,24,29`、放置探针 `30`、运维快照 `31`、Presence 控制帧 `3,4,8` |
| 仅要求 `accepting` 为真 | 其余全部 kind（含 `26, 27` 与 `> 32`） |

### 已保留、未启用

保留段内的 `1, 2, 6, 11, 12, 13, 14, 20, 23` 无生产发送方，`0` 为最后空闲保留号，绝不回收给用户声明。Livecell 多实例页面在 token 前 16 位编码 `pinned_tag(NodeId, generation)` 经 `KIND_PLUGIN_SESSION` 转发，节点下线后引导浏览器重挂（见 [Livecell 多实例部署合同](../../livecell/docs/LIVECELL.md#8-多进程与部署)）。

## 成员面与放置视图

每个进程每 100ms 刷新并经 chitchat 发布以下状态键：

| 状态键 | 编码格式 | 缺失或非法时 |
|---|---|---|
| `fabric_addr` / `capabilities` / `task_gates` | TCP advertise 地址 / 6 位 hex 能力掩码 / 2 位 hex 闸门 | 丢弃整条对端记录 |
| `accepting` / `resident_hosting` | `true` / `false` | 视为 `false` |
| `work_intake` | `true` / `false`（进入停机 drain 立即置 `false` 切走新任务与 dispatch，不改 `placement_view`） | 缺失视为 `true` |
| `queue_depth`、`conn_count` | 十进制整数 | 视为 `0`，仅作负载选路与观测 |
| `placement_view` / `placement_silent` | 16 位 hex blake3 指纹 / 逗号分隔升序 32 位 NodeId（至多 32 项） | 视为 `None` / 空报告 |
| `cluster_consistent` | 16 位 hex [集群一致键](../../../docs/CONFIGURATION.md#集群一致键) 摘要（不符计 `kxed_fabric_cluster_consistent_mismatch_total` 并 30s 限频 warn，不拆网） | 跳过比对 |

放置策略分两类：可从存储重建的 Resident 与显式内存 Cron 用 HRW 哈希（扩缩容仅迁移约 `1/N` 键，停机用 `resident_peers_adopted()` 确认切换，见 [`RESIDENT.md` 第 6 节](RESIDENT.md#6-接管门控)）；纯内存 Livecell 页面用 Pinned 标签直达；默认持久 Task 与 Cron 直接由共享数据库或 Redis 协调。

### 失效检测与 session 生命周期的配置

| Config key | 默认值与合法范围 | 含义 |
|---|---|---|
| `fabric.detector.phi_threshold` | `8.0`（`(0.0, 64.0]`） | phi accrual 判死阈值，越大越容忍网络与调度抖动 |
| `fabric.detector.gossip_interval` | `500ms`（`50ms..=5s`） | gossip 同步与孤立期域名解析周期；采样窗口取 `[1×, 10×]` |
| `fabric.detector.dead_node_grace` | `1h`（`1m..=24h`） | 已判死节点在 gossip 状态中的保留时长 |
| `fabric.detector.deletion_grace` | `15m`（`1m..=dead_node_grace + 10m`） | KV 删除标记保留期（`dead_node_grace < 5m` 时须同步调短） |
| `fabric.session.retire_timeout` | `3s`（`100ms..=60s`） | 运行期被新连接替换的旧 session 排空时限（停机直接 abort） |

### `fabric.placement.quorum` 的传输面含义

- **配置推导与校验**：单实例（`fabric.seeds` 为空且未开 `fabric.discovery.mode`）时固定为 `1`；启用组网时缺省取 `fabric.placement.expected_nodes / 2 + 1`（两者均未配、最终值 `< 2` 或 `quorum * 2 <= expected_nodes` 直接拒绝启动；未开启组网的实例若运行期被连入则打 warn）。
- **3 秒探针新鲜度与隔离范围**：`PlacementAgreement` 由每 100ms 直推的 `KIND_PLACEMENT_VIEW` 双向时钟回显验证 3 秒新鲜度 TTL，`agreeing >= quorum` 才放行有状态放置（见 [BENCH 第 3.5 节](../../../benchmark/docs/BENCH.md#35-resident-多进程门禁)）；未达多数派仅使 Resident 与内存 Cron degraded，不阻断普通 `tell`/`ask` 与推送（半死节点满 15s 静默剥离，见 [`RESIDENT.md` 第 7 节](RESIDENT.md#7-容错边界)）。
- **运行期高水位防脑裂**：未配 `expected_nodes` 时按活节点峰值检查 `peak > 1 && quorum <= peak / 2`，触发即置 `kxed_fabric_placement_quorum_undersized = 1` 并锁定 `QuorumUndersized`（优雅退出自动下调，崩溃缩容调 `reset_fabric_peak_live_nodes()`）。

## 所有权和数据路径

全部队列、请求表与连接协程归 `FabricKernel` 所有，在 `PluginManager` 12 秒停机预算结束后执行独立收尾（此时尚未开始的排队 Ask 直接回 `Closed` 供对端改投，仅运行中 handler 等至截止后返回 `Interrupted`）。入站密文原地解密零拷贝交付，连接非 `Departing` 关闭时未执行帧计入 `kxed_fabric_inbound_drop_total{reason="session_closed"}`。

### 投递结局的三分类

`AskError` 与 `AckError` 提供互斥完备的三分类谓词：

| 分类谓词 | `AskError` 变体 | `AckError` 变体 | 调用方安全动作 |
|---|---|---|---|
| `is_never_delivered()` | `PeerDead`、`Closed`、`NoRoute` | `PeerDead`、`Closed`、`NoRoute`、`TooLarge` | 确定未进入对端 handler，可立即换节点重发 |
| `is_backpressure()` | `Busy`、`Overloaded` | `Busy`、`PeerBusy`、`Overloaded` | 暂时过载未执行，退避后重试安全 |
| `may_have_executed()` | `Timeout`、`Interrupted`、`TooLarge`、`Handler(_)` | `Timeout`、`Interrupted` | 对端可能已执行（含应答超限），禁止自动重发，由业务幂等裁决 |

单对端在途配额上限 256 槽（超限回 `Overloaded` 并计 `kxed_fabric_ask_peer_quota_full_total` / `ack_peer_quota_full_total`），串线伪造结算帧丢弃并计 `kxed_fabric_foreign_settle_total`。每条 session 关闭与入站握手拒绝分类统计如下：

| 指标族 | 标签或细分计数 | 触发条件 |
| --- | --- | --- |
| `kxed_fabric_session_close_total{reason}` | `write_error` / `read_error` / `protocol` / `silent` / `internal` / `retired` / `shutdown` | 写失败、读 EOF/错误、非法帧或信用越界、15s 无探针拆连（另计 `kxed_fabric_silent_session_reap_total` 并开启 10s/5s×3 keepalive 与 Linux 30s `TCP_USER_TIMEOUT`）、内部协程异常、换代退休、正常停机 |
| 入站握手与准入拒绝 | `kxed_fabric_accept_handshake_failure_total` / `auth_reject_total` / `hello_version_mismatch_total` / `accept_peer_reject_total` | 握手 I/O 或超 2s、首包密钥不匹配、版本不符、握手后接纳条件不满足 |

## 为什么没有直接采用 RPC 或 actor 框架

多实例集群底座须同时满足「本机零网络栈开销、原生区分非阻塞 `tell` 与 `ask`、条数与字节双维背压、单连接多路优先级调度、以及与成员代际和停机预算合一」五项约束：

| 底层或候选组件 | 处置结论与原因 |
|---|---|
| `tokio`、`bytes`、`flume`、`blake3`、`snow`、`ring`、`curve25519-dalek` | 直接复用为异步、零拷贝、通道、哈希与 Noise/AEAD 密码学基础零件 |
| `kxed-chitchat`（[`third_party/chitchat`](../../../third_party/README.md) 安全补丁副本） | 复用承担 UDP gossip 成员控制面，不承载高吞吐业务帧流 |
| `quinn`（QUIC） / `tarpc`、`tonic`、`remoc` / 远程 actor 框架 | 证书开销与流字节窗口无法替代本机短路与条数信用分档；RPC 缺原生非阻塞 `tell`；远程 actor 强绑业务范式 |

域名 seed 解析限制单域名至多一个后台解析线程（单轮限时 5s，超时计 `kxed_fabric_seed_resolve_failure_total` 并在下一轮复用原 future 防线程泄漏）。

## 安全与可观测性

### `fabric.psk` 提供什么

任一 Fabric 端点（cluster/gossip 的 `bind` 或 `advertise`）离开回环地址时必须配置至少 32 UTF-8 字节的 `fabric.psk`（`KXED__FABRIC__PSK`，过短时报 `fabric.psk must be at least 32 bytes` 且不回显原值；全回环省略时单机用随机密钥，带回环 `seeds`/`bind` 用联调常量 `kxed-fabric-loopback-only`，见 [配置说明](../../../docs/CONFIGURATION.md) 与 [安全说明](../../../SECURITY.md#fabricpsk-的安全属性)）。子密钥经 `blake3::derive_key` 派生：

| 子密钥 | 派生上下文与用途 |
|---|---|
| `root` / `key_id` | `"kxed-fabric-psk-v8"` 根密钥；`"kxed-fabric-key-id-v8"` 前 8 字节标识密钥 |
| Noise PSK | `"kxed-fabric-noise-psk-v8"`：驱动 TCP `Noise_NNpsk0_25519_AESGCM_SHA256` 握手（5B preamble 入 prologue），握手后转 `ring` AES-256-GCM 记录层（单条明文上限 65519B，严格递增 `u64` nonce） |
| gossip 组密钥 | `"kxed-fabric-gossip-key-v8"`（绑定 `cluster_id`）：封装 UDP 44B 明文头（`KXG` + 版本 + 8B `cluster_tag` + 8B `key_id` + 16B `salt` + 8B `counter`）+ 密文 + 16B tag，接收端维护 RFC 6479 的 1024 位防重放窗口 |

### 边界

TCP 会话具备临时 X25519 前向保密且不绑定 IP（兼容容器 NAT）；但组共享 PSK 下任一持钥节点均可代表集群成员发言，且未认证连接仍消耗握手算力，生产环境须将 `7900/tcp` 与 `7901/udp` 隔离在私网内。

### 密钥轮换

通过只收不发的过渡密钥 `fabric.psk_accept`（`KXED__FABRIC__PSK_ACCEPT`）按三阶段滚动重启完成零中断换钥：

| 阶段 | 全集群配置 | 混布互通与推进条件 |
|---|---|---|
| A | `psk = 旧`、`psk_accept = 新` | 全员发旧密钥，预装新密钥接收能力 |
| B | `psk = 新`、`psk_accept = 旧` | 新旧节点命中对方 `accept` 槽位互通；待 `kxed_fabric_psk_accept_total{key="accept"}` 与 `gossip_accept_total{key="accept"}` 停止增长后进入 C |
| C | `psk = 新`，移除 `psk_accept` | 全员统一使用新密钥，`kxed_fabric_psk_accept_configured` 归 0 |

### 可观测性

配置 `server.management.bind` 可将 `/metrics`、`/healthz`、`/readyz` 隔离至专属运维端口；内部拒绝日志按 kind 5 秒限频且绝不打印业务载荷或用户 `uid`。核心排障指标如下：

| 指标 | 排障含义 |
|---|---|
| `kxed_fabric_placement_silent_peers` / `excluded_peers` | 超 3s 未收到探针的对端数 / 已满 15s 被多数派剥离出放置候选集的成员数 |
| `kxed_fabric_mesh_tick_stall_total` | 本机 mesh 循环间隔超 3s 的停顿次数（区分本机进程冻结与网络断连） |
| `kxed_fabric_inbound_drop_total{reason}` / `ask_reject_total{reason}` | 入站丢帧（`busy`、`drop_oldest`、`no_route`、`rejected`、`panic`、`session_closed`）与出站 ask 被拒计数 |
| `kxed_fabric_auth_reject_total` / `gossip_auth_reject_total` | TCP 握手或 UDP gossip 密钥不匹配拒绝计数 |
| `kxed_fabric_psk_accept_total{key}` / `gossip_accept_total{key}` / `psk_accept_configured` | 主备密钥命中统计与轮换配置状态标志 |
| `kxed_fabric_wire_shape_mismatch_peers` / `cluster_consistent_mismatch_total` | 存在载荷形状差异的活跃会话数 / 集群一致键摘要不符累计人次 |

## 产品验证

传输层性能与故障恢复由顶层 [`benchmark/`](../../../benchmark/README.md#运行) 在真实 `FABRIC_PSK` 加密路径上验证（阈值见 [BENCH 第 3.1 至 3.5 节](../../../benchmark/docs/BENCH.md#3-release-性能门禁)）。未在当前工作树实测的项记为 `UNKNOWN`；对比 `--channel-control` 裸 TCP 基线时须区分多核合批摊薄环境与 1 vCPU 单核共享调度环境。
