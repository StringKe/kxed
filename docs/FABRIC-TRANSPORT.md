# Fabric 传输选择
传输验证位于 [benchmark](../benchmark/README.md)，直接链接产品实现。负载、阈值和判定方法见 [性能与容量验收](BENCH.md)，实际运行结果见 [验收记录](verification/README.md)。记录必须绑定 revision、环境、命令和原始输出，不能从历史 PASS 推断当前工作树。
## 产品定位

Fabric 是 kxed runtime 的底层 substrate，不是 Plugin、业务 API 或可单独部署的产品。`FabricKernel` 在 facade 私有默认 assembly 进入 Plugin build 前启动，为 Presence、Event、Task、Resident、Mailbox 和 Transport 提供本机投递、成员、session、放置视图与背压；全部 Plugin 停止后，Fabric 才用独立 deadline 最后关闭。

N=1 与 N>1 使用同一套 App 和 handler。N=1 的本机投递直接走 mailbox，不进入 socket；增加相同 binary 后，只有下文列出的 wire kind 需要通过私网 session 到达其他执行面。业务代码不选择 node、不操作成员、不调用 `tell` 或 `ask`。

Fabric 拥有成员、传输、放置视图和背压，Task 拥有持久任务语义，Resident 拥有实体状态与执行顺序。传输层的任何改动都要保留本机短路、有界内存、取消、deadline、session 换代与退出回收，保留接纳与执行结果两种证据的区别和 `Interrupted` 的结果未知语义；Task 的持久接纳、租约、fencing 与至少一次执行不由 Fabric 的 Ack 代替。候选改动与验证矩阵见 [Fabric 重构评估](FABRIC-REVIEW.md)。

## 传输结论

kxed 的 Fabric 复用通用基础库，自持有业务语义和协议。产品实现位于 `crates/fabric`：

- 本机路径使用有界 mailbox 和 oneshot，不进入 codec、socket 或 serde。
- 节点间数据面使用 TCP length-prefix，一对活节点一条多路 session，整条连接经 Noise 握手后走加密 record 层，见下文「安全与可观测性」。连接先交换 5 字节明文 preamble（`KXEN` 加 Hello version），再做 Noise 握手；之后的 Hello 只携带 capability mask、`NodeId`、generation、Task admission gates 与 wire 形状表。Hello 之后双方各回 1 字节接纳确认：发起方先答，响应方收到后才答。握手各情形如下：

  | 条件 | 行为 | 指标或日志 |
  |---|---|---|
  | 接纳确认与安装 session 用同一组条件：对端在自己当前的成员视图里且 generation 与 capability 一致、本机尚未开始停机、本机没有同一对端未关闭的同代或更新代 session、session 数未到上限；任一条不成立 | 回拒绝并断开，双方都不安装 session，发起方的 dial 按失败计入 | `kxed_fabric_dial_failure_total`；日志只到 debug |
  | 对同一对端（按 NodeId、generation 与 capability）连续 dial 失败，原因是连接失败、密钥不一致或版本不同 | 逐 peer 指数退避：首次失败仍在下一个 mesh tick 重拨，之后间隔从 200ms 翻倍，封顶 5 秒；session 装上、对端换代或 capability 变化时清零 | 每次失败照常计数 |
  | dial 因接纳被拒失败（任一侧的成员视图还没有对端） | 用独立错误类型识别，重拨间隔封顶一个 mesh tick（100ms），不按连续失败翻倍；gossip 收敛后下一次重拨即可装上 session | 每次失败照常计数 |
  | 对端已宣告 Departing 的同一代 | 不再重拨，直到 membership 把它移出视图或它以新 generation 重新加入 | - |
  | 确认写出之后、安装之前（响应方一次写，发起方一次往返）本机才开始停机 | 安装仍会拒绝，对端只读到 EOF，这个窗口内发出的 ask 按 `Interrupted` 结算 | - |
  | preamble magic 不是 `KXEN` | 按 `InvalidData` 断开 | 计入握手失败 |
  | Hello version 不同 | 当前 Hello version 为 17（crate 根导出 `kxed_fabric::HELLO_VERSION`），版本不同的进程先在 gossip 层互相丢弃对方的 datagram，进不了成员视图，不会发起连接；仍然连到 cluster 端口的，读到明文 preamble 就校验版本，不进入 Noise 握手；版本不同 fail closed | 两侧都写 warn 并累加 `kxed_fabric_hello_version_mismatch_total`（gossip 丢弃与握手被拒都计入），握手出站一侧同时计入 `kxed_fabric_dial_failure_total` |
  | 版本不同与密钥不一致（不会随重拨自愈） | 日志按原因限频：出站侧按对端在首次失败和失败原因变化时写 warn，入站侧无可信对端身份，按原因全进程共用窗口 | 同一窗口内每 30 秒至多一条 warn，其余降为 debug 并计入下一条 warn 的 `suppressed`，计数照常累加 |

  跨越 Hello version 的升级是不兼容的 wire 变更，新旧 binary 之间建不成 session，滚动升级必须整批替换，Kubernetes 的做法见 [deploy/k8s](../deploy/k8s/README.md) 的滚动策略一节。
- Hello 走 record 层，在 28 字节定长部分（capabilities 3、node 16、generation 8、task gates 1）之后带 wire 形状表：u16 LE 条目数，加至多 `MAX_WIRE_SHAPES`（4096）条 `(u64 LE id, u64 LE shape)`，id 严格升序。形状表只做诊断，见下文「wire 形状表」。
- `tell` 由条数信用控制；无信用立即返回 `Busy`，不等待业务 handler。
- `ask` 使用 corr 槽、Reply 和 deadline，节点死亡只失败对应 peer 的未完成请求。deadline 由共享 10ms deadline wheel 驱动判定超时，是「不早于」而不是「不晚于」：落在 `[deadline, deadline+10ms)` 内到达的 Reply、Reject 与 AckBatch 仍按成功结算。`ask` 与 `tell_acked` 的零 deadline 立即 `Timeout`，`tell_acked` 把它与发送前的 `TooLarge`、`Closed` 一样按 `tell` 口径计数（零 deadline 计入 `kxed_fabric_tell_busy_total`），超过约 30 年的 deadline（含 `Duration::MAX`）截到 30 年，表示不设超时。
- control、Reply 和应用流量分队列调度。
  - writer 在追加完整帧后达到 32 帧或 64KiB 时写出：整批帧拷贝进一段连续缓冲，按 record 上限切开加密，一次 `write_all` 写出。未满的纯 Tell 批次让出调度后补充就绪帧，只有帧数增加才继续合批，没有新增就写出，次数受帧数上限约束；不使用合批定时器。Ask、Reply 和 control 直接写出。
  - 读取缓冲从 8KiB 按需增长，不随写入门槛预分配。
  - reader 解码出应用帧时，如果这条 session 没有已交给 consumer 而尚未处理完的帧，也没有暂停应用消费，就在 reader 里直接执行 Tell，或在两级 Ask 额度都能立即取得时直接交给执行器；其余情况帧进入 consumer 队列。直接分派省去一次队列投递与 consumer 唤醒，同一 session 的 Tell 顺序、Ask 排队顺序、信用、字节预算与执行额度都不变（`crates/fabric/src/session/dispatch.rs`）。
  - Ask 保留 application FIFO 和信用限制，Reply 保留独立队列的优先级。`CancelAsk` 以独立 control queue 抢占并立即 flush。Credit 自己在累计 32 条或 1ms 时发送。
  - 信用窗口 256 条分档使用：

    | 帧 | 可用信用 | 原因 |
    |---|---|---|
    | Event、广播、持久 Task 存储变更提示（扇出类），单连接 push 与 Event（`KIND_CONNECTION_PUSH`、`KIND_CONNECTION_EVENT`）、`KIND_PLUGIN_SESSION` 与 Resident notify，共 8 个 kind | 只能用地板以上的 224 条 | 扇出类，或由用户与会话流量直接驱动，可被洪泛 |
    | Ask 帧（Resident call、Resident release、业务 dispatch 等） | 最多 240 条 | 在途 ask 的信用要等对端 Reply 离开写队列才归还，对端 handler 挂起时会一直占到调用方 deadline |
    | 其余 tell（Presence 控制帧、除存储变更提示外的 Task 传输） | 可用到 255 条 | 最后一条留给放置探针 |

    洪泛类流量把窗口压满后，ask 仍有 16 条、控制面 tell 仍有 31 条信用；挂起的 ask 占满自己的份额后，控制面 tell 仍有 15 条信用。
  - 入站侧业务 ask 的 handler 额度是每 session 24 个，按类别分四条队列：`KIND_TASK_EXECUTE`、`KIND_RESIDENT_CALL`、其余 Task 传输 ask（含 result long poll）与其余业务 ask。每条队列按到达顺序先取本类别额度（每类至多 16 个），再取 session 共用的 24 个，因此一类 handler 全部挂起时最多占 16 个，其余类别仍有 8 个可用且不排在它后面；四类合计与全进程 1024 个 handler 额度不变。
  - 控制面 ask（目前只有 `KIND_RESIDENT_RELEASE`）不进这四条队列，直接取每 session 4 个独立额度与全进程额度，取不到回 `Busy`，额度已关闭回 `Closed`。
