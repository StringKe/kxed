# Fabric 实现设计

> [!NOTE]
> Fabric 是框架私有的进程间通信与成员底座，不进入 `kxed::prelude`。本文说明本机内存直通路径、gossip 成员视图、加密 TCP 会话与有界队列调度；握手加密、wire kind 与选型依据见 [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md)。

## 1. 本机路径

Fabric 的本机投递复用与 `N>1` 相同的 local mailbox、ask table、ack table 与 deadline wheel。零配置进程虽在回环端口绑定监听，但发往本机的调用直接进入内存 mailbox，跳过 socket 与帧编解码，使 `N=1` 成为同一套运行时的最短路径而非特例分支。

本机 mailbox 采用容量 4096 的 `flume` 有界通道，并受全进程 16MiB 字节预算约束（Tell 持有至出队或丢弃，Ask 持有至 handler 结束或取消）：

- **Tell 非阻塞入队**：执行 `try_send`，队列满转 `Busy`，通道关闭转 `Closed`；本机载荷保持 `Bytes` 零拷贝传递（Task 输入仅在准入时序列化一次）。
- **Ask 额度与取消对称**：先占 correlation 槽位再入队，共享全进程 1024 个 handler permit；调用方超时或丢弃 future 时立即移除槽位（与远端 `CancelAsk` 对称），取消排队或运行中的 future 并归还配额。
- **并发派发与 panic 隔离**：local worker 用 `FuturesUnordered` 等待 Ask 额度而不阻塞后续 Tell，拿到额度后派生受 `TaskTracker` 管控的 Tokio 任务利用多核；Ask panic 转为 `AskError::Handler("handler panic")`，Tell panic 仅丢弃当帧并累加 `kxed_fabric_inbound_drop_total`。

## 2. 成员和 mesh

每个实例内的 Fabric 拆分为成员面（UDP gossip 维护存活视图与节点能力）与数据面（加密 TCP session 可靠传输业务帧），成员视图直接驱动数据面建拆连接：

```mermaid
flowchart TB
    subgraph A["实例 A"]
        a_call["业务调用：tell、ask"] --> a_route{"目标在本机？"}
        a_route -->|"是"| a_box["本机 mailbox，不经过 socket"]
        a_route -->|"否"| a_sess["数据面：session"]
        a_mem["成员面：gossip，维护成员视图"] -.->|"决定与谁建 session"| a_sess
    end
    subgraph B["实例 B"]
        b_mem["成员面：gossip，维护成员视图"] -.->|"决定与谁建 session"| b_sess["数据面：session"]
        b_sess --> b_box["本机 mailbox，交给 handler"]
    end
    a_mem <-->|"UDP：成员、能力、放置视图指纹"| b_mem
    a_sess <-->|"TCP：每对实例一条，Noise 握手后加密"| b_sess
```

节点启动后按选定的 `fabric.discovery.mode` 组网：`fabric.discovery.mode = "multicast"`（本机/局域网同集群 AEAD 组播信标）、`"storage"`（云 VPC 经宿主注入的 `FabricHandle::discover_peers` 读写共享 SQL/Redis 控制表心跳）或 `"seeds"` 搭配 `fabric.seeds`（固定种子 / K8s；省略 `mode` 且配了 `seeds` 时自动归入 `"seeds"`，未配则归入 `"none"` 单实例）。各存活实例同步 `NodeId`、generation、能力位与放置指纹，由较小 `NodeId` 一方主动建立唯一双向 TCP session；成员离开或换代时淘汰旧连接。

### 2.1 成员面

