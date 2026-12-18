# Presence 连接路由与推送

`ctx.push(uid, event).await` 发给用户，`ctx.broadcast(topic, event).await` 发给房间。Presence 维护实时连接，不保存离线消息。[在线查询](PRESENCE-GUIDE.md#在线查询)读取本机副本，跨节点变更有延迟。

`push` 返回 `Ok(true)` 表示发送队列已接纳。遇到 `Unconfirmed` 时帧可能已送达，先做业务去重再重发。见[完整结果表](#单播-push-与收敛期扇出)。

```mermaid
flowchart TD
    bind["连接调用 bind(uid) / join(topic)"] --> local["写入本机 ConnMap 与 TopicState"]
    local --> sync["增量广播 Put / Evict，5s 快照兜底"]
    sync --> table["各进程 Presence 表副本（每 uid 单一 canonical owner，LWW）"]
    table --> query["在线查询：is_online / online_count 读本机副本"]
    table --> push["ctx.push(uid, event)：已知 owner 单跳直投，未知时收敛期扇出"]
    local --> bcast["ctx.broadcast(topic, event)：本机连接扇出 + 发往全部活远端进程"]
```

## 1. Presence、push 和 broadcast

### 容量边界与本机连接表

`Uid` 是不透明字节串。限制长度是为了让单条 Put、Evict 或快照项都能装入一个 Fabric 帧。

| 限制对象 | 上限 | 超限行为 |
| --- | --- | --- |
| 单个 `Uid` | 65408 字节 | `bind` 在修改路由表前返回 `Reject::TooLarge` |
| 每个 Runtime 的 canonical Presence 表 | 262144 条路由，uid 原始字节总计 64 MiB | 返回 `Busy`，递增 `kxed_presence_admission_reject_total` |

新路由一次取得两份 RAII 配额，直到 Evict 或节点清理才释放。同 uid 的 LWW 更新复用副本，不重复计费。当前字节用量见 `kxed_presence_uid_bytes`。

- 同一 uid 可在本进程绑定多条 WebSocket、TCP 或 UDP 通道。`ConnMap` 用写时复制的 `Arc<[ConnEntry]>` 保存列表。投递时以 O(1) 克隆快照，在分片锁外入队。
- [连接关闭期间](../../../docs/reference/SPEC.md#52-websocket)，路由保留到最终 `unbind`。全部连接都在收尾时才返回 `Closed`。
- **平滑重绑与广播自愈**：重绑新 uid 时先接纳新路由再移除旧路由（失败时旧 uid 仍可收消息，同 uid 重复 `bind` 为空操作）。`bind` / `unbind` 返回成功仅代表本机状态已提交；增量广播若漏投个别对端，写限频 warn 并在下一轮 reconcile tick 向漏投对端补发权威快照（全员未入队时抬高 recovery revision 重发）。

### 跨节点 LWW 与单登录抢占

跨进程 Presence 表对每个 uid 只保留一个 canonical owner 进程，再由该进程向本机匹配的连接或 UDP 映射扇出：

```mermaid
flowchart LR
    uid --> owner["canonical owner process 与 latest sequence"]
    owner --> targets["该进程内全部匹配的本地连接或 UDP mapping"]
```

`seq` 是[混合逻辑时钟](../../../docs/concepts/DESIGN.md#92-single-owner-lww-presence)。新节点观察到旧路由后即可递增抢占，无须严格同步各机时钟。

增量帧 `Put` 和 `Evict` 都带有 `uid`、`node`、`generation` 与 `seq`。接收端先校验来源、进程代和序号。已下线的进程代或同一代中已处理的旧序号都不会覆盖当前路由。

- `Put` 按最后写入生效（LWW）。`seq` 较大者胜出，相同时取较小的 `NodeId`。
- `Evict` 仅在 `node` 仍持有该用户路由且 `seq` 不小于路由当前值时生效。旧节点迟到的驱逐消息不会删除新节点的路由。
- **异常时钟与坏帧拦截**：防止单个时钟前跳节点污染全局序号，接收端与本机 reconcile 按下表自愈：

| 异常情形 | 框架处置行为 | 观测指标 |
|---|---|---|
| 远端帧的 `sequence` 或 `revision` 领先本机墙钟超过 24 小时 | 吸收前直接以 `NoRoute` 拒绝该帧 | `kxed_presence_sequence_ahead_reject_total` |
| 远端 Put、Evict 或 Sync 帧解码失败（截断、尾随字节、超长 uid） | 以 `NoRoute` 拒绝该帧 | `kxed_presence_peer_decode_reject_total{operation}`（`put` / `evict` / `sync`） |
| 本机墙钟曾前跳超 24 小时后拨回，导致本机序号超前自身墙钟上限 | 下一轮 reconcile 将本机时钟与本机路由重编号至当前墙钟，清零退避并重拉快照 | `kxed_presence_clock_rebase_total` |

| `presence.single_connection` | 同一 uid 在新节点绑定后 |
| --- | --- |
| `false`（默认） | 更换 canonical owner，保留旧连接。新节点上的连接全部下线后，旧节点在下一个 250ms reconcile 周期为存活连接重发路由 |
| `true` | 新 `bind` 立即关闭其余连接。被替换的 WebSocket 收到 4002 `session_replaced`（`CloseReason::Replaced`） |

开启单登录时，全体节点必须配置一致。只调用代码 API 而未设配置键会写 warn。客户端收到 4002 应提示账号已在其他位置登录，停止自动重连，避免相互顶替。

### 单播 push 与收敛期扇出

`AppCtxPush::push(uid, event)` 可在 `AppCtx`、`Ws`、`Tcp`、`Udp`、`ResidentCtx`、`TaskCtx`、`MapCtx` 与 `ReduceCtx` 上直接调用，返回 `Result<bool, PushError>`。用户离线是常态，固定返回 `Ok(false)` 而不报错：

| 返回结局 | 含义 | 调用方处理方式 |
|---|---|---|
| `Ok(true)` | 已知路由时只确认本机投递或发往远端的队列接纳。未知路由时至少一个候选确认接纳 | 不要仅凭返回值把客户端标为已读 |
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

- **每秒 4 次限频与否定缓存**：N>1 下同一未知 uid 每 1 秒至多扇出 4 次（N=1 不限频，直接回 `Ok(false)`）。若一次扇出全部候选均确认 `NoRoute`，该 uid 记入容量 4096 的否定缓存表；限频窗口内后续推送命中缓存直接返回 `Ok(false)`，未命中返回 `Rejected(Busy)`，收到新 Put 或快照时自动清除。
- **底层指标与直调差异**：非 owner 节点的拒收计入 `kxed_connection_push_reject_total`；直接调用底层 `FabricHandle::push_user` 时返回 `UserPushError`，离线保持 `Rejected(NoRoute)`（见 [Fabric 传输](FABRIC-TRANSPORT.md)）。

### 权威快照同步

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

- 快照传输期间继续接收 Put 和 Evict。`Entry` 按 LWW 合并，新 Evict 可拦截同轮旧 `Entry`。`End` 只清理序号不大于快照 revision 的陈旧项。
- `End` 与 `Empty` 在回复 Ack 前只标记待清扫项。后台 reconcile 每批清扫 256 条，避免阻塞 Session 读取。
- 增量漏投的对端数计入 `kxed_presence_delivery_miss_total`。warn 每 10 秒最多一条。

### Topic 订阅与 broadcast

房间广播在各进程内按本地连接表投递。`join(topic)` 仅写本机内存，重复调用幂等。订阅关系不跨节点同步。查询时区分[本地连接数、已绑定用户与已登记成员](PRESENCE-GUIDE.md)。

| 范围 | 上限 | 超限行为 |
| --- | --- | --- |
| 单连接 | 256 个 topic | 429 `topic_limit_exceeded` |
| 单 Runtime 的订阅关系 | `16 × server.connections.max`，默认 65536 条 | 返回 `Busy` |
| 单 Runtime 的 canonical key | 总计 16 MiB，用量见 `kxed_topic_key_bytes` | 返回 `Busy`，计 `kxed_topic_admission_reject_total{scope="key_bytes"}` |

连接表使用写时复制的 `Arc<HashMap<...>>`。广播时以 O(1) 克隆，已关闭连接留到清理阶段剔除。

`broadcast(topic, event)` 可用 `.except(ws.connection_id())` 排除发送者。`.await` 时投递本机连接，并向全部存活远端发 `KIND_BROADCAST_EVENT`。返回类型为 `Result<(), BroadcastError>`。

| 投递结果 | 返回值 |
| --- | --- |
| 无订阅且无远端 | `Ok` |
| 全部目标拒收 | `Rejected(reject)` |
| 至少一个目标接纳 | `Ok`。部分失败计 `kxed_topic_partial_busy_total`，每 10 秒最多写一条 warn |

`Ok` 只确认本机队列或源发送队列接纳。远端拒收计 `kxed_connection_push_reject_total` 或 `kxed_topic_partial_busy_total`。

- JSON 编码失败在投递前返回 `Encode`。
- 单条 WebSocket JSON 超过 65536 字节时，跳过该连接并返回 `TooLarge`。记录 `kxed_connection_wire_drop_total` 或 `kxed_topic_wire_drop_total`。
- `push` 与 `broadcast` 都不保序，无 fence 和重传。需要严格保序或去重时，在载荷中携带单调序号。业务状态以存储为准，断线后可按[订阅恢复流程](../../../docs/reference/WEBSOCKET.md#订阅中断后如何恢复)补齐缺失更新。
- 服务端可用 `ctx.subscribe_topic(topic)?` 接收广播。缓冲满后需按[落后重订规则](../../../docs/reference/WEBSOCKET.md#服务端订阅-topic)恢复。运维命令进程没有投递服务，推送、广播和服务端订阅均返回关闭错误。

### 主动断连与房间成员跟踪

主动断连按目标连接执行。房间成员变更另行同步。

`ctx.disconnect_user(uid, CloseReason)` 先关闭本机连接，再广播 `SyncFrame::Disconnect { uid, code }`。成功值为本机关闭条数。参见[凭据撤销](../../plugins/docs/AUTH.md#撤销与活动)。

| 关闭原因 | 客户端收到的码 |
| --- | --- |
| `Unauthorized` | 4001 `unauthorized` |
| `Replaced`，包括 `presence.single_connection = true` 时抢占旧连接 | 4002 `session_replaced` |
| `PolicyViolation` | 1008 `policy_violation` |

远端未全部入队返回 `Rejected(Busy)`。服务已关或在命令进程中调用返回 `Rejected(Closed)`，非法 guard 返回 `InvalidGuard`。

`join_with` 登记的成员按实例序号增量广播。本机副本支持 O(1) 查询 `has_topic_presence(topic)` 和 `topic_presence_count(topic)`。

- **缺号或每秒摘要不一致**。接收端拉取整表快照，约 1 秒至数秒内收敛。
- **节点崩溃或移出成员视图**。其余节点在下一个 250ms reconcile 周期清理其成员并触发离开事件。
- **监听变更**。每次变更在每个 topic 合成一帧 `presence_diff`，先 `leaves` 后 `joins`，串行送交 `TopicPresenceListener`。积压超过 16384 条时丢弃增量，通过 `presence_resync` 全量同步。

默认不注册监听器。宿主安装 `TopicPresenceListener` 后，回调只做非阻塞入队。收到 `presence_resync` 时重读[成员快照](../../../docs/reference/WEBSOCKET.md#presence-成员表)，后续增量可能与快照重叠，按 uid 合并。参见[节点退出后的成员清理测试](../../kxed/tests/integration/presence_crash/)。
