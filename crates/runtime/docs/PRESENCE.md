# Presence

Presence 是连接位置索引：记录每个在线用户的连接落在哪个进程，供单播 `ctx.push`、房间广播 `ctx.broadcast` 与在线查询使用。本文定义其公开合同；日常查询与推送写法见 [Presence README](../README.md)。

```mermaid
flowchart TD
    bind["连接调用 bind(uid) / join(topic)"] --> local["写入本机 ConnMap 与 TopicState"]
    local --> sync["增量广播 PresencePut / PresenceEvict，5s 快照兜底"]
    sync --> table["各进程 Presence 表副本（每 uid 单一 canonical owner，LWW）"]
    table --> query["在线查询：is_online / online_count 读本机副本"]
    table --> push["ctx.push(uid, event)：已知 owner 单跳直投，未知时收敛期扇出"]
    local --> bcast["ctx.broadcast(topic, event)：本机连接扇出 + 发往全部活远端进程"]
```

> [!NOTE]
> Presence 只维护实时连接路由，不是用户资料库、鉴权系统或离线消息箱。在线查询（`is_online`、`online_count`）读取本进程副本，一致性窗口见 [Presence README 的在线查询](PRESENCE-GUIDE.md#在线查询)。

## 1. Presence、push 和 broadcast

### 容量边界与本机连接表

`Uid` 长度、全局路由表预算与本机多连接维护规则如下：

- **`Uid` 与全局表预算**：`Uid` 为不透明字节串，上限 65408 字节（超限 `bind` 在改表前直接返回 `Reject::TooLarge`，确保单条 Put、Evict 与快照项都能装进单个 Fabric 帧）。每个 Runtime 的 canonical Presence 表受 **262144 条路由**与 **64 MiB uid 原始字节**双重约束；新路由一次性取得两份 RAII 配额并持有到 Evict 或节点清理（同名 uid 的 LWW 更新共用副本不重复计费），配额不足返回 `Busy` 并递增 `kxed_presence_admission_reject_total`，当前字节用量见 `kxed_presence_uid_bytes`。
- **本机无锁快照投递**：同一 uid 可在本进程同时绑定多条 WebSocket、TCP 或 UDP 通道，本机 `ConnMap` 用写时复制 `Arc<[ConnEntry]>` 保存列表。热路径投递只做 O(1) 快照克隆并在分片锁外入队；连接处于关闭收尾窗口时投递不提前摘表，全部连接都在收尾才返回 `Closed`，路由保留到最终 `unbind`（见 [SPEC 第 5.2 节](../../../docs/SPEC.md#52-websocket)）。
- **平滑重绑与广播自愈**：重绑新 uid 时先接纳新路由再移除旧路由（失败时旧 uid 仍可收消息，同 uid 重复 `bind` 为空操作）。`bind` / `unbind` 返回成功仅代表本机状态已提交；增量广播若漏投个别对端，写限频 warn 并在下一轮 reconcile tick 向漏投对端补发权威快照（全员未入队时抬高 recovery revision 重发）。

### 跨节点 LWW 与单登录抢占

跨进程 Presence 表对每个 uid 只保留一个 canonical owner 进程，再由该进程向本机匹配的连接或 UDP 映射扇出：

```mermaid
flowchart LR
    uid --> owner["canonical owner process 与 latest sequence"]
    owner --> targets["该进程内全部匹配的本地连接或 UDP mapping"]
```

多节点并发绑定、时钟异常防护与单登录策略如下：

- **混合逻辑时钟 LWW**：`PresencePut { uid, node, seq }` 按全局最后写入获胜（`seq` 更大者覆盖，相等时较小 `NodeId` 获胜）。`PresenceEvict` 仅在 `node` 等于当前 canonical owner 且 `seq` 不小于当前值时生效，迟到的旧 Evict 与旧节点死亡清理都不会误删新 owner。`seq` 为混合逻辑时钟，新节点观测到旧路由即可递增抢占，不依赖跨机时钟严格同步（位布局见 [DESIGN 第 9.2 节](../../../docs/DESIGN.md#92-single-owner-lww-presence)）。
- **异常时钟与坏帧拦截**：防止单个时钟前跳节点污染全局序号，接收端与本机 reconcile 按下表自愈：

| 异常情形 | 框架处置行为 | 观测指标 |
|---|---|---|
| 远端帧的 `sequence` 或 `revision` 领先本机墙钟超过 24 小时 | 吸收前直接以 `NoRoute` 拒绝该帧 | `kxed_presence_sequence_ahead_reject_total` |
| 远端 Put、Evict 或 Sync 帧解码失败（截断、尾随字节、超长 uid） | 以 `NoRoute` 拒绝该帧 | `kxed_presence_peer_decode_reject_total{operation}`（`put` / `evict` / `sync`） |
| 本机墙钟曾前跳超 24 小时后拨回，导致本机序号超前自身墙钟上限 | 下一轮 reconcile 将本机时钟与本机路由重编号至当前墙钟，清零退避并重拉快照 | `kxed_presence_clock_rebase_total` |

- **单登录策略 `presence.single_connection`**：默认 `false`，新节点抢占只改写 canonical owner 而不踢旧连接；抢占者全部下线后，旧节点在下一个 250ms reconcile 周期自动为存活连接重发路由。设为 `true`（须全集群一致，仅调代码 API 未配键会写 warn）时，同一 uid 新 `bind` 立即关闭其余连接，被顶掉的 WebSocket 收到 4002 `session_replaced`（`CloseReason::Replaced`，客户端收到该码应提示被顶号且不自动重连，否则会互顶）。

### 单播 push 与收敛期扇出

`AppCtxPush::push(uid, event)` 可在 `AppCtx`、`Ws`、`Tcp`、`Udp`、`ResidentCtx`、`TaskCtx`、`MapCtx` 与 `ReduceCtx` 上直接调用，返回 `Result<bool, PushError>`。用户离线是常态，固定返回 `Ok(false)` 而不报错：

| 返回结局 | 含义 | 调用方处理方式 |
|---|---|---|
| `Ok(true)` | 本机或某个候选 owner 的有界发送队列已接纳该帧 | 已接纳，不要重发 |
| `Ok(false)` | 该 uid 当前无在线连接（全部候选确认无此路由，或单实例无本地连接） | 普通通知直接忽略；要求对方在线的接口按需返回 404 |
| `PushError::Rejected(Reject)` | 确定未送达：`Busy` 为容量满、断连或无可用候选；`TooLarge` / `Encode` 为载荷问题；`Closed` 为本机投递面已关 | `Busy` 可退避重发，其余按 `Reject` 分类处理 |
| `PushError::Unconfirmed` | 收敛期等待候选确认超时或断连，帧可能已送达（504 `push_unconfirmed`，`Indeterminate`） | 不可无幂等原样重发，否则用户可能收到重复消息 |
| `PushError::InvalidGuard` | uid 含 `:` 且前缀违反 guard 命名规则（如大写 `"Admin:1"`），未发任何帧（500 `push_invalid_guard`，`Settled`；`disconnect_user` 同错，`is_online` 回离线并写 warn） | 修正 guard 名；裸 uid 切勿写成「大写或保留词加 `:`」 |

`push` 根据本机路由表是否命中该 uid 自动走两条路径：

1. **已知路由（单跳直投）**：只向记录的 canonical owner 投递一次（本机走连接钩子，远端发单帧不等 Ack），绝不打扰其他节点。`NoRoute` 转为 `Ok(false)`，`Busy` / 断连 / `PeerDead` 归为 `Rejected(Busy)`。
2. **未知路由（收敛期有界扇出）**：刚 `bind` 但增量 Put 尚未到达本机时，同时试探本机并向至多 31 个远端候选发送带 Ack 的探测帧（上限等待 1 秒，在途 Ack 额度 16 帧）：

| 收敛期探测结果 | `push` 返回值 |
|---|---|
| 任一候选接纳 | `Ok(true)` |
| 全部候选回 `NoRoute`（或单实例无远端候选） | `Ok(false)` |
| 无成功候选，且存在 `Busy`、`Closed`、`PeerDead` 或在途 Ack 额度已满 | `Rejected(Busy)` |
| 无成功候选，且发生等待超时或中途断连 | `Unconfirmed` |

收敛期扇出受窗口限频与否定缓存保护：

- **每秒 4 次限频与否定缓存**：N>1 下同一未知 uid 每 1 秒至多扇出 4 次（N=1 不限频，直接回 `Ok(false)`）。若一次扇出全部候选均确认 `NoRoute`，该 uid 记入容量 4096 的否定缓存表；限频窗口内后续推送命中缓存直接返回 `Ok(false)`，未命中返回 `Rejected(Busy)`，收到新 Put 或快照时自动清除。
- **底层指标与直调差异**：非 owner 节点的拒收计入 `kxed_connection_push_reject_total`；直接调用底层 `FabricHandle::push_user` 时返回 `UserPushError`，离线保持 `Rejected(NoRoute)`（见 [Fabric 传输](FABRIC-TRANSPORT.md)）。

### 权威快照同步

增量广播之外，节点依靠周期性与事件触发的权威快照兜底最终一致：

- **触发与防伪校验**：发现新节点、新 generation、增量漏投或每满 5 秒周期时发送权威快照；接收端严格核对帧内声明的 `node`、`generation` 与当前 Fabric Session 对端身份一致，防止越权代报。
- **单节点路由上限 `presence.max_owner_routes`**：默认 `8192`（对应默认 4096 条 WS/TCP 连接加 4096 条 UDP 绑定，不随连接上限自动缩放，全集群须配相同值）。本机持有路由达上限时新 uid 的 `bind` 返回 `Busy`（已有 uid 重绑不限），超限快照在接收端返回 `TooLarge`。
- **分帧边界与退避**：快照由 `Begin`、`Entry`、`End`（空表为 `Empty`）组成，按对端独立退避：

| 快照阶段与结果 | 框架处置行为 |
|---|---|
| 中途 `Entry` 容量不足 | 标记本轮快照无效 |
| 完整吸收全部路由 | `End` 回复 mailbox Ack |
| 未完整吸收 | `End` 返回 `NoRoute`，发送方下一轮 reconcile 整份重发 |
| 同一对端连续快照失败 | 首次失败下一轮立即重发，后续按 250ms、750ms、1.75s、3.75s 指数退避，5 秒封顶 |
| 快照成功、对端换代或本机时钟重编号 | 退避立即清零 |

- **并发合并与异步清扫**：快照传输期间到达的实时 Put / Evict 不作废本轮快照（`Entry` 按 LWW 合并，新 Evict 挡住同轮旧 `Entry`，`End` 只清理序号不大于快照 revision 的陈旧项）。`End` 与 `Empty` 回复 Ack 前只打待清扫标记，由后台 reconcile 任务每批 256 条异步清扫，不阻塞 Session 读取协程；增量漏投对端数计入 `kxed_presence_delivery_miss_total` 并每 10 秒限频写 warn。

### Topic 订阅与 broadcast

房间广播按各进程本地连接表扇出，不跨节点同步订阅关系：

- **本机订阅配额**：`join(topic)` 仅写本机内存。单连接至多 256 个 topic（超限回 429 `topic_limit_exceeded`），单 Runtime 至多 `16 × server.connections.max`（默认 65536）条订阅关系、canonical key 总计至多 16 MiB（当前用量 `kxed_topic_key_bytes`，超限计 `kxed_topic_admission_reject_total{scope="key_bytes"}`）；重复 `join` 幂等，满额回 `Busy`。连接表用写时复制 `Arc<HashMap<...>>`，广播 O(1) 克隆，遇已关闭连接在清理步惰性剔除。
- **`broadcast(topic, event)` 返回规则**：可用 `.except(ws.connection_id())` 排除发送者，`.await` 时扇出本机连接并向全部活远端发 `KIND_BROADCAST_EVENT`，返回 `Result<(), BroadcastError>`。无订阅且无远端返回 `Ok`；全部目标被拒返回 `Rejected(reject)`；任一目标接纳即返回 `Ok`（部分失败计 `kxed_topic_partial_busy_total` 并 10 秒限频写 warn）。
- **混合连接帧长与无序边界**：返回 `Ok` 仅表示源发送队列与本机连接队列已接纳（远端拒收计 `kxed_connection_push_reject_total` 或 `kxed_topic_partial_busy_total`）。JSON 编码失败在投递前返回 `Encode`；单条 WebSocket JSON 超过 65536 字节仅跳过该连接（计 `kxed_connection_wire_drop_total` 或 `kxed_topic_wire_drop_total`）并返回 `TooLarge`。`push` 与 `broadcast` 均不保序、无 fence、无重传，需要严格保序去重的业务在载荷内携带单调序号。

### 主动断连与房间成员跟踪

强制踢下线与房间在线成员列表维护规则如下：

- **全集群主动断连 `ctx.disconnect_user(uid, CloseReason)`**：同步关闭本机连接并向全集群广播 `SyncFrame::Disconnect { uid, code }`（`Unauthorized` 对应 4001 `unauthorized`，`Replaced` 对应 4002 `session_replaced`，`PolicyViolation` 对应 1008 `policy_violation`；`presence.single_connection = true` 抢占旧连接时统一发送 `CloseReason::Replaced`），返回本机关闭条数 `Result<usize, PushError>`。远端未全部入队返回 `Rejected(Busy)`，服务关闭或命令进程返回 `Rejected(Closed)`，非法 guard 返回 `InvalidGuard`（全端凭据撤销联动见 [AUTH 撤销与活动](../../plugins/docs/AUTH.md#撤销与活动)）。
- **房间成员同步与故障摘除**：`join_with` 登记的房间成员按每实例序号增量广播，接收端发现缺号或每秒摘要不一致时拉取整表快照（1 秒至数秒内收敛）；节点崩溃或移出成员视图后，其余节点在下一个 250ms reconcile 周期清理其成员并触发离开事件。本机副本同时提供 O(1) 的 `has_topic_presence(topic)` 与 `topic_presence_count(topic)` 轻量查询。
- **成员变更通知 `presence_diff`**：单次变更在每个 topic 合成一帧 `presence_diff`（先 `leaves` 后 `joins`）串行送交 `TopicPresenceListener`，积压超 16384 条时丢弃增量并经 `presence_resync` 全量重同步；默认组装不注册 listener，业务直接通过 `ctx.topic_presence` 查询成员快照（见 [WebSocket 参考的 presence 成员表](../../../docs/WEBSOCKET.md#presence-成员表)）。