- `Departing` 是无 payload 的控制帧，优雅退出时在关闭 session 之前写出一次，接收方据此标记对端已离开。membership 没有 leave，判死要等 phi 走完；没有这一帧时对端在这段窗口里分不出 TCP 断线与对端主动退出，会把只对活对端有意义的清理帧重试到自己的期限用完。crash、`abort` 与 emergency stop 不发这一帧，那些路径仍然只能靠 membership 判死。收到这一帧的 session 把对端的 accepting 固定为假，之后 membership 更新里对端仍在 gossip 的 accepting 不再把它改回真，离开中的对端因此不会重新被选为新请求的目标。它是 wire 变更：不认识这个 frame type 的旧进程会把它判成 protocol error 并拆掉 session，因此与其他 Hello version 变更同一口径，集群整批替换，不支持混版本滚动。
- 单帧 payload 上限 64KiB，metadata 分段上限 2KiB；metadata 只允许附着在 Task 传输 kind 13 到 25 和 `KIND_PLUGIN_SESSION`（29）上，其他 kind 携带 metadata 会被拒绝。
- Tell 与 Ask 的 id 由发送方 handle 单调分配，不接受调用方给定的 envelope。Tell 的 corr 只作为 `KIND_BROADCAST_EVENT` 与 `KIND_CONNECTION_EVENT` 的 Event 编码 tag；`tell_tagged` 对其他 kind 的非零 tag 在发送前返回 `NoRoute`，因为对端解码时会把它当作协议错误并关闭 session。
- 成员面使用 chitchat 的 UDP transport，成员真相与 TCP session 状态分离。
- `AckBatch` 是显式 opt-in QoS（`tell_acked`），不改变默认 tell 的信用语义。acked tell 的那条信用由执行与 ack 共同持有：handler 执行完且 writer 把它的 id 取进写出批次后才归还，同一 session 上 AckBatch 因此总是先于归还这条信用的 Credit 帧写出。

### 依赖边界

普通应用只依赖 `kxed`，从 `kxed::prelude` 获得 handler、Task、Event、Resident 和 push/broadcast API；`kxed::prelude` 与 facade 根命名空间都不导出 `FabricHandle`、`NodeId`、`tell`、`ask`、membership 或 session。

`kxed-fabric` 作为独立 crate 只有一个合法的直接依赖方：替代 runtime 与底层集成，也就是不使用 facade 默认 assembly、自己组装 lifecycle 与 mailbox 的代码，以及 `benchmark/` 这类直接验证 substrate 的资产。普通业务不应依赖它：依赖后拿到的 `NodeId`、`tell`、`ask`、`live_nodes` 和 capability 查询不受 prelude 守门保护，业务会与进程身份、成员变化和 wire kind 编号耦合，`N=1` 与 `N>1` 行为一致的承诺也不再由框架保证。

## 哪些流量跨执行面

wire kind 定义在 `crates/fabric/src/types/mod.rs`，`0..=32` 为框架保留段（`KIND_RESERVED = 32`）。保留段之外只用一个 kind：全部 `#[dispatch]` 函数共用 `DISPATCH_KIND = KIND_RESERVED + 1`（33），帧头带 `name` 派生的 64 位键（`kxed_core::key_of`）区分函数；Task 远端执行走 `KIND_TASK_EXECUTE`，请求体带声明的 64 位键与完整名字（`RemoteExecuteRequest`）。N>1 时当前真实跨进程的集合如下：

| kind | 值 | 语义 | 生产者 -> 消费者 | 传输原语 |
|---|---|---|---|---|
| `KIND_PRESENCE_PUT` | 3 | Presence route 发布 | `kxed-presence` -> 每个活进程 | `tell`，`Dest::Topic` |
| `KIND_PRESENCE_EVICT` | 4 | Presence route 删除 | `kxed-presence` -> 每个活进程 | `tell`，`Dest::Topic` |
| `KIND_EVENT` | 5 | Event 投递 | `kxed-event` -> 每个活进程各一次 | `tell`，`Dest::Topic` |
| `KIND_CONNECTION_PUSH` | 7 | 单连接 push | `kxed-presence` -> canonical owner | `tell`，`Dest::User` |
| `KIND_PRESENCE_SYNC` | 8 | Presence 对账与退出同步 | `kxed-presence` -> 指定 peer | `tell` / `tell_acked`，`Dest::Node` |
| `KIND_BROADCAST_EVENT` | 9 | 带 Event 编码的 topic broadcast | facade -> 每个具备 `PUBLIC_CONNECTIONS` 的活进程 | `tell_tagged`，`Dest::Topic` |
| `KIND_CONNECTION_EVENT` | 10 | 带 Event 编码的单连接 push | facade -> canonical owner | `tell_tagged`，`Dest::User` |
| `KIND_TASK_EXECUTE` | 15 | Task 远端执行；持久执行还携带完整租约 | facade `FabricTaskAdapter` -> 匹配亲和键或负载选择的 executor | `ask`，`Dest::Node` |
| `KIND_TASK_SETTLE` | 16 | 持久 Task 存储变更提示，合并接纳标记与完成 TaskId | 纯接纳提示轮转给一个其他活进程，包含完成标识时发给全部其他活进程 | best-effort `tell`，`Dest::Node` |
| `KIND_TASK_CANCEL` | 17 | 显式内存 Task 取消 | facade `FabricTaskControlAdapter` -> 已确认的 owner | `ask`，`Dest::Node` |
| `KIND_TASK_STATUS` | 18 | 显式内存 Task 查找与状态查询 | facade `FabricTaskControlAdapter` -> 候选成员或已确认的 owner | `ask`，`Dest::Node` |
| `KIND_TASK_RESULT` | 19 | 显式内存 Task 结果等待 | facade `FabricTaskControlAdapter` -> 已确认的 owner | `ask`，`Dest::Node` |
| `KIND_TASK_CRON_ADMIT` | 21 | 显式内存 Cron 模板宣告与恢复探测 | facade `FabricCronPlacement` -> 每个具备 scheduling 资格的活进程 | `ask`，`Dest::Node` |
| `KIND_TASK_CRON_CANCEL` | 22 | 显式内存 Cron 取消传播 | facade `FabricCronPlacement` -> 每个具备 scheduling 资格的活进程 | `ask`，`Dest::Node` |
| `KIND_TASK_PROGRESS` | 24 | 转发执行的 attempt 把 `ctx.checkpoint` 的进度送回持有它的进程，应答是写入结论 | facade `FabricTaskControlAdapter` -> `KIND_TASK_EXECUTE` 的发帧进程 | `ask`，`Dest::Node`；不需要进程能力，drain 期间也接收 |
| `KIND_TASK_CRON_SEEN_HANDOFF` | 25 | 显式内存 Cron 的 Seen window 交接 | facade `FabricCronPlacement` -> HRW 新 owner | `ask`，`Dest::Node` |
| `KIND_RESIDENT_CALL` | 26 | Resident call | `kxed-resident` -> HRW owner | `ask`，`Dest::Node` |
| `KIND_RESIDENT_NOTIFY` | 27 | Resident notify，at-most-once | `kxed-resident` -> HRW owner | `tell_acked`，`Dest::Node` |
| `KIND_RESIDENT_RELEASE` | 28 | 接管前向前任索取 release 结论，应答带前任 fence 高水位 | `kxed-resident` -> 前任 owner | `ask`，`Dest::Node` |
| `KIND_PLUGIN_SESSION` | 29 | plugin 拥有的会话流量，当前的占用者是 Livecell page 跨进程消息代理、WebSocket 中继、上传票据与集群扇出 | host 注入的 mesh 实现 -> Pinned owner 或每个具备 `PUBLIC_CONNECTIONS` 的活进程 | `ask` / `tell_segmented`，`Dest::Node` |
| `KIND_PLACEMENT_VIEW` | 30 | 放置视图指纹的定向推送，供 `agreement_of` 判定新鲜度；payload 为指纹、发送方时钟戳与回显接收方时钟戳各 8 字节 | `kxed-fabric` mesh tick -> 每个成员 | `tell`，`Dest::Node`；在应用 mailbox 前被拦截吸收，drain 期间也回答 |
| `KIND_NODE_STAT` | 31 | `stat --cluster` 的运维快照：收到 management `GET /stat?cluster=1` 的节点向每个成员要进程内计数，应答是 JSON | facade management 端点 -> 每个存活成员 | `ask`，`Dest::Node`；不需要进程能力，drain 期间也回答 |
| `DISPATCH_KIND` | 33 | `#[dispatch]` 远端执行，帧头 64 位键区分函数 | facade -> 按 Task/dispatch 负载与发送方预占选择的 executor | `ask`，`Dest::Node` |

`Dest::Topic` 不感知订阅：Fabric 把帧投给每个通过能力校验的活进程，由接收进程在本地 fanout 时决定有没有订阅者。`tell` 与 `tell_acked` 对 topic 同一口径：逐个 peer 尝试，任一 peer 接纳（acked 时为 ack 成功）即返回 `Ok`，其余失败只计 `kxed_topic_partial_busy_total`；全部失败时返回按优先级聚合的原因（`Busy` 优先，其次 `TooLarge`、`Closed`、`PeerDead`、`NoRoute`），`Busy` 计入 `kxed_fabric_tell_busy_total{target="topic"}`，`Closed`、`PeerDead`、`NoRoute` 与 `TooLarge` 计入对应的 `kxed_fabric_tell_reject_total{reason}`，对端全部断连不会被报成背压；没有 peer 成功时，已交给传输层的 peer 的结局优先于发送前拒绝返回。多目标 `tell_acked`（topic 与 user fallback）聚合失败时，`Timeout` 与 `Interrupted` 这类 `may_have_executed()` 结局优先于背压和未送达结局，另一目标的 `Busy` 或 `Closed` 不会把可能已执行的投递报成可安全重发。

`Dest::User` 优先投给 Presence route 指向的 canonical owner；route 为空表示可能处于 bind -> Presence Put 的传播窗口，此时构造一次收敛扇出，先尝试本机 hook 再向全部候选发送，候选数受 32 节点上限约束。`tell`、`tell_acked` 与 `push_user` 共用同一套收敛规则：任一候选接纳即返回 `Ok`，全部失败才按 `Busy`、`TooLarge`、`Encode`、`Closed`、`PeerDead`、`NoRoute` 的优先级返回错误；非 owner 在 admission 回 `NoRoute`，所以全部候选都回 `NoRoute` 才是 `NoRoute`，有成员却没有可投递候选时是 `Busy`。成员离开会触发一次 `presence.evict_node`（清空该节点名下全部 canonical route），换代触发 `presence.evict_generation`（只清空旧 generation 写入的 route，新一代在驱逐前已写入的 route 保留），在 Presence 全量对账完成之前，受影响 uid 的推送会从 1 帧放大成 N-1 帧。从未登录或已离线的 uid 永远没有 route，这个放大是稳态而不是短窗口，所以 fallback 有两道上限；route 一旦传播到本机，推送直接走 canonical owner，不再经过它们：

