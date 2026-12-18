# Fabric 路由与队列

Fabric 在运行时内部传递消息。排查本机拥塞看 mailbox 和 Ask 配额，排查跨节点失败先看[成员与连接](#2-成员和-mesh)，再查[握手与密钥](FABRIC-TRANSPORT.md)。

## 1. 本机路径

发往本机的调用直接进入内存 mailbox，跳过 socket 和帧编解码。主包按默认配置启动单实例时仍会监听回环端口，复用多实例的 ask table、ack table 与 deadline wheel。单独组装运行时且无需网络时可以用 `FabricHandle::local_only`。

本机 mailbox 采用容量 4096 的 `flume` 有界通道，并受全进程 16MiB 字节预算约束（Tell 持有至出队或丢弃，Ask 持有至 handler 结束或取消）：

- **Tell 非阻塞入队**：执行 `try_send`，队列满转 `Busy`，通道关闭转 `Closed`；本机载荷保持 `Bytes` 零拷贝传递（Task 输入仅在准入时序列化一次）。
- **Ask 额度与取消对称**：先占 correlation 槽位再入队，共享全进程 1024 个 handler permit；调用方超时或丢弃 future 时立即移除槽位（与远端 `CancelAsk` 对称），取消排队或运行中的 future 并归还配额。
- local worker 用 `FuturesUnordered` 等待 Ask 额度，后续 Tell 可继续派发。拿到额度后由 `TaskTracker` 管理新建的 Tokio 任务。
- Ask 处理函数 panic 时返回 `AskError::Handler("handler panic")`。Tell 只丢弃当帧并累加 `kxed_fabric_inbound_drop_total`。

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

用 `fabric.discovery.mode` 选择发现方式。省略时，有 `fabric.seeds` 就用 `"seeds"`，否则用 `"none"`。

| 模式 | 适用场景 | 如何找到对端 |
| --- | --- | --- |
| `"none"` | 单实例 | 不主动发现 |
| `"multicast"` | 本机或局域网 | 设置 `fabric.discovery.mode = "multicast"`，接收同集群的 AEAD 组播信标 |
| `"storage"` | 共享任务存储、没有固定节点地址 | 主包通过共享 SQL 或 Redis 控制表交换 gossip 地址 |
| `"seeds"` | 固定种子或 K8s | 读取 `fabric.seeds` |

存活实例同步 `NodeId`、generation、能力位与放置指纹。`NodeId` 较小的一方发起连接，两端共用一条双向 TCP session。成员离开或换代时淘汰旧连接。

自行接入服务发现时，可多次调用 `App::fabric_discovery` 叠加 `PeerDiscovery` 来源。替换整个成员后端用 `App::fabric_membership`，若还要传入监控后台终止的 Future，改用 `App::fabric_membership_with_termination`。后两个入口[共用一个位置](../../kxed/src/app/fabric.rs)，重复设置会导致启动失败。

### 通过存储发现节点

各实例使用相同的 `fabric.cluster.id` 和[任务存储命名空间](STORAGE.md#facade-配置)。主包接受 PostgreSQL、MySQL、Redis 或显式共享的 SQLite 文件。内存和默认本地文件不满足条件。自定义存储需要提供共享控制表，否则启动报错。

[发现循环](../../kxed/src/assembly/peer_discovery.rs)把本机 `gossip_advertise` 写入有效期 30 秒的 `PeerSeed` 记录，读取同集群的对端地址并交给 `FabricHandle::discover_peers`。没有远端会话时每 500ms 同步一次，建连后每 5 秒一次。正常停机会尝试移除记录，异常退出靠记录过期。

若库里已有对端记录但仍未建连，先从对端检查宣告的 UDP 和 TCP 地址是否可达。存储只提供发现地址，存活判断、放置与业务消息仍走节点间网络。可对照[无固定种子的多进程测试](../../kxed/tests/storage_peer_discovery.rs)。

### 2.1 成员面

`kxed-chitchat` 基于 chitchat 0.14 的补丁副本，协议为 `ProtocolVersion::V0`。UDP 传输使用 AES-256-GCM，按发送方 salt 维护 1024 位防重放窗口。

异集群消息直接丢弃，密钥不符计 `kxed_fabric_gossip_auth_reject_total`。见[安全与可观测性](FABRIC-TRANSPORT.md#安全与可观测性)。节点身份包含 `node_id`、generation 和 gossip 地址，成员另行发布以下[状态键](../src/fabric/membership/gossip_values.rs)。

```text
fabric_addr
capabilities
accepting
task_gates
resident_hosting
work_intake
placement_view
placement_silent
cluster_consistent
queue_depth
conn_count
```

- `placement_view` 按 `NodeId` 排序，对 `(id, generation, accepting, task_gates, capabilities, resident_hosting)` 计算 blake3 指纹。排除静默节点能力位和高频负载计数。
- `placement_silent` 记录连续 15 秒未发探针的对端，用于[剥离静默节点](RESIDENT.md#52-视图一致性-quorum)。
- mesh 每 100ms 扫描存活节点，仅接受合法单播 `fabric_addr`。相同 `NodeId` 取最大 generation。以 `O(32)` 空间保留最小的 32 个节点，构造 `MembershipProjection` 后经 `ArcSwap` 发布。
- 仅拓扑或能力键变化时推进 epoch。`queue_depth` 独立刷新负载快照。单次 TCP EOF 不判定成员死亡。
- **启动突发与受控 DNS**：启动前 3 秒每 100ms 突发同步，随后恢复 `500ms` 周期；孤立期按 `gossip_interval` 轮换解析域名 seed，发现对端后降为每 60 秒解析一次未知地址愈合分区。

失效检测参数（合法范围见 [配置参考](../../../docs/reference/CONFIGURATION.md)）：

| 参数项 | 默认值与来源 |
|---|---|
| gossip interval | `fabric.detector.gossip_interval`，默认 `500ms` |
| phi threshold | `fabric.detector.phi_threshold`，默认 `8.0` |
| sampling window | 1000（初值等于 gossip interval，上界为 10 倍即默认 `5s`） |
| dead node grace | `fabric.detector.dead_node_grace`，默认 `1h` |
| deletion grace / marked-for-deletion grace | `fabric.detector.deletion_grace` 默认 `15m`（`1m` 至 `dead_node_grace + 10m`）；标记删除宽限 `15m` |

### 2.2 数据面 session

握手分三步完成。

1. 交换 5 字节明文头（`KXEN` 和版本号），执行 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手。
2. 在 AES-256-GCM 记录层交换 28 字节 Hello 和最多 4096 项 wire 形状表。
3. 互发 1 字节准入结果。双方都接纳后才使用连接。

| 拒绝条件 | 行为 |
| --- | --- |
| 版本不同 | 断开并计 `kxed_fabric_hello_version_mismatch_total`。版本与密钥告警按 30s 窗口限频 |
| 对端非同代存活、本机正在停机或容量已满 | 回拒绝字节并计 `kxed_fabric_accept_peer_reject_total` |

- **拨号退避与离开锁**：网络、密钥或版本失败按 `(NodeId, generation, capability)` 指数退避（200ms 翻倍至 5s 封顶）；因 gossip 未收敛被拒仅等一个 100ms tick；对已发 `Departing` 的同代对端停止重拨（安装连接与记录 `Departing` 共用同一把锁）。
- 在途 ask/ack 绑定 `(NodeId, session route token)`。断连后 `is_closed` 立即生效，选路排除该连接。仅其在途请求转为 [`Interrupted`](FABRIC-TRANSPORT.md#投递结局的三分类)。
- 读写或消费协程异常退出时，`FabricHandle::task_failure` 触发进程停机。
- 存活节点上限 32 个，最多 31 条远端连接。超限时 `kxed_fabric_over_capacity = 1`，放置返回 `OverLimit`。普通协议与本机 Task 继续服务。
- 对端发送 `Departing` 时自动下调 `kxed_fabric_peak_live_nodes`。突然失联时保留高水位，避免分区期间错误发放归属。

若出现 `QuorumUndersized`，先比对各节点存活视图和实际部署规模。临时断连应恢复网络或进程。只有确认永久缩容、排除网络分区，并核对新规模的 quorum 后，才在受影响进程调用 `Running::reset_fabric_peak_live_nodes()`。返回值是重置后的本机高水位。参见[分区与缩容测试](../src/fabric/handle/tests/quorum.rs)。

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

- 帧类型包括 `Tell`、`Ask`、`Reply`、`ReplyTooLarge`、`CancelAsk`、`AckBatch`、`Reject`、`Credit` 与 `Departing`。`Reject` 只编码 `Busy`、`Closed`、`NoRoute`、`TooLarge`。
- payload 上限 64KiB。metadata 上限 2KiB，仅 kind 13..=25 和 `KIND_PLUGIN_SESSION` 可带。
- `FLAG_HAS_TRACE` 仅用于 Tell 和 Ask。`CancelAsk` 禁带多余字段。
- **零拷贝分段与整帧校验**：出站 Tell/Ask/Reply 保持「定长头 + destination + metadata + `Bytes` payload」四段，多节点扇出 `O(1)` 共享 `Bytes`，writer 用栈上至多 `32 × 4 = 128` 个 `IoSlice` 推进；reader 完整校验整帧后才入队，半帧 EOF 或违例立即拆连。

### 3.2 Outbound credit 和调度

每条 session 的应用出站队列限 256 条，初始信用 256，字节预算 8MiB。余额不足返回 `Busy`。

- Tell 出队即归还信用。Ask 等 Reply 或 Reject 离开对端写队列后归还。
- 累计 32 条或经过 1ms 发一次 `Credit`。信用超过 256 时断开连接。

writer 满 32 帧或 64KiB 即加密写出。未满时，纯 Tell 批次让出一次调度以补齐，其他批次立即写出。合批严格按以下顺序取帧。

1. `CancelAsk`（独立 32 槽控制队列，不占应用信用，可抢占待写批次）
2. 到期的 `Credit` 控制帧
3. `AckBatch`（每帧最多合并 32 个消息 ID）
4. `Reply` 与 `Reject`（独立 256 槽应答通道，溢出判定对端越窗违例直接拆连）
5. `Tell` 与 `Ask` 应用帧

远端入站队列同样限制为 256 条和 8MiB。

| 入站边界条件 | 处置行为 | 指标 |
|---|---|---|
| 信用异常失同步导致 256 条满 | 淘汰队首最旧项归还租约与信用，零拷贝接纳新帧（被淘汰 Ask 回 `Busy`，Tell 丢弃） | `kxed_fabric_inbound_drop_total` |
| 8MiB 字节预算不足 | 准入前拒绝当帧（acked tell 与 ask 回 `Busy`，普通 tell 丢弃），不淘汰旧帧 | 无 |
| 对端先发 `Departing` 再关连接 | 按序同步路由队列内剩余 Tell（至多 256 条） | 无 |
| 其余原因关闭连接 | 丢弃未路由 Tell 与未获执行额度的排队 Ask | `kxed_fabric_inbound_drop_total{reason="session_closed"}` |

### 3.3 Ask 和 AckBatch

- **分片等待表与时间轮**：全进程 `AskTable` 与 `AckTable` 各 1024 槽（单对端限 256 槽、16 锁分片；`AckTable` 按 `(peer, id)` 索引支持多播），共享 10ms 最小堆时间轮（落在 `[deadline, deadline + 10ms)` 内的应答仍算成功）；丢弃 `PendingAsk` 立即清槽并补发 `CancelAsk`。
- 每条 session 有 24 个业务 Ask 执行额度，分四条 FIFO 队列等待。`KIND_TASK_EXECUTE`、`KIND_RESIDENT_CALL`、其他 Task Ask、其他业务 Ask 各限 16 条，单类占满后还剩 8 个执行槽位。
- `KIND_RESIDENT_RELEASE` 每条 session 独享 4 个控制额度。任一阶段取消时，原子取消位与 RAII 守卫确保信用和租约只释放一次。单连接应答缓冲上限约 16.5MiB。
- **入队确认 `AckBatch`**：仅在接收侧准入入队后生成（Presence 控制帧在准入内直接合并状态），用 32 项定长栈数组批量唤醒 waiter；对端回 `Busy` 映射为 `AckError::PeerBusy`，与本机拒发 `AckError::Busy` 严格区分。