成员面基于 `kxed-chitchat`（chitchat 0.14 补丁副本，`ProtocolVersion::V0`）与 AES-256-GCM 加密 UDP 传输（按发送方 salt 维护 1024 位防重放窗口，异集群丢弃，密钥不符计 `kxed_fabric_gossip_auth_reject_total`，见 [`FABRIC-TRANSPORT.md`](FABRIC-TRANSPORT.md#安全与可观测性)），周期发布以下状态键：

```text
node_id, generation, gossip_advertise
fabric_addr
capabilities
task_gates
resident_hosting
placement_view
placement_silent
queue_depth
conn_count
```

- **视图指纹与静默列表**：`placement_view` 对按 `NodeId` 排序的 `(id, generation, accepting, task_gates, capabilities, resident_hosting)` 计算 blake3 指纹（排除静默节点能力位，不含高频负载计数）；`placement_silent` 记录连续 15 秒无探针的对端供 [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) 静默剥离。
- **100ms 无锁投影**：mesh 循环每 100ms 扫描存活节点（要求 `fabric_addr` 为合法单播地址，同 `NodeId` 取最大 generation），在常数 `O(32)` 空间内取最小 32 个节点构建 `MembershipProjection` 经 `ArcSwap` 发布；仅拓扑或能力键变化才推进 epoch，`queue_depth` 独立刷新负载快照，单次 TCP EOF 不反推成员死亡。
- **启动突发与受控 DNS**：启动前 3 秒每 100ms 突发同步，随后恢复 `500ms` 周期；孤立期按 `gossip_interval` 轮换解析域名 seed，发现对端后降为每 60 秒解析一次未知地址愈合分区。

失效检测参数（合法范围见 [配置参考](../../../docs/CONFIGURATION.md)）：

| 参数项 | 默认值与来源 |
|---|---|
| gossip interval | `fabric.detector.gossip_interval`，默认 `500ms` |
| phi threshold | `fabric.detector.phi_threshold`，默认 `8.0` |
| sampling window | 1000（初值等于 gossip interval，上界为 10 倍即默认 `5s`） |
| dead node grace | `fabric.detector.dead_node_grace`，默认 `1h` |
| deletion grace / marked-for-deletion grace | `fabric.detector.deletion_grace` 默认 `15m`（`1m` 至 `dead_node_grace + 10m`）；标记删除宽限 `15m` |

### 2.2 数据面 session

- **握手与准入复核**：连接先交换 5 字节明文头（`KXEN` + 版本号），经 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手后在 AES-256-GCM 记录层交换 28 字节 Hello 与至多 4096 项 wire 形状表，最后互发 1 字节接纳确认。异版本一律 fail-closed 断开并计 `kxed_fabric_hello_version_mismatch_total`；不满足同代存活、未停机或容量未满时回拒绝字节并计 `kxed_fabric_accept_peer_reject_total`（版本与密钥告警按 30s 窗口限频）。
- **拨号退避与离开锁**：网络、密钥或版本失败按 `(NodeId, generation, capability)` 指数退避（200ms 翻倍至 5s 封顶）；因 gossip 未收敛被拒仅等一个 100ms tick；对已发 `Departing` 的同代对端停止重拨（安装连接与记录 `Departing` 共用同一把锁）。
- **精确连接归属与终局故障**：在途 ask/ack 绑定 `(NodeId, session route token)`，断连仅将该连接上的请求置为 `Interrupted`（见 [Fabric 传输](FABRIC-TRANSPORT.md#投递结局的三分类)）；I/O 断开立即翻转 `is_closed` 退出选路，读写或消费协程异常退出会触发 `FabricHandle::task_failure` 进入进程停机。
- **32 节点上限与峰值高水位**：存活节点超 32 个（最多 31 条远端连接）时置 `kxed_fabric_over_capacity = 1` 并令放置面 `OverLimit` fail-closed，普通协议与本机 Task 照常服务；`kxed_fabric_peak_live_nodes` 仅在对端发 `Departing` 时递减（崩溃缩容需调 `reset_fabric_peak_live_nodes`），防止对称分区后少数派误解除 `quorum_undersized`。

## 3. frame 和队列

### 3.1 Frame

节点间明文流采用 `u32le` 长度前缀加 42 字节定长头部：

```text
u8   flags：bit 0-2 frame type，bit 3 FLAG_WANT_ACK，bit 4 FLAG_HAS_TRACE
u8   reserved = 0
u16  kind
u128 id
u128 corr
u16  dest type
u16  dest length
u16  metadata length
[25] trace context（仅 FLAG_HAS_TRACE 置位时出现：16B trace id + 8B span id + 1B flags）
bytes destination key
bytes metadata
bytes payload
```

- **帧类型与字段边界**：含 `Tell`、`Ask`、`Reply`、`ReplyTooLarge`、`CancelAsk`、`AckBatch`、`Reject`（仅编码 `Busy`、`Closed`、`NoRoute`、`TooLarge`）、`Credit` 与 `Departing`。`FLAG_HAS_TRACE` 仅限 Tell/Ask 使用；单帧 payload 上限 64KiB，metadata 上限 2KiB（仅限 kind 13..=25 与 `KIND_PLUGIN_SESSION`），`CancelAsk` 禁带多余字段。
- **零拷贝分段与整帧校验**：出站 Tell/Ask/Reply 保持「定长头 + destination + metadata + `Bytes` payload」四段，多节点扇出 `O(1)` 共享 `Bytes`，writer 用栈上至多 `32 × 4 = 128` 个 `IoSlice` 推进；reader 完整校验整帧后才入队，半帧 EOF 或违例立即拆连。

### 3.2 Outbound credit 和调度

每条 session 出站应用队列容量 256、初始信用 256 且受 8MiB 字节预算约束（不足回 `Busy`）。Tell 出队即归还信用，Ask 持有至 Reply/Reject 离开对端写队列才归还，累计满 32 条或 1ms 发一次 `Credit`（越界超 256 拆连）。writer 按五级严格优先级合批（满 32 帧或 64KiB 加密写出，未满纯 Tell 让出一次调度补齐，其余立即写出）：

1. `CancelAsk`（独立 32 槽控制队列，不占应用信用，可抢占待写批次）
2. 到期的 `Credit` 控制帧
3. `AckBatch`（每帧最多合并 32 个消息 ID）
4. `Reply` 与 `Reject`（独立 256 槽应答通道，溢出判定对端越窗违例直接拆连）
5. `Tell` 与 `Ask` 应用帧

远端入站队列同样受 256 条与 8MiB 预算保护：

| 入站边界条件 | 处置行为 | 指标 |
|---|---|---|
| 信用异常失同步导致 256 条满 | 淘汰队首最旧项归还租约与信用，零拷贝接纳新帧（被淘汰 Ask 回 `Busy`，Tell 丢弃） | `kxed_fabric_inbound_drop_total` |
| 8MiB 字节预算不足 | 准入前拒绝当帧（acked tell 与 ask 回 `Busy`，普通 tell 丢弃），不淘汰旧帧 | 无 |
| 对端先发 `Departing` 再关连接 | 按序同步路由队列内剩余 Tell（至多 256 条） | 无 |
| 其余原因关闭连接 | 丢弃未路由 Tell 与未获执行额度的排队 Ask | `kxed_fabric_inbound_drop_total{reason="session_closed"}` |

### 3.3 Ask 和 AckBatch

- **分片等待表与时间轮**：全进程 `AskTable` 与 `AckTable` 各 1024 槽（单对端限 256 槽、16 锁分片；`AckTable` 按 `(peer, id)` 索引支持多播），共享 10ms 最小堆时间轮（落在 `[deadline, deadline + 10ms)` 内的应答仍算成功）；丢弃 `PendingAsk` 立即清槽并补发 `CancelAsk`。
- **入站 Ask 四分类隔离**：每条 session 24 个业务 Ask 执行额度前置四条上限 16 的 FIFO 队列（`KIND_TASK_EXECUTE`、`KIND_RESIDENT_CALL`、其余 Task ask、其余业务 ask），慢类别挂满仍给其他类别保底留出 8 个槽位；`KIND_RESIDENT_RELEASE` 走独立的每 session 4 个控制额度。原子取消位与 RAII 守卫确保任意阶段取消均恰好释放一次信用与租约（单连接应答缓冲上界约 16.5MiB）。
- **入队确认 `AckBatch`**：仅在接收侧准入入队后生成（Presence 控制帧在准入内直接合并状态），用 32 项定长栈数组批量唤醒 waiter；对端回 `Busy` 映射为 `AckError::PeerBusy`，与本机拒发 `AckError::Busy` 严格区分。