| 条件 | 行为 | 指标 |
|---|---|---|
| route 为空，触发收敛扇出 | 先本机 hook，再向全部候选发送 | `kxed_fabric_user_convergence_fanout_total` |
| 同一 uid 在 1 秒窗口内已扇出 4 次（`FANOUT_BURST`） | 不再向 peer 发帧；该 uid 有否定确认记录时返回 `NoRoute`，没有时返回 `Busy`，窗口结束后恢复；没有任何成员（N=1）时不经过窗口，本机 hook 没接纳就直接返回 `NoRoute` | `kxed_fabric_user_convergence_suppression_total` |
| 一次 acked 扇出的候选非空且全部回 `NoRoute` | 按 uid 记下否定确认时间，表上限 4096 个 uid；本机 PresenceTable 收到该 uid 的 put 或快照合并时清除 | 无 |
| acked 版本同时在途的扇出已有 16 个（`ACKED_IN_FLIGHT`，每个占 N-1 个 ack 槽） | 立即返回 `Busy`（`push_user` 为 `Rejected(Busy)`）；这次不计入该 uid 的扇出窗口 | `kxed_fabric_user_convergence_acked_full_total` |
| 窗口跟踪表（4096 个 uid）已满且清不出过期项 | 对新 uid 放行不限流，宁可多扇出也不丢刚 bind 的用户的推送；清扫在全局锁内遍历全表，每 250ms 至多一次，间隔内的新 uid 直接放行 | 无 |

`FabricHandle::push_user(uid, kind, tag, payload)` 是 facade `push` 的传输入口，返回 `Result<(), UserPushError>`：

| 路径 | 结局 | `UserPushError` |
|---|---|---|
| 已知 owner | 只入队，不等 ack；`NoRoute`、`TooLarge` 原样返回，handle 已关闭为 `Closed`，其余（`Busy`、session 级关闭、`PeerDead`）归 `Busy` | `Rejected(Reject)` |
| 收敛扇出，任一候选接纳 | 成功 | `Ok(())` |
| 收敛扇出，全部 `NoRoute`，或单进程没有候选 | 确定不在线 | `Rejected(NoRoute)` |
| 收敛扇出，`TooLarge` | 帧超限 | `Rejected(TooLarge)` |
| 收敛扇出，有 `Busy`、`Overloaded`、`PeerDead`，或 session 级关闭，且没有成功 | 确定没送达 | `Rejected(Busy)`；handle 已关闭时 `Rejected(Closed)` |
| 收敛扇出，等 ack 1 秒超时或断连，且没有成功 | 帧可能已经送达 owner | `Unconfirmed` |

`Unconfirmed` 的调用方不能自动重发。facade 把它映射成 `PushError::Unconfirmed`，code `push_unconfirmed`。

HTTP、WebSocket、TCP 与 UDP 不在这个集合里：HTTP 不转发，WS/TCP 固定在接入进程且不热迁移，UDP 不跨进程。facade mailbox 对没有注册 route 的 kind 一律返回 `NoRoute`，不存在隐式转发。

`#[dispatch]` 的应答在 handler 返回 `AppErr` 时按 `(status u16, message String, code Option<String>, retry_after_secs Option<u32>, details Vec<(String, String)>, fields Vec<(String, String)>, failure Option<(FailureClass, bool)>)` 七元组编码，`failure` 是转换时记下的分类与 `may_have_executed`；反序列化拒绝非法 status、保留的 detail 键（`error`、`message`、`fields`）与 status 矛盾的 `failure`。这个形状与旧形状不兼容，滚动升级须整批替换。全部 dispatch 函数共用一个 kind（`DISPATCH_KIND = KIND_RESERVED + 1`），请求帧头带 8 字节 little-endian 的 64 位键区分函数。

### wire 形状表

宏为 `#[task]`、`#[event]`、`#[dispatch]`、`#[resident]` 声明计算的形状指纹由 facade 收集后放进 Hello 的形状表。业务载荷按字段名编码（见 [`SPEC.md` 第 7.10 节](SPEC.md#710-载荷编码与兼容)），形状不同的两端仍能互通，兼容由解码时的 serde 规则判定，所以形状表只做诊断，不参与选路与拒收：

| 条件 | 行为 | 指标 |
|---|---|---|
| 两端都声明某个 id 且形状不同 | 帧照常收发；建 session 时写一条 warn，列出至多 16 个不符 id | gauge `kxed_fabric_wire_shape_mismatch_peers` 是存在不符项的 session 数 |
| 只有一端声明了某个 id | 不受影响 | 无 |

id 分两段：`KIND_RESERVED < id <= u16::MAX` 是 Fabric kind（即 `#[dispatch]` 的 kind）；更大的 id 属于宿主命名空间，最高字节是 surface，其余 56 位是 `fnv1a64("{name}:1")`，用于 Task、Event、Resident。滚动发布期间这个 gauge 不为 0 是预期的，发布完成后仍不为 0 时核对各进程是否跑同一个 build。直接组装 Fabric 的 host 用 `FabricHandle::boot_gated_with_wire_shapes` 传入形状表，类型是 `kxed_fabric::WireShape { id, shape }`。

### wire golden

`crates/fabric/src/tests/wire_golden/mod.rs` 把明文 preamble、Noise 参数、Hello、全部 Frame（含带 trace 的 Tell 与 Ask）、放置探针 payload、gossip header、gossip kv 键名与值、kind/flag/dest 常量逐段钉成字节 golden，再把整组字节的 blake3 指纹钉在 `HELLO_VERSION` 上。任何一段 wire 变化都会让这个测试失败；改 wire 必须同时抬升 `HELLO_VERSION`，并在同目录 `pinned.rs` 的 `PINNED` 末尾追加新版本的指纹，已有项只追加不修改；当前版本的指纹以 `PINNED` 末项为准，gossip header 的版本字节同步为 `0x11`。框架信封与 Fabric 控制帧仍用 postcard，业务载荷是信封尾部的 CBOR 字节；框架内部 serde 类型不进 wire 形状表，下表六处 golden 把其中列出的类型的 postcard 字节钉在同一个 `HELLO_VERSION` 上，任何一处字节变化同样必须抬升版本并追加 `PINNED` 项：

| golden | 覆盖 |
|---|---|
| `capabilities/resident/tests/integration/wire_golden.rs` | `AppErr`（7 元组布局）、`Uid`、Resident 调用与释放帧及全部应答 |
| `capabilities/event/src/wire.rs` 的 `tests` | Event 跨进程信封（magic、name 与尾随 payload），并验证固定字节能解回原值 |
| `capabilities/presence/src/tests/wire_golden.rs` | Presence 的 Put、Evict 与 SyncFrame 的四个变体，topic 成员查询与应答，以及跨进程推送的 `ClientFrame` |
| `capabilities/presence/src/tests/tracking_wire.rs` | Presence 成员跟踪帧 `SyncFrame::Topic` 的七个变体：Track、Untrack、Digest、Request 与快照的 Begin、Entries、End |
| `crates/kxed/tests/integration/task_wire_golden.rs` | Task 远端执行请求（全字段与最小两种）、`TaskOrigin` 四种来源与 `RemoteExecuteReply` 全部变体 |
| `crates/kxed/tests/integration/dispatch_wire_golden.rs` | `#[dispatch]` 请求帧（8 字节小端键、identity、version、参数与操作者）与 `DispatchReply` 的 `Ok`、`BusinessErr` |

`kxed-task` 不依赖 `kxed-fabric`，crate 内部的帧类型又是 `pub(crate)`，下表五处 golden 在 crate 内钉字节，不读 `HELLO_VERSION`；字节变化同样必须抬升 `HELLO_VERSION`，测试失败信息写明这一步：

| golden | 覆盖 |
|---|---|
| `capabilities/task/src/durable/remote/golden.rs` | 带租约 fenced 帧的 kind 0 与帧版本前缀、请求本体与租约布局 |
| `capabilities/task/src/service/control/golden.rs` | Task 控制帧：`TaskControlRequest`，状态、结果、取消三种应答的全部变体，`TaskStatus` 全部取值 |
| `capabilities/task/src/cron/golden.rs` | Cron 准入（`CronAdmitRequest` 与 `CronAdmitReply`）、取消（`CronCancelRequest` 与 `CronCancelReply`）与 seen window 交接（`SeenHandoffRequest` 与 `SeenHandoffReply`） |
| `capabilities/task/src/durable/signals/golden.rs` | `KIND_TASK_SETTLE` 的结算唤醒帧（`Notification`）：只有接纳、接纳加结算、只有结算三种组合，以及缺尾部 lane 位图的帧被拒收 |
| `capabilities/task/src/context/progress.rs` 的 `golden` | `KIND_TASK_PROGRESS` 的进度回送请求（`ProgressRequest`）与写入结论（`ProgressReply`）的全部取值 |

Livecell 跨节点转发经 `LivecellMesh` SPI 收发自己的头与正文，版本号是 `kxed-plugin-livecell` 的 `LC_VERSION`，与 `HELLO_VERSION` 无关；字节变化必须抬升 `LC_VERSION`：

| golden | 覆盖 |
|---|---|
| `plugins/livecell/plugin/src/forward/wire/tests.rs` | `LcHeader` 的 Connect 与 Fetch 两种 op，`LcRelayBody` 的 Inline Topic、Inline All、Stream 与 Retire 四种形态 |

每处 golden 都把固定字节经生产解码路径解回原值。结算唤醒帧只携带唤醒提示，丢失或解不开时 `storage_poll_interval` 轮询照常发现工作与结果，不改变 Task 结局。durable Event 的投递记录与它的失败结果不是 Fabric 帧，而是存进 Task 存储、由新旧进程互相领取的 CBOR 载荷，字节钉在 `crates/kxed/src/assembly/durable_event/tests/golden.rs`，变化时按 [UPGRADING](UPGRADING.md) 先排空 durable 积压。

### trace context

帧的定长 header 是 42 字节：`flags u8`、`reserved u8`、`kind u16`、`id u128`、`corr u128`、`dest_ty u16`、`dest_len u16`、`metadata_len u16`。flags 的 bit 0-2 是帧类型，bit 3 是 `FLAG_WANT_ACK`，bit 4 是 `FLAG_HAS_TRACE`（值 16）。`FLAG_HAS_TRACE` 置位时，25 字节 trace（16 字节 trace id、8 字节 span id、1 字节 flags，`TRACE_LEN = 25`）紧跟定长 header，在 destination 之前，之后才是 metadata 与 payload。该 flag 只允许出现在 Tell 与 Ask 上，出现在其他类型上返回 `BadFlags`；trace 不足 25 字节返回 `Truncated`；`MAX_FRAME_REST` 相应多 25 字节。没有新增 kind，`KIND_RESERVED` 不变。

`FabricHandle::traced(trace)` 返回 `Traced`，它的 `tell`、`tell_tagged`、`tell_segmented`、`tell_topic_with`、`tell_acked`、`ask`、`ask_segmented` 与 `push_user` 语义与 `FabricHandle` 上的同名方法相同，只是帧上带 trace；接收端从 `Envelope::trace: Option<[u8; 25]>` 读出。Fabric 不解释这 25 字节，W3C 与 OTel 类型的转换在 facade 的 `otel` 构建里完成。

### 能力校验

`crates/fabric/src/handle/kind_policy.rs` 在发送侧与接收侧用同一套规则决定一个 kind 能否进入某个进程；不满足时发送侧返回 `Busy`，不会把帧投给对端。

| 要求 | kind |
|---|---|
| 对端必须具备 `TASK_EXECUTION` | 1、11、12、15、26、27、28 |
| 对端必须具备 `TASK_SCHEDULING` | 2、14、20、21、25 |
| 对端必须具备 `PUBLIC_CONNECTIONS` | 6、7、9、10、29 |
| 对端必须 `accepting` 且开启 `EXTERNAL_ROOT` gate | 13、20、21、25 |
| 对端必须开启 `INTERNAL_WORK` gate，不看 `accepting` | 14、15、16、28 |
| 忽略 `accepting` 与 gate，始终接受 | 13 到 25 中未列于上两行的 kind、29、放置探针 30（`KIND_PLACEMENT_VIEW`）、运维快照 31（`KIND_NODE_STAT`），以及 Presence 控制帧 3、4、8 |
| 只要求对端 `accepting` | 其余全部 kind，包括 26、27 与 `> 32` |

`KIND_RESIDENT_RELEASE` 挂在 `INTERNAL_WORK` 上，是为了让 drain 中的进程仍能回答接管方的 release 询问；`KIND_RESIDENT_CALL` 与 `KIND_RESIDENT_NOTIFY` 只看 `accepting`；`accepting` 在 plugin drain 全部结束时才关闭，已激活实体因此能服务到 Resident drain，新的冷激活由 Resident 自己的 `begin_drain` 拒绝。facade mailbox 的 route admission 在 Mailbox drain 时关闭，但对 26/27/28 放行，Mailbox drain 等待的在途入站也不含这三个 kind，它们由 Resident drain 排空。

`KIND_PRESENCE_PUT`、`KIND_PRESENCE_EVICT` 与 `KIND_PRESENCE_SYNC` 是集群状态同步而不是新工作，因此同时被 `kind_policy` 与 facade mailbox 的 `HandlerSlot` 豁免：admission 已关闭或 Mailbox 已 drain 的进程仍然接受并同步应用它们，多个进程同时退出时对端的最终 Empty snapshot 才能取得 Ack。

`KIND_PLACEMENT_VIEW` 同样在 drain 中照常回答，否则对端收不到本机视图指纹，会把本机移出 agreement 并让集群进入 degraded。`KIND_NODE_STAT` 只读进程内计数，facade mailbox 在 drain 时同样放行它，退出中的进程也能出现在 `stat --cluster` 里。

### 已保留、未启用

下列 kind 已在 `crates/fabric/src/types/mod.rs` 分配编号并进入 `kind_policy` 校验，产品代码没有生产者。保留接收 route 的例外在条目中注明，其余 kind 在 facade mailbox 中返回 `NoRoute`：

- `KIND_JOB_STEAL`（1）、`KIND_CRON_SEEN`（2）、`KIND_JOB_DELAY_SCHEDULE`（11）、`KIND_JOB_DELAY_CANCEL`（12）：早期 Job 与 Cron 协议保留位，`KIND_CRON_SEEN` 只在 `kxed-fabric` 自身的网络测试里作为样本 kind 使用。
- `KIND_BROADCAST`（6）：facade mailbox 为它注册了 topic fanout route，并在 `kxed_topic_partial_busy_total` 中计数，但产品代码没有生产者；`broadcast` API 一律走 `KIND_BROADCAST_EVENT`，这个 kind 只在 facade 测试里出现。
- Task 传输段保留 `ROOT_ADMIT`（13）、`CHILD_ADMIT`（14）、`TIMER_HANDOFF`（20）和 `CRON_LOOKUP`（23）；原保留的 24 现在是 `KIND_TASK_PROGRESS`。持久 Task 的接纳、状态、结果、取消、Cron 和图恢复使用共享存储；`SETTLE` 仅唤醒读取，丢失时由轮询恢复。显式内存执行没有 timer 或 coordinator 故障接管。
- 未使用的 0 是保留段内最后一个空闲值（codec 不拒绝 kind 0），30 与 31 已被 `KIND_PLACEMENT_VIEW` 与 `KIND_NODE_STAT` 占用；再增加 wire kind 只能复用某个已有 kind 的 op 判别式，或提升 `KIND_RESERVED`，后者是 wire 不兼容改动。

保留段不会被回收给用户声明，避免业务 kind 与框架协议冲突。移除某个生产者不改变 `KIND_RESERVED` 或已有编号。

Livecell page 状态保存在渲染它的进程内存中。`N>1` 或显式开启 `livecell.forward.enabled` 时，page token 前 16 hex 编码 `pinned_tag(NodeId, generation)`。接入节点按该 tag 用 `KIND_PLUGIN_SESSION` 向 owner 转发 HTTP 消息、双向中继 WebSocket 帧、申请上传票据和发送页面 `notify`。`push` 与 `broadcast` 使用 Relay 向活跃成员扇出，浏览器不需要 sticky session。

owner 不可达且 locality 判定为 Gone 时，接入节点返回 `Effect::Remount`，浏览器带着 store 快照与 DOM 脏值在新节点重挂，见 [Livecell 多进程合同](LIVECELL.md#8-多进程与部署)。tag 由 `crates/fabric/src/placement/mod.rs` 的 `pinned_tag` 计算；host adapter（`plugins/livecell/plugin/src/placement.rs`）用 `live_node_generations` 全部活成员生成 tag -> owner 表，按 `(NodeId, generation)` 精确匹配，不看 `resident_hosting` 或 Task 资格。成员加入不改变已有 page 的 owner，也不受 `fabric.placement.quorum` 约束。放置面 degraded 期间 page 继续可用，页面内的 Resident 调用仍受 quorum 约束并可能返回 `Unavailable`。

## 成员面与放置视图

每个进程通过 chitchat 发布以下 gossip KV，mesh loop 每 100ms 刷新一次；新发现或换代的 peer 立即被主动 gossip 一次，轮询 gossip 在启动前 3 秒每 100ms 一次、之后按 `fabric.detector.gossip_interval`（默认 `500ms`）一次，chitchat 自身的 gossip 间隔取同一个值：

| key | 编码 | 缺失或非法时 |
|---|---|---|
| `fabric_addr` | Fabric TCP advertise 地址 | 丢弃整条 peer |
| `capabilities` | 6 位小写十六进制 capability mask | 丢弃整条 peer |
| `task_gates` | 2 位小写十六进制 admission gates | 丢弃整条 peer |
| `accepting` | `true` / `false` | 视为 `false` |
| `queue_depth`、`conn_count` | 十进制 | 视为 `0`，只用于负载与观测 |
| `resident_hosting` | `true` / `false` | 视为 `false`，peer 仍保留 |
| `work_intake` | `true` / `false` | 只有显式 `false` 关闭，缺失或其他值视为 `true` |
| `placement_view` | 16 位小写十六进制 blake3 指纹 | 视为 `None`，peer 仍保留，但永远不与本机一致 |
| `placement_silent` | 逗号分隔、严格升序的 32 位小写十六进制 NodeId，至多 32 项；空串表示没有 | 视为没有报告，peer 仍保留 |
| `cluster_consistent` | 16 位小写十六进制，集群一致键的摘要 | 视为未发布，peer 仍保留，不参与比对 |

`cluster_consistent` 是 [集群一致键](CONFIGURATION.md#集群一致键) 的摘要：`config check` 的每个 `(键, 指纹)` 按键排序后经 blake3 合成，取前 8 字节。facade 在启动判定完未认领与未注册 owner 的 section 之后计算，经 `FabricHandle::publish_cluster_consistent` 交给 Fabric，下一个 mesh tick 起发布。每次成员刷新（100ms）把本机摘要与每个已发布摘要的成员比对，不同的成员各计一次 `kxed_fabric_cluster_consistent_mismatch_total`，并按 30 秒窗口限频写 warn，列出这些成员的 NodeId。不一致只计数与告警，不拒绝入网、不改变放置：拒绝会让一次配置滚动把集群切成两半。摘要覆盖编入 binary 的全部登记键，编入的 plugin 不同的两个 binary 摘要也不同；比对只说明有键不同，哪一个键要在各台机器上对比 `config check` 的 `cluster_consistent` 行。告警见 [`deploy/observability/README.md`](../deploy/observability/README.md)。

`resident_hosting` 由 `ResidentPlugin` 在 start 时按 `residents.hosting.enabled`（默认 `true`）设置；设为 `false` 的进程不发布，不进入 Resident 放置候选集，只能作为调用方。

`placement_view` 是本机 membership 投影的指纹：按 `NodeId` 排序的 `(id, generation, accepting, task_gates, capabilities, resident_hosting)` 经 blake3 派生，故意不含 `queue_depth` 与 `conn_count`，否则每个 tick 都变化的负载值会让集群永远达不成一致。两个进程发布相同指纹，就意味着它们对任何 key 会算出相同的 HRW 赢家。

`placement_silent` 列出本机连续 15 秒收不到其放置探针的成员。被至少 `fabric.placement.quorum`（不小于 2）个成员同时列出的成员按角色退出候选集：发布了 `resident_hosting` 的退出 Resident 候选集，具备 `TASK_SCHEDULING` 的退出显式内存 Cron 候选集。计票按被列出次数逐层剥离，指纹按它不 hosting、不具备 `TASK_SCHEDULING` 计算，规则见 [`RESIDENT.md` 第 5.2 节](RESIDENT.md#52-视图一致性-quorum)。

`resident_peers_adopted()` 返回 TTL 内放置探针指纹与本机当前视图一致的 Resident 候选对端数与候选对端总数（候选条件与 `resident_hosts` 相同，不含本机）；停机中的 Resident 在撤销 `resident_hosting` 后用它判断对端是否已把本机移出候选集，见 [`RESIDENT.md` 第 6 节](RESIDENT.md#6-接管门控)。

`work_intake` 表示本机是否接纳新的 dispatch 与新的 Task 执行。facade kernel 把它接到 lifecycle：`begin_shutdown` 让 `is_draining()` 为真的同时它变为 `false`，下一个 mesh tick 发布。对端据此把该成员移出 Task 负载快照、`eligible_task_executors` 与亲和 Task 的 HRW 输入；本机同样不再把自己算作 Task 执行候选（`local_task_eligible`），但 `local_task_capable` 仍可作为没有其他候选时的本机回落。它不进入 `placement_view` 指纹，也不影响 `resident_hosts`：drain 中的成员继续是 Resident 放置候选，已激活实体继续服务，直到 Resident 自己的 `drain` 撤销 `resident_hosting`。缺失读作 `true`，滚动升级期间旧版本进程保持原有资格。gossip 送达之前，陈旧选路由接收侧兜底：facade mailbox 在 intake 关闭后对新的远端 dispatch ask 与 `KIND_TASK_EXECUTE` 在 handler 之前回 `Reject::Closed`，Resident、Presence 与 placement kind 不受影响。

放置有两套内核：可以从业务存储重建的 Resident 用 HRW（`hrw_winner`），显式内存 Cron 同样用 HRW 选择调度 owner；加入节点只把约 `1/N` 的 key 移交给新节点。进程内持有的 Livecell page 用 Pinned，只做精确查找，不重新打分。默认持久 Task 与 Cron 在共享存储中协调，不使用 HRW 分配普通任务或计划。

每个 gossip datagram 都经 AES-256-GCM 封装，格式与重放窗口见下文「安全与可观测性」；解不开或重放的报文在进入 chitchat 前丢弃，gossip kv 本身不再带 MAC。chitchat 0.13 的报文编解码不公开，封装 socket 经本机回环上的一对 UDP socket 转一次取得字节；chitchat 会在 `select!` 中丢弃 `recv` future，所以在途的一次解码记在 socket 上由下一次 `recv` 接续，来源地址与内容始终成对，解码超时或编码被中途丢弃时换一个回环端口，迟到的输出按来源地址过滤后丢弃。

### 失效检测与 session 生命周期的配置

判死太快会把一次 GC 停顿当成成员离开并触发全量实体迁移，太慢会让接管晚于业务可接受的时延；这个平衡只能由部署方按机房实际抖动定，硬编码常量在任何一端都不成立。三个旋钮的默认值与曾经的硬编码常量逐位相同，不配置时行为不变。

| Config key | 默认值与范围 | 含义 |
|---|---|---|
| `fabric.detector.phi_threshold` | `8.0`，大于 0 且不超过 `64.0` | phi accrual 判死阈值，越大越迟钝 |
| `fabric.detector.gossip_interval` | `500ms`，`50ms`..=`5s` | gossip 轮次间隔，同时决定 mesh 定向 gossip 与孤立期 seed 重解析的节奏；采样窗口的初值取它、上界取它的 10 倍 |
| `fabric.detector.dead_node_grace` | `1h`，`1m`..=`24h` | 判死成员在 gossip 状态里保留多久后彻底删除 |
| `fabric.session.retire_timeout` | `3s`，`100ms`..=`60s` | 被替换的 session 允许 drain 多久后强制回收 |

采样窗口没有独立旋钮：单独开一个只会让部署方配出一组互相矛盾的参数，而它对判死的影响只有相对 gossip 间隔才有意义。

`fabric.session.retire_timeout` 只约束运行期：session 被同 peer 的新 session 替换后，旧 session 在这个窗口内发完已排队的帧，到期强制回收，漏唤醒因此不会变成永久泄漏。它不参与关停，也不需要小于进程 shutdown deadline：shutdown 直接 abort 全部退休 session 的清理 task，再在 Fabric 自己的 shutdown deadline 内回收这些 session。

四个值一律 fail-closed：越界或解析失败拒绝启动，错误只报字段路径，不回显输入。直接构造 `FabricSettings` 的 low-level assembly 没经过解析器，`boot` 用同一段判据复核，判据与文案只有这一份。

### `fabric.placement.quorum` 的传输面含义

`fabric.placement.quorum`（`KXED__FABRIC__PLACEMENT__QUORUM`）在 `FabricSettings` 解析时推导并 fail-closed：`fabric.seeds` 为空是单进程部署，缺省 `1` 且只接受 `1`；`fabric.seeds` 非空时缺省取 `fabric.placement.expected_nodes / 2 + 1`，两项都没给时启动失败，错误只写 `fabric.placement.expected_nodes`；最终值必须 `>= 2`，否则被隔离的进程会继续自认 owner，启动直接失败。运维因此只声明规模，扩缩容改 replicas 与 expected_nodes 两处。seeds 为空、quorum 为 1 的进程被别的进程当作 seed 拉进集群时配置层拦不住，它在第一次观察到远端成员时写一条 warn，提示配置 seeds 与多数派 quorum。seeds 全部不可达的冷启动进程只看得见自己，凑不齐 quorum，放置面 degraded，Resident 调用在截止时间内返回 `Unavailable`，`/readyz` 保持 503；seed 可达后 gossip 汇合、放置恢复，多进程证据是 [BENCH 第 3.5 节](BENCH.md#35-resident-多进程门禁) 的 R0b。

运行时 `PlacementAgreement { view, agreeing, quorum }` 中 `agreeing` 不读 gossip `placement_view` kv 副本（该副本只在值变化时推进版本，可以停留在任意久之前）：每个 mesh tick（100ms）本机把自己的投影指纹经 `KIND_PLACEMENT_VIEW` 直接 tell 给每个成员，接收方记下 digest，并以帧中回显的本机时钟戳作为该指纹的新鲜时刻，未带回显的探针不计入；`agreeing` 只计入指纹匹配且新鲜时刻未超过 3 秒 TTL 的成员数含本机，接收时刻只用于 15 秒静默判定与 `kxed_fabric_placement_silent_peers`，`agreeing >= quorum` 时成立。

`KIND_PLACEMENT_VIEW` 在应用 mailbox 之前被拦截吸收，不进入 handler 路由，drain 期间也照常回答（不挂 `INTERNAL_WORK` gate），否则退出中的进程会被对端判定为陈旧而把整个集群推进 degraded。

quorum 不是传输层屏障：不成立时 TCP session 照常建立，`tell`、`ask`、push、broadcast 与 Event 照常投递，只有放置决策 fail-closed。`resident_hosts()` 返回 degraded 及原因（`Quorum`、`Empty`、活进程超过 32 时 `OverLimit`、quorum 持续不是多数派时 `QuorumUndersized`），Resident 拒绝新的激活与接管；显式内存 Cron 的 `ownership()` 返回 `Unavailable`，既不创建 occurrence 也不发起 `KIND_TASK_CRON_SEEN_HANDOFF`，发起中的 handoff 报 `Unreachable`。持久 Cron 不调用该放置接口。放置决策只读 membership 投影与经 gossip 发布的静默报告，不读本机 TCP session 状态，因为 session 是否建立在每个节点上不对称，用它做放置会直接制造双 owner。session 断开而 gossip 仍可达的进程要等被 quorum 个成员报告静默满 15 秒才退出 Resident 候选集与显式内存 Cron 的 scheduler 候选集，此前它名下的 key 与 schedule 不可用，见 [`RESIDENT.md` 第 7 节](RESIDENT.md#7-容错边界)；Cron 的取消、probe 与模板扇出仍投给全部 scheduling 成员，被隔离的副本计入 unreachable。

`N/2 + 1` 是硬要求而不是建议：quorum 配得不是活节点数的多数派时，对称分区的两侧可以同时成立 agreement 并各自激活同一实体。配置了 `fabric.placement.expected_nodes` 时这条要求在启动期就 fail-closed，显式 quorum 满足 `quorum * 2 <= expected_nodes` 直接拒绝启动；只给显式 quorum、没有声明规模时配置层比不了实际规模，复核落在 mesh tick。

运行期复核用两个不同口径，这个不对称是有意的。告警用活节点数的**高水位**：`peak > 1 && quorum <= peak / 2` 时 `kxed_fabric_placement_quorum_undersized` 置 1，进入该状态写一条 error，恢复时写一条 info。用当前值会让告警恰好在最危险的一侧熄灭，因为对称分区后少数派一侧的活节点数同样缩小，`quorum <= 当前活节点数 / 2` 在那一侧反而不成立。高水位只在对端优雅退出时下降：对端发出 Departing 后，该 (peer, generation) 第一次记入时高水位降一格，下限 1，已宣告离开但仍在视图里的成员不计入高水位。crash、分区与 SIGKILL 不下降，crash 缩容后由应用调用 `Running::reset_fabric_peak_live_nodes()`（返回复位后的值）或重启进程复位，Fabric 层的接口是 `FabricHandle::reset_peak_live_nodes() -> u64`。刻意不做基于时间的自动衰减，那会在长分区里把高水位悄悄降回来，正好复现缺陷。

fail-closed 用**当前**活节点数并带 30 秒 grace：`quorum <= 当前活节点数 / 2` 连续成立 30 秒后，`resident_hosts()` 返回 `DegradedReason::QuorumUndersized`，放置面停止发放新归属。这里不能用高水位，因为它不衰减，一次滚动扩容的瞬时峰值会把放置面永久关死。30 秒 grace 让滚动扩容与冷启动正常经过 undersized 而不制造放置中断。

## 所有权和数据路径

本机 mailbox、每条 session、inbound/outbound queue、ask/ack table、Reply lane、reader、consumer、writer 与重连 task 都由 `FabricKernel` 持有。正常退出、Plugin 启动失败 rollback 和 `Running` Drop 都遵守 `PluginManager -> FabricKernel` 的释放顺序。Plugin drain/shutdown 共用 12 秒 deadline，Fabric final shutdown 使用随后独立的 3 秒 deadline。Fabric final shutdown 开始时 plugin 已全部停止：入站关闭，新到的 ask 回 `Reject::Closed`；排在 session 执行额度后面、尚未开始的远端 ask 同样立即回 `Reject::Closed`，拒绝帧在 deadline 窗口内写出，对端按 never-delivered 结算并可改投；已取得 session 额度、还在等全局执行额度的远端 ask 取得额度后先复核 session 是否已拒收，已拒收就回 `Reject::Closed`；本机 mailbox 里尚未取得执行额度的 ask 在停机开始后回 `AskError::Closed`，Fabric 关闭时仍排队的也一样，不在 plugin 停止后执行；只有已在执行的 handler 在 deadline 内等完，超出 deadline 被强制关闭时它们的调用方才得到 `Interrupted`。

wire item 保留固定 header、destination 与原始 `Bytes` payload 三段所有权，queue budget 按完整 wire bytes 计量，fan-out 不为每个 peer 深复制 payload。writer 在写出时把一个批次拷贝进该 session 的连续缓冲，逐条 record 加密后一次写出，这是写侧加密带来的唯一一次拷贝。读侧在明文缓冲为空时，把 record 从密文缓冲 `split_to` 切出后原地解密，直接作为明文使用，不再拷贝；明文缓冲里还有半帧时才追加拷贝一次。读缓冲每次至少预留 `LEN_PREFIX + MAX_RECORD_PLAIN + TAG_LEN`（65537 字节）。代价是零拷贝切出的小帧让整块分配一直存活到 handler 释放该帧，进程 RSS 由 bench-gate 观察。解密失败的 record 不推进 nonce。reader 只有在 length-prefix、完整 frame 和 codec 都通过后才交付 `Envelope`；EOF 半帧或非法 frame 会拆除 session，不把半条消息交给 handler。

`tell_topic` 只编码一次帧，再把同一份帧投递到各 peer 的队列。consumer 只并发等待入站 Ask 的准入额度，取得全局 handler 额度与 session 额度后，handler 在独立的 Tokio task 里执行，同一 consumer 收到的多个调用因此能同时占用多个核；TaskTracker 与取消 token 保证关闭时析构这些 future，请求字节、信用与执行额度随调用持有，关闭要等 consumer 与执行任务全部结束（`crates/fabric/src/executor.rs`）。发起端的 `PendingAsk` 记下 receiver 是否已得到结果：请求表总是先移除表项再结算，已得到结果的 Ask 析构时不再按 correlation 取消，少取一次请求表锁。

全部路径都有条数与 byte budget。credit、count slot 和 byte permit 在 admission 时一起保留，并由 queued 或 in-flight owner 持有到完成或 drop。成功接纳、mailbox Ack 和业务 handler 完成是三种不同证据；任何一个都不提供 crash durability。session 关闭时接收端取尽 inbound queue：对端先发 Departing 再断开时，排队的 Tell（包括已回 Ack 的）照常路由；其余关闭原因下的 Tell 与全部排队 Ask 不再执行，每帧计入 `kxed_fabric_inbound_drop_total{reason="session_closed"}`，不会无声消失。`ask` 与 `tell_acked` 的 `Interrupted` 表示帧已交给传输层但应答未到达，对端 handler 可能已经执行，调用方只能按业务幂等性决定是否重试。

### 投递结局的三分类

`AskError` 与 `AckError` 各自提供 `is_never_delivered()`、`is_backpressure()` 与 `may_have_executed()` 三个谓词。三类互斥且完备：每个 error 变体恰好落进一类，判据是一个穷尽 match，新增变体会在这里编译失败。调用方不再各自抄一份 match，也就不会因为漏判把一个可能已执行的请求当成未送达重发。

| 分类 | `AskError` 变体 | `AckError` 变体 | 调用方可以做什么 |
|---|---|---|---|
| `is_never_delivered` | `PeerDead`、`Closed`、`NoRoute` | `PeerDead`、`Closed`、`NoRoute`、`TooLarge` | 请求确定没有到达对端 handler，重发不会造成重复执行 |
| `is_backpressure` | `Busy`、`Overloaded` | `Busy`、`PeerBusy`、`Overloaded` | 对端暂时拒绝接纳，退避后重试有意义且安全 |
| `may_have_executed` | `Timeout`、`Interrupted`、`TooLarge`、`Handler(_)` | `Timeout`、`Interrupted` | 对端可能已经执行，framework 绝不自动重发，只能由业务按幂等性决定 |

关停时 Fabric 先关闭入站准入，之后到达的 Tell 与 Ask 不再进入 handler。本地路径与远端 reader 对这种拒绝给同一个结局 `Closed`，属于 `is_never_delivered`，调用方换目标；只有入站在途数达到上限的拒绝才回 `Busy`，按背压退避。两者混成 `Busy` 会让调用方对一个正在退出的节点原地退避到它退出为止。

`AckError` 的背压按来源分开：`Busy` 是本机拒发（对该 peer 的出站 credit、字节预算或发送队列已满，或 peer 标记不接纳该 kind），帧没有离开本机；`PeerBusy` 是对端收到帧后回的 wire Busy reject；`Overloaded` 是本机 ack 表或单 peer ack 配额已满。只有 `PeerBusy` 证明对端进程此刻还在读 session：对端断电或被冻结而 session 未断时，发送方只会得到 `Busy` 与 `Overloaded`。Presence 停机的最终 Empty 快照据此判定对端死活，窗口里没收到过 `PeerBusy`、到期仍未应答也未宣告离开的对端被放弃，不让停机报错。

`AskError::TooLarge` 同时涵盖请求超限与应答超限。应答超限发生在 handler 执行之后，因此统一按可能已执行处理；只有编码或接纳阶段直接返回的 `Reject::TooLarge` 能证明尚未执行。`AckError::TooLarge` 没有业务应答超限路径，仍属于未投递。

这是 Fabric 内部合同，不进入 `kxed::prelude`。Resident 接管握手和 Task 远端执行都直接用这三个谓词决定「换目标、退避重试还是判未清除」。

ask 表与 ack 表各有 1024 个进程级槽位，另有按 peer 的份额：单个 peer 最多占 256 个，等于信用窗口。接收端要等 Reply、Reject 或 AckBatch 离开写队列才归还对应请求的信用，结算帧因此先于这条信用到达发送端，单条 session 上的在途 ask 与 ack 都不超过窗口，守信用的对端不会触及份额；只有替换 session 时新旧两条短暂并存才可能越过。超出返回 `Overloaded` 并累加 `kxed_fabric_ask_peer_quota_full_total` 或 `kxed_fabric_ack_peer_quota_full_total`，全表满仍累加 `ask_table_full` 与 `ack_table_full`。一个慢 owner 因此只能耗尽自己的份额，至少要 4 个慢 peer 才能占满整表；发往健康 peer 与 `Dest::Local` 的请求不受它影响。份额随槽位一起释放，结算、取消、超时与 session 关闭都走同一条路径。两张表都分成 16 个分片，ask 按 corr、ack 按 peer 与 id 选分片，登记与结算只锁一个分片；全表 1024 的上限由在途计数 `kxed_fabric_ask_in_flight` 与 `kxed_fabric_ack_in_flight` 在登记前原子预占，peer 份额同样以原子比较交换占用，分片后两项上限仍是全进程精确值，不会因并发登记越过。deadline wheel 读到在途计数为 0 时不取任何分片锁，否则逐个分片弹出已到期的槽位。

在途 ask 与 ack 的归属键是 `(NodeId, session route token)` 而不是单独的 `NodeId`。因此 `Interrupted` 的粒度是 session：只有登记在被关闭那条 session 上的条目被结算，同一 peer 上另一条健康 session 的在途请求不受影响，重复 session 被拒绝时也不会误杀先建立的那条。不是本 session 登记的 Reply、Reject 或 AckBatch 一律丢弃并累加 `kxed_fabric_foreign_settle_total`；该 series 的 rate 大于 0 表示协议违规或有人在伪造结算。每次丢弃都计数，warn 全进程共用一个窗口，每 30 秒至多一条，其余降为 debug 并计入下一条 warn 的 `suppressed`。

每条 session 只按第一次关闭的原因累加一次 `kxed_fabric_session_close_total{reason}`：

| 关闭条件 | `reason` |
| --- | --- |
| socket 写失败 | `write_error` |
| 读到 EOF 或读失败 | `read_error` |
| 对端发来非法帧、非法信用或超出应答额度 | `protocol` |
| 放置探针静默被拆除 | `silent` |
| 本机 session task 失败、handler panic 或内部队列已关闭 | `internal` |
| 成员离开或换代、被新 session 替换或安装时被拒 | `retired` |
| 本机退出 | `shutdown` |

写失败会 abort reader，原因只在这个计数与 writer 的 debug 日志里留下。

握手与接纳失败分别计数：

| 条件 | 行为 | 指标或日志 |
| --- | --- | --- |
| 入站握手 I/O 失败或 2 秒超时 | 握手失败 | `kxed_fabric_accept_handshake_failure_total` |
| 对端持不同密钥（responder 解不开 Noise 第一条消息） | 握手失败，除 preamble 外不写出任何字节 | 另计 `kxed_fabric_auth_reject_total` |
| 对端 Hello 版本不同 | gossip datagram 在 AEAD 之前丢弃；握手失败 | 另计 `kxed_fabric_hello_version_mismatch_total`（gossip、入站与出站都计，warn 按上文限频） |
| 握手成功但接纳条件不成立（对端不在当前 membership、generation 过期、本机已开始停机、已有同一对端的未关闭 session 或 session 数已满） | 在接纳确认里明确拒绝 | `kxed_fabric_accept_peer_reject_total`，日志只到 debug |
| 发起方在接纳确认里拒绝本机（`REFUSED`） | 不安装 session | `kxed_fabric_accept_peer_reject_total`，不计 `kxed_fabric_accept_handshake_failure_total`，日志只到 debug |

这两种接纳拒绝在 gossip 收敛前随对端每次重拨出现。发起方收到拒绝后不安装 session，这段窗口里发往该对端的 ask 在发送前就得到 never-delivered 的 `PeerDead`，不会被结算成 `Interrupted`。

`silent` 的判据是距离「最后一次收到放置探针」与「当前 session 安装」两者中较晚者超过 15 秒，每拆一条仍未关闭的 session，`kxed_fabric_silent_session_reap_total` 加一并写一条带 `peer` 的 warn（告警 `KxedFabricSilentSessionReaped` 依赖它）：装好后一帧探针都没收到的 session 同样被拆除，mesh 下一个 tick 重新 dial（session 装上时 dial 退避已清零，拆除后的第一次重拨不等待）；上一条 session 留下的陈旧探针记录也不会缩短新 session 的时限。dial 与 accept 两侧的 Fabric socket 都开启 TCP keepalive（空闲 10 秒起探测，间隔 5 秒，3 次无应答断开），Linux 上另设 30 秒 `TCP_USER_TIMEOUT`，对端断电或断网而本机仍有未确认出站数据时由内核让写失败，不必等探针静默。

Fabric 自有 task 的失败不可恢复：service 在停机前退出（membership、mesh、accept 等循环结束，包括 mesh loop 因 gossip 发送失败返回）、任一 owned task 或 session reader/writer/consumer panic、本机 Ask 执行器失败（handler 自身的 panic，以及 handler future 被调用方放弃或停机丢弃时的析构 panic 不算，只写 error 日志），都会记入有界 failure history、让 readiness 永久为假，并置位 `FabricHandle::task_failure()` 的信号。facade 把这个信号并入 `Running::terminal_failure()`，`Supervised::wait()` 与 `App::run()` 因此走完整停机并非零退出，交给进程管理器重启。

## 为什么没有直接采用 RPC 或 actor 框架

候选必须同时满足以下约束：

- `N=1` 和 `N=N` 使用同一套应用 API，且本机热路径不进网络栈。
- tell 与 ask 是不同语义；tell 不被包装成等待 RPC 返回 `()`。
- 过载按消息条数显式反馈，不能只依赖 TCP 或 QUIC 字节窗口。
- 一条 peer session 多路承载 control、Reply、tell 和 ask。
- 成员变化、连接代际、deadline、graceful shutdown 和可观测性由同一生命周期管理。

| 候选 | 复用价值 | 不作为 Fabric 本体的原因 |
|---|---|---|
| tokio、bytes、flume | runtime、socket、字节和有界 channel | 是实现零件，不定义 kxed 的消息与过载语义 |
| chitchat | UDP gossip、成员代际和 live view | 只负责成员面，不承载业务数据面 |
| blake3 | 放置 key、视图指纹、Pinned tag 与密钥派生的哈希内核 | 只提供确定性哈希，不定义候选集与 quorum 语义 |
| snow、ring、curve25519-dalek | Noise 握手、AES-256-GCM、SHA-256 与 X25519 | 只提供握手与 AEAD，不定义帧、信用与 session 语义 |
| quinn | QUIC transport | 证书、stream 和流控不替代 tell 信用与本机短路 |
| tarpc | request/response RPC | 无原生有界 tell；本机仍经过 RPC 调度 |
| tonic / gRPC | unary 和 streaming RPC | 无 kxed tell 语义；过载和本机路径不匹配 |
| remoc | 单连接多路 channel 和 RPC | channel 模型与序列化路径不匹配产品 hot path |
| actor cluster | actor 远程和监督模型 | 会把业务编程模型绑定为 actor |
| Aeron | 高吞吐 transport | 运行和运维模型不符合普通 backend 单二进制部署 |

因此 kxed 复用 tokio、bytes、flume、chitchat、blake3、snow、ring 和 curve25519-dalek，自持有 `Envelope`、`Dest`、frame codec、信用、AckBatch、ask table、session 调度、放置内核和生命周期。

chitchat 0.13.0 用的是仓库内 [`third_party/chitchat`](../third_party/README.md) 的补丁副本：以多字节 UTF-8 字符开头的 gossip key 不再越界 panic。副本带 `#![forbid(unsafe_code)]`，改名为 `kxed-chitchat` 作 path 依赖随 kxed 一起解析，应用不需要补丁表，也不会解析到上游原版。

hostname seed 由 Fabric 自己的 seed 循环解析。每个 hostname seed 至多一个在途系统 resolver 线程，单轮限时 5 秒，超时计入 `kxed_fabric_seed_resolve_failure_total`；超时的 lookup future 留到下一轮继续 poll，不新起线程，挂起的 resolver 因此不会按轮数累积线程。

## 安全与可观测性

### `fabric.psk` 提供什么

Fabric TCP 与 chitchat UDP 都用预共享密钥 `fabric.psk`（`KXED__FABRIC__PSK`，至少 32 字节，按 UTF-8 字节计，常量 `kxed_fabric::MIN_PSK_BYTES`；过短时报 `fabric.psk must be at least 32 bytes`，不回显密钥）加密并认证。四个端点 `fabric.cluster.bind`、`fabric.cluster.advertise`、`fabric.gossip.bind`、`fabric.gossip.advertise` 任一不是回环地址时必须配置，否则启动失败，规则见 [配置说明](CONFIGURATION.md)。四个端点都在回环时可以不配：`fabric.seeds` 为空且 cluster、gossip bind 都没显式写时，进程用启动时随机生成的 32 字节 key，同机其他进程无法入网；配了 seeds 或显式写了 bind 时用内置的回环默认 key。两者都走同一条加密路径。

密钥派生全部用 `blake3::derive_key`：

| 密钥 | 派生 |
|---|---|
| root | `derive_key("kxed-fabric-psk-v8", psk)` |
| Noise PSK | `derive_key("kxed-fabric-noise-psk-v8", root)` |
| gossip 组密钥 | `derive_key("kxed-fabric-gossip-key-v8", root ‖ 0 ‖ cluster_id)` |
| key_id | `derive_key("kxed-fabric-key-id-v8", root)` 的前 8 字节 |

未配置 PSK 时把常量 `kxed-fabric-loopback-only`（25 字节）当作 psk 走同一套派生。它短于 32 字节下限，不可能与任何合法 PSK 相同，因此回环默认 key 与任何配置的 PSK 都不互通。这个常量是公开的，回环默认 key 不认证同机进程：配了 seeds 或显式写了回环 bind 的进程，同机任一能访问回环的进程都能用它入网。要让单进程被同机其他进程当作 seed 接入，必须显式写 `fabric.cluster.bind`；缺省的单进程用随机 key，不能被接入。信任边界与必须配置 PSK 的环境见 [安全说明](../SECURITY.md#fabricpsk-的安全属性)；未配 PSK 的进程第一次观察到远端成员时写一条 warn。

TCP 握手：

1. 双方先交换 5 字节明文 preamble（`KXEN` 加 `HELLO_VERSION`）。magic 不符报 `InvalidData`，版本不同计 `kxed_fabric_hello_version_mismatch_total`。
2. 再做 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手。prologue 是 `kxed-fabric-noise` 加按 initiator、responder 顺序排列的两段 preamble，preamble 被篡改时握手失败。握手消息带 u16 LE 长度前缀。
3. initiator 只用 `fabric.psk`。responder 保留第一条消息，按 `fabric.psk`、`fabric.psk_accept` 的顺序各用一把钥从同一 prologue 重建握手状态试解，第一把通过的继续写第二条消息，并按这把钥累加 `kxed_fabric_psk_accept_total{key="primary|accept"}`。NNpsk0 的第一条消息读取不做 DH，多试一把只多一次 hash 与 AES-GCM。全部失败时累加 `kxed_fabric_auth_reject_total` 并断开，除 preamble 外不写出任何字节。
4. 之后的 Hello、1 字节接纳确认和全部帧都走 record 层。

record 层：每条 record 是 `[u16 LE 密文长度][AES-256-GCM 密文 ‖ 16 字节 tag]`，明文最多 65519 字节。明文内部仍是 u32 LE length-prefix 帧流，一个批次可以跨多条 record。nonce 是两个方向各自从 0 起的 u64 计数器，接收方只接受期望的下一个值。重放、重排、丢失、截断和篡改因此都在 tag 校验处失败，session 以 `kxed_fabric_session_close_total{reason="protocol"}` 关闭。

record 层不经 snow 的 transport：握手完成后取 Noise split 的两把 32 字节密钥（initiator 用第一把发送、第二把接收，responder 相反），直接交给 ring 的 AES-256-GCM，nonce 为 4 字节 0 加 u64 BE、AAD 为空，与 snow `StatelessTransportState` 逐字节相同，`crates/fabric/src/session/tests/cipher_interop.rs` 证明两个方向、两把 PSK、跨 record 边界都与 snow 互通。这样写侧把帧直接拷到当前 record 的长度前缀之后原地加密，读侧原地解密后只追加一次明文，去掉了 snow 接口要求的额外拷贝与清零。

gossip：每个 UDP datagram 由 44 字节明文 header、AES-256-GCM 密文和 16 字节 tag 组成，header 整体作 AAD：

| 字段 | 长度 | 内容 |
|---|---|---|
| magic 与版本 | 4 | `KXG` 加 1 字节版本 |
| cluster_tag | 8 | `derive_key("kxed-fabric-gossip-cluster-v8", cluster_id)` 前 8 字节 |
| key_id | 8 | 见上表 |
| salt | 16 | 每次打开 socket 时随机生成 |
| counter | 8 | u64 BE 发送计数，nonce 为 `[0;4] ‖ counter` |

发送 key 是 `derive_key("kxed-fabric-gossip-sender-v8", 组密钥 ‖ salt)`。接收端处理规则：

- magic 或 cluster_tag 不同的 datagram 静默丢弃。
- magic 与 cluster_tag 相同、版本字节不是本机 `HELLO_VERSION` 的 datagram 在 AEAD 之前丢弃，按 membership 刷新时的差值累加 `kxed_fabric_hello_version_mismatch_total`，并与握手的版本不一致共用限频写 warn。header 前 12 字节（magic、版本、cluster_tag）的布局跨 `HELLO_VERSION` 不变，所以新旧版本的进程能认出对方属于同一集群。版本不同的进程因此进不了彼此的成员视图，也不会发起 TCP 连接，preamble 校验是第二道门。
- 封装只用 `fabric.psk` 的组密钥。接收端按 header 的 key_id 在 `fabric.psk` 与 `fabric.psk_accept` 中选钥，认证通过后累加 `kxed_fabric_gossip_accept_total{key="primary|accept"}`；两把都不匹配的 datagram 累加 `kxed_fabric_gossip_auth_reject_total` 后丢弃。
- 每个发送方 `(key_id, salt)` 维护 1024 位滑动位图（RFC 6479），只有 AEAD 校验通过后才建表项。同一 salt 在两把钥下是两个发送方，伪造的 key_id 借用不到另一把钥已缓存的发送 key。
- 表上限 4096 个发送方，空闲超过 `dead_node_grace` 加 10 分钟的项被逐出，表满时逐出最久未见的项。强制逐出会重新打开该发送方的重放窗口，要在 `dead_node_grace` 内发生超过 4096 次进程重启才会触及。

chitchat 的 delta 只带版本号与删除标记。这层封装让不持 PSK 的一方既读不到也伪造不了 tombstone 或 reset delta，未认证成员进不了 membership 投影，也不计入 `observed_nodes`。chitchat 的 `cluster_id` 不带 PSK 后缀。chitchat 产出的报文加 60 字节封装开销后必须不超过 65507 字节，超出时 send 报错；按 32 节点、每节点 10 个 kv（`placement_silent` 最多约 1KB）估算，单个 delta 在 48KB 以内。

### 边界

- TCP 与 gossip 都具备机密性与完整性。每条 session 用 ephemeral X25519，具备前向保密；前向保密只保护已结束会话的历史流量。
- 密钥不绑定 TCP 地址，节点间路径可以经过 DNAT/SNAT（Docker bridge 端口映射、NAT 网关出站）。`crates/fabric/src/handle/tests/psk_cluster.rs` 的 `a_psk_pair_forms_a_mesh_through_a_port_forwarder` 证明经端口转发能组网。
- 组 PSK 的固有边界：持有 PSK 的任一成员都能冒充其他成员（RFC 9257 第 4 节），PSK 泄露等于取得整个执行面的成员资格。
- 每次 accept 都做一次 X25519，未认证连接也能消耗 CPU。`7900/tcp` 与 `7901/udp` 仍建议放在私网，由 Security Group、NetworkPolicy 或等价控制限制到同一应用执行面。

### 密钥轮换

`fabric.psk_accept`（`KXED__FABRIC__PSK_ACCEPT`）是只用于接收的第二把钥：要求 `fabric.psk` 已配置、同样至少 32 字节、派生出的 key_id 与 `fabric.psk` 不同，否则启动失败，错误只写字段名。回环默认 key 永远不进入 accept。发送一律用 `fabric.psk`，所以轮换分三阶段，每阶段都是普通滚动重启，任一时刻任意两个进程都能互通：

| 阶段 | 全部进程改为 | 混布时 |
|---|---|---|
| A | `psk=旧`、`psk_accept=新` | 大家都发旧钥 |
| B | `psk=新`、`psk_accept=旧` | (新, 接受旧) 与 (旧, 接受新) 互相用 accept 槽认证 |
| C | `psk=新`，删掉 `psk_accept` | 大家都发新钥 |

只有两阶段（直接改发新钥）时，滚动中途持旧钥的进程既解不开新 key_id 的 gossip，也拒绝新钥 initiator，集群会分区。进入 C 的判据：全集群 `kxed_fabric_psk_accept_total{key="accept"}` 与 `kxed_fabric_gossip_accept_total{key="accept"}` 停止增长。`kxed_fabric_psk_accept_configured` 为 1 表示本进程配了 accept 钥，C 阶段结束后应全部为 0。`crates/fabric/src/handle/tests/psk_rotation.rs` 用三个进程内节点逐个重启走完三阶段，证明全程全连通、两种认证拒绝计数都为 0。Hello 版本变化（wire 不兼容）仍然只能整批替换 binary。

### 可观测性

`/metrics` 输出 `kxed_fabric_live_nodes`、`kxed_fabric_peak_live_nodes`（对端 Departing 时下降，见上文 quorum 一节）、`kxed_fabric_over_capacity`、`kxed_fabric_sessions`、tell、ask、ask reject、ask cancel、ack、credit、inbound drop、handshake reject、auth reject、gossip auth reject、accept peer reject、seed resolve failed、foreign settle、placement quorum undersized、placement silent peers、placement excluded peers、silent session reaped、mesh tick stall、task reject、task failure、cluster consistent mismatch，以及 `kxed_fabric_wire_shape_mismatch_peers` series，全部 family 都带 `# HELP`。放置相关的 `kxed_placement_*` 由 `kxed-resident` 输出，见 [`RESIDENT.md`](RESIDENT.md)。需要解读的几个：

| 指标 | 含义 |
|---|---|
| `kxed_fabric_placement_silent_peers` | membership 中 3 秒内没有放置探针到达的对端数，这些对端在被静默排除之前仍在 HRW 候选集里 |
| `kxed_fabric_placement_excluded_peers` | 被 quorum 报告为静默而退出 Resident 或显式内存 Cron 任一候选集的成员数，可能含本机 |
| `kxed_fabric_mesh_tick_stall_total` | 本机 mesh tick 相邻两次间隔超过 3 秒（SIGSTOP、调度饥饿）的次数，每次同时写一条带停顿时长 `stall_ms` 的 warn，60 秒内至多一条并带省略次数 `suppressed`；对端把本机报成静默时用它区分本机阻塞与链路故障 |
| `kxed_fabric_inbound_drop_total{reason}` | `busy`（入站容量、byte budget 或 accepting 拒绝）、`drop_oldest`（信用失同步时淘汰最旧 entry）、`no_route`（本进程没有该 kind 的 route 或 admission 判非 owner）、`rejected`（handler 自己的其他拒绝，含关闭中的 `Closed`）、`panic`（Tell route panic）、`session_closed`（session 关闭时未执行的排队帧） |
| `kxed_fabric_ask_reject_total{reason}` | `busy`、`closed`、`peer_dead`、`no_route`、`too_large`、`overloaded`，统计本机发出的 ask 被拒，发送前的准入失败与对端回来的 session 级 Busy 都在其中，超时不计入 |
| `kxed_fabric_auth_reject_total`、`kxed_fabric_gossip_auth_reject_total` | 对端持不同密钥：TCP 握手解不开、gossip key_id 不同 |
| `kxed_fabric_psk_accept_total{key}`、`kxed_fabric_gossip_accept_total{key}`、`kxed_fabric_psk_accept_configured` | 入站握手与 gossip 按认证用的钥计数，以及本进程是否配了 accept 钥，用法见上文「密钥轮换」 |
| `kxed_fabric_wire_shape_mismatch_peers` | 存在 wire 形状不符项的 session 数，见上文「wire 形状表」 |
| `kxed_fabric_cluster_consistent_mismatch_total` | 每次成员刷新里集群一致键摘要与本机不同的成员数之和，不一致持续期间持续上涨，见上文「成员面与放置视图」 |

`server.management.bind`（`KXED__SERVER__MANAGEMENT__BIND`）把 `/metrics`、`/healthz`、`/readyz` 独立暴露在专属运维端口，与公网业务端口物理隔离；运维端口的请求同样建立 request context、带 `x-request-id`、计入 `kxed_connection_registry_entries` 并持有 64-slot operations permit。Tell 被 handler 拒绝时，`busy` 与 `no_route` 只计数不写日志，其余拒绝与 panic 同一 kind 每 5 秒最多写一条 warn 或 error，洪泛不会逐帧写日志。Fabric 日志只记录稳定 peer、task 和错误类别，不记录 payload、uid 或应用 body。

## 产品验证

传输结论由顶层 [`benchmark/`](../benchmark/README.md) 直接链接当前产品代码验证，不保留或执行已被替代的 transport prototype；构建与运行命令见 [benchmark README 的运行一节](../benchmark/README.md#运行)。

B0-B4b、N=1/2/4/8/10 容量、F0-F3 的判据见 [BENCH 第 3.1 至 3.3 节](BENCH.md#3-release-性能门禁)，O 系列与 R 系列分别见 [第 3.4 节](BENCH.md#34-多进程-fabric-门禁) 与 [第 3.5 节](BENCH.md#35-resident-多进程门禁)。运行时性能与多进程结论必须对应实际运行的 revision、环境、命令和结果；缺少对应验证时为 `UNKNOWN`，不以历史结果代替。Resident 网络分区场景的运行证据见 [RESIDENT 第 7 节](RESIDENT.md)。

Fabric 只有一条加密路径。benchmark 的 launcher 给全部被测进程注入同一个 harness PSK（`kxed_bench::launch::FABRIC_PSK`），O1-O6 与 R0-R11 都在带 PSK 的路径上运行。

Fabric 相对裸 TCP 的快慢要分两项报告。多核主机上客户端、服务端与 writer 分布在多个核上，合批收益可以大于每条消息的固定成本；1 vCPU 主机上这些任务共用一个核，只剩 framing、信用、队列、handler 调度与 record 加密的固定成本，载荷越小这部分占比越高。`--channel-control` 的对照因此在多核与 1 vCPU 上分别解读，不能用一种结果概括另一种。
