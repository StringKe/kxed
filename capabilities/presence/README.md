# kxed-presence

`kxed-presence` 是可独立依赖的 connection presence runtime，提供 uid route、connection binding、canonical owner 收敛与 bounded outbound sink 合同。

topic membership、`push` 与 `broadcast` 不属于本 crate：它们由上层 assembly 在 uid route 与 `FrameSink` 之上实现。本 crate 的公开面是 `ConnMap`、`PresenceRuntime`、`PresencePlugin`、`PresenceService`、`PresenceConfig`、`PresenceHandler`、`ClientFrame`、`FrameSink`、`FrameValidator`，集群级 topic 成员查询用的 `TopicMemberSource` 与 `TopicMembers`，以及成员跟踪用的 `TopicPresenceListener`、`TopicPresence`、`PresenceMember` 与 `PresenceDiff`。`ConnMap` 对外只提供 `alloc`、投递与只读查询；绑定和解绑只经 `PresenceRuntime` 的 `bind_user` 系列与 `unbind_user` 完成，它们负责关闭检查、uid 长度上限、canonical route 发布与单登录抢占。

```toml
[dependencies]
kxed-presence = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

它直接依赖 `kxed-core` Plugin SPI 和 `kxed-fabric`，不要求 `kxed` facade。应用可以替换上层 transport，同时保留这套 presence 合同。

`PresencePlugin` 从 `AppState` 读取 composition root 提供的 `ConfigRepository`、`ProcessTopology` 与 `FabricHandle`，并提供只读的 `PresenceService`：

```rust
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_fabric::FabricHandle;
use kxed_presence::{PresencePlugin, PresenceService};
use std::time::{Duration, Instant};

# async fn assemble(fabric: FabricHandle) -> Result<(), Box<dyn std::error::Error>> {
let mut plugins = PluginManager::new();
plugins.provide_framework_state(ConfigLoader::new().load()?)?;
plugins.provide_framework_state(ProcessTopology::single_process())?;
plugins.provide(fabric.clone())?;
plugins.register(PresencePlugin::new())?;
plugins.boot().await?;

let service = plugins.app_state().require::<PresenceService>()?;
let runtime = service.runtime().clone();
plugins.shutdown().await?;
# fabric.shutdown_by(Instant::now() + Duration::from_secs(3)).await;
# Ok(())
# }
```

composition root 负责 Fabric 的创建和最终关闭；`PresencePlugin` 负责 Presence runtime、reconcile task、drain 和 shutdown。一个 `FabricHandle` 在生命周期内只承载一个 `PresenceRuntime`，第二次 `new`、`managed` 或 `PresencePlugin` 启动返回 `PresenceStartError::FabricInUse`，不影响在役 runtime；关闭后重建 Presence 需要连同 Fabric 一起重建，原因见 `docs/SPEC.md` 的 Presence 退出合同。drain 与 shutdown 各取 `min(lifecycle 剩余预算, 1s)`，持续 Busy 的对端不能吃掉整个退出预算。

`PresenceRuntime::new` 创建的 standalone runtime 自己持有 reconcile task。`shutdown` 等待它实际退出；等待被取消后，runtime 保留已请求 abort 的 JoinHandle，后续 shutdown 继续等待析构。并发 shutdown 共享同一个清理所有者，不能把另一个调用方暂时取走的 handle 当成任务已经结束。`managed` 的 reconcile task 由调用 `run` 的注册者拥有，`PresencePlugin` 通过 PluginManager 管理和等待该任务。

显式 `drain_for` 和 `shutdown_for` 的窗口覆盖锁等待、路由撤销和任务退出等待。锁等待超时返回 `PresenceShutdownError::Timeout`。无法表示的超大窗口沿用 Tokio duration timer 的远期 deadline，仍执行清理。取得清理所有权后，task 等待到期会请求取消，并继续等待其 future 析构。

某个对端永久拒绝最终 Empty snapshot，不会取消其他对端仍在原期限内的发送和 Busy 重试。各目标尝试结束后返回收集到的错误；单个错误保留原类型，多个错误汇总为 `PresenceShutdownError::Multiple`。Empty 的 Ack 表示待清扫状态已接纳，旧路由仍由远端 reconcile task 分批删除。

TCP session 缺失或等待 Ack 时断线，不能视为远端路由已经清理。最终 Empty 在原 deadline 内以相同 generation/revision 重试 `PeerDead`、`Interrupted`、`Timeout`、`Busy`、`PeerBusy`、`Overloaded` 以及本机 Fabric 仍在运行时的 `Closed`，间隔从 2ms 起逐次翻倍，实际等待取该档的 50% 到 100% 并截到剩余期限；失败后发现对端已被 membership 移出或已换代时不再重试，该目标视为完成，因为对端从空表重建、不持有本机旧路由。期限内没有取得 Ack 且对端仍是同一代成员时，按整个窗口里得到过的失败区分。

- 窗口里收到过一次 `PeerBusy`（对端亲自回的 Busy 拒收）：对端活着却没接纳，即使之后断开或等到期限，也返回错误，连接恢复后调用方仍可再次执行 drain 或 shutdown 完成同步。
- 整个窗口只有 `PeerDead`、`Interrupted`、`Timeout`、`Closed`、`Busy` 或 `Overloaded`：到期时对端既没应答也没宣告离开（被 SIGKILL、断电、冻结，membership 尚未判死）。这几种都不证明对端活着：本机 session 随崩溃对端断开时得到 `Closed`，对端自己退出回的 `Closed` 之后跟着 `Departing`；`Busy` 是本机对该对端的出站额度或队列已满、帧没有发出，`Overloaded` 是本机 ack 表已满，对端停止读取而 session 未断时本机只会得到这两种。这时放弃这个目标、写一条 warn，drain 与 shutdown 返回 `Ok`，但不标记 drain 完成：对端若只是断线，连接恢复后再次执行 drain 或 shutdown 会补发最终 Empty；`PresencePlugin` 的 drain 与 shutdown 因此各给它一个窗口，合计至多 2 秒。放弃是安全的：对端若已崩溃就不持有任何状态，若还活着，它的 membership 移出本进程时同样清掉本进程名下的路由。

对端在关闭 session 之前发过 `Departing`，或本机已接纳它这一代 generation 的最终 Empty 时除外：它的 Presence 已不可逆地关闭并清空了自己名下的路由，最终 Empty 既不发给它，也不为它重试或报错。后一条不依赖 `Departing` 能否在 session 关闭前被读到，单核整批退出时先退出者的 `Departing` 可能丢失。

单登录默认关闭，同一 uid 可以同时有多条连接。打开后，同一 uid 的新 bind 在 canonical Put 提交后关闭其余连接：本机旧连接由这次 bind 摘下，其他进程上的旧连接在该进程接纳这次 Put 或 snapshot Entry 时摘下，被摘下的 sink 收到 `FrameSink::close`。关闭旧连接的是旧连接所在的进程，判断依据是该进程自己的开关，所以这是集群级设置：只在部分进程打开时，旧连接落在未打开进程上的 uid 不会被抢占。

用配置 `presence.single_connection = true` 打开：每个进程的 `PresencePlugin` 在 `start` 时按同一份配置打开，接受连接之前全部进程已经一致。`PresenceRuntime::set_single_connection` 仍可在运行期切换单个进程；只用它打开而没有设置这个配置键时，进程一旦处于集群（启动时已在集群，或运行期被其他成员加入）就写一条 warn，提示改用配置键。`presence` 段的未知键在启动时报错。

一个进程最多持有 `presence.max_owner_routes` 条 canonical route（默认 8192，范围 1..=262144），接收端用同一个值校验单 owner 快照的 count，所以集群内全部进程必须配置相同的值。达到上限后，新 uid 的 `bind_user` 返回 `Reject::Busy` 且不改变本机状态；已由本进程持有的 uid 仍可增加连接或重绑。

## 在线查询

`PresenceRuntime` 与 `PresenceService` 提供四个只读查询，不发网络请求，也不取 bind 与 unbind 串行提交用的锁；读连接表的查询要取连接表的分片锁，成本见下表：

| 方法 | 回答的问题 | 数据来源 |
|---|---|---|
| `is_online(uid)` | 该 uid 在集群内是否有在线连接 | 本进程有未关闭的连接即为 true；否则看本进程 Fabric presence 表里的 canonical route，owner 是另一个 membership 仍在的进程时为 true |
| `is_online_local(uid)` | 本进程是否持有该 uid 的未关闭连接 | 本进程连接表 |
| `online_count()` | 集群内在线 uid 数 | 本进程表副本中 owner 仍是 live 成员的 canonical route 条数；按 route 计，termination 窗口里尚未 unbind 的 uid 仍计入，`is_online` 对它已返回 false |
| `online_count_local()` | 本进程在线 uid 数 | 本进程连接表中至少有一条未关闭连接的 uid 数；每次调用逐个分片加锁遍历本进程全部连接，与 bind、unbind 和推送争同一组分片锁，每个请求都要显示的人数用 `online_count()`（只读各 live 成员的计数）或自行缓存 |

本进程视图是强一致的：`bind_user` 返回后立即可见，`unbind_user` 返回后立即消失，连接进入 termination 窗口（sink 已关闭、尚未 unbind）时按离线计，与此时推送返回 `Closed` 一致。集群视图是最终一致的：远端 bind 与 unbind 经 Put、Evict 增量广播到达，漏投的对端靠周期全量快照（`FULL_SYNC_INTERVAL`，5 秒）补齐，带尾随字节或 uid 超过 `MAX_UID_BYTES` 的对端帧按 `NoRoute` 拒绝，不写进路由表；进程崩溃或被 membership 移出后，它名下的 route 立即不再计入，随后由清扫删除。因此远端变化在本进程可见之前有一个通常为毫秒级、最长约一个全量快照周期的窗口，集群分区期间各侧只看到自己能同步到的成员。查询结果只用于展示与路由决策（显示在线列表、离线时改走其他通知渠道），不能替代推送的结局：判断在线后 facade 的 `ctx.push` 仍可能返回 `Ok(false)`（此刻已离线），这是正常结局，不是 `Err`。runtime 关闭后四个查询都按无人在线返回。

## topic 成员查询

topic membership 由上层 assembly 维护，每个进程只知道本机连接加入了哪些 topic。`PresenceRuntime::topic_members(topic, source, limit, deadline)` 把各进程的本机成员合并成集群级成员列表。kxed 应用的 handler 直接调用 `AppCtxPresence::topic_members(topic, limit)`，facade 已接好本机成员来源与 ask 路由，期限取 `TOPIC_MEMBERS_DEADLINE`：

- 宿主实现 `TopicMemberSource::topic_members_local`，返回本进程在该 topic 里有连接的 uid。Presence 再按本机连接表剔除 termination 窗口里的 uid，与 `is_online_local` 同一口径。
- 本机成员直接读取；其余 live 成员各收到一次 Fabric ask。ask 复用 `KIND_PRESENCE_SYNC`：Presence 控制帧只走 tell，ask 模式下这个 kind 只承载成员查询（常量 `TOPIC_MEMBERS_KIND`）。对端的 `MailboxHandler` 用 `PresenceHandler::wrap_with_topic_members` 或自行调用 `answer_topic_members` 作答。
- 结果 `TopicMembers` 的 `uids` 去重并按字节序排列。同一 uid 在多个进程、多条连接上只出现一次。

一致性：本进程部分是强一致的，与在线查询相同。远端部分是各成员在应答那一刻的本机视图，查询期间发生的加入与离开可能看到也可能看不到，不是全局快照。membership 已移出的进程不会被询问，它名下的成员随之消失，不需要应用清理。网络分区期间只能问到本侧可达的成员。

上限与失败：

| 项 | 值 |
|---|---|
| `limit` | 1..=`MAX_TOPIC_MEMBERS`（1024），越界返回 `TopicMembersError::InvalidLimit` |
| topic 名 | 1..=`MAX_TOPIC_NAME_BYTES`（1024）字节，越界返回 `TopicMembersError::InvalidTopic` |
| 单进程应答 | 最多 `limit` 个 uid，且整条应答不超过一个 Fabric 帧（`MAX_PAYLOAD`，64 KiB） |
| 对端期限 | 调用方给出，`TOPIC_MEMBERS_DEADLINE` 为 2 秒；窗口不小于对端数时各对端并发询问，总耗时约等于最慢的一个；窗口较小时按窗口滚动询问，总耗时至多 ⌈对端数 ÷ 窗口⌉ × 期限 |
| 每进程对端 ask 预算 | `MAX_CONCURRENT_TOPIC_MEMBER_QUERIES`（64）：全部在途查询发往对端的 ask 合计至多 64 个，即全进程共用的 1024 个 ask 槽（`ASK_SLOTS`）的 1/16，满额查询不会让 Resident、Task 与 Livecell 转发拿不到 ask 槽。每个查询取 `min(对端数, 64)` 个名额作为并发窗口；剩余名额不足时用剩下的，但少于 `min(对端数, 8)` 时不排队，返回 `TopicMembersError::Busy`。没有对端（单进程，或其他成员都已离开）的查询只读本机，不占名额，也不会返回 `Busy`。成员上限 32 个进程时最多 31 个对端，窗口 8 时最坏 4 轮，按默认期限约 8 秒。要问对端的在途查询数因此也不超过 64 |

`TopicMembersError` 实现 `CallFailure` 与到 `AppErr` 的转换，handler 里可直接 `?`：`InvalidTopic` 与 `InvalidLimit` 是 `Settled`，转为 400，code 是 `presence_invalid_topic` 或 `presence_invalid_limit`；`Busy` 是 `NotExecuted`，转为 503，code 是 `presence_topic_members_busy`，查询没有发出，可以重试。

宿主的本机成员读取按批次进行：每批在连接表锁内至多取还差的个数，攒够 `limit + 1` 个 uid 即停，大 topic 不在锁内整表扫描。

成员数超过 `limit`，或某个进程的应答撞到单帧字节上限时，`truncated` 为 true，`uids` 只是其中一部分。期限内没有有效应答的 live 成员计入 `unreachable`，不重试。两者都为零时 `is_complete()` 为 true。runtime 关闭后返回空结果。

每次查询向每个 live 成员发一次 ask，开销随进程数线性增长。它适合打开房间时显示成员列表这类低频读取，不适合每条消息都调用；只需要人数时，展示层可以缓存结果。

## 成员跟踪

`topic_members` 回答「哪些 uid 有连接加入了这个 topic」，每次都要问一遍各进程。成员跟踪是另一件事：宿主把连接以 uid 和一段 JSON 元数据登记为 topic 的成员，每个进程持有全集群登记的副本，随时读出带元数据的成员表，并在成员加入或离开时收到通知。它对应 Phoenix Presence 的 track、list 与 diff，以及 Laravel presence channel 的 here、joining 与 leaving。kxed 应用经 `kxed::net::channels()` 的 presence channel（第一段是 `presence` 的 topic）使用它，写法见 [WebSocket 教程](../../docs/guide/03-websocket.md)。

| 方法 | 作用 |
|---|---|
| `track(topic, conn, uid, meta)` | 把连接登记为 topic 的成员，`meta` 是 JSON 文本；同一 (topic, conn) 再次调用时更新元数据 |
| `untrack(topic, conn)`、`untrack_connection(conn)` | 撤销一条登记，或连接关闭时撤销它的全部登记 |
| `topic_presence(topic, limit)` | 读本进程副本，不发网络请求；`TopicPresence` 的 `members` 每个 uid 一项、按 uid 字节序，超过 `limit` 时 `truncated` |
| `set_presence_listener(listener)` | 宿主在接受连接之前登记一次 `TopicPresenceListener`，接收每个 topic 的 `PresenceDiff`（`presence_changed`）与积压超限后的重同步（`presence_resync`） |

变化按 uid 计：同一 uid 在 topic 里的第一条连接登记时（不论在哪个进程）进 `joins`，最后一条撤销时进 `leaves`；其余连接的加入、离开与元数据更新都不产生变化。成员的 `meta` 取按 (node, generation, 连接号) 排序最小的那条连接，各进程结论一致。

变化在跟踪锁内按发生顺序入队，由 `PresenceRuntime::run` 里的投递任务合成 `PresenceDiff` 交给 listener，与 Phoenix 的 `presence_diff` 相同：一次操作（进程离开、对端快照、连接关闭）在每个 topic 至多产生一个 diff，批内先加入后离开的 uid 相互抵消，先离开后加入的两边各有一项，所以接收方先应用 `leaves` 再应用 `joins`。`track`、`untrack`、对端帧接纳与 membership 清理只入队并唤醒投递任务，不在自己的调用里替别人扇出；listener 串行、按发生顺序调用，实现只能非阻塞入队。只用 `managed` 构造、不运行 `run` 的 runtime 不投递成员变化。

还没交给 listener 的变化至多 `MAX_TRACKED_PRESENCES`（16384）条，一次进程离开正好装得下。积压超过它时，积压里的变化全部丢弃，涉及的 topic 改为调用一次 `presence_resync(topic)`，之后这些 topic 的新变化也不再入队，直到投递任务交出重同步；宿主此刻读 `topic_presence` 并把全量发给订阅者。重同步之后到达的 diff 可能与这份全量重叠，按成员 id 应用（已在的不再加入，不在的不再离开）结果不变。

`track` 的错误：空 topic 或空 uid 是 `NoRoute`，超出下表上限是 `TooLarge`，`meta` 不是 JSON 是 `Encode`，本进程条目已满是 `Busy`，runtime 已关闭是 `Closed`。

多进程（N>1）语义：

- 每个进程把本机登记的变更按序号经 Presence 控制 topic 发给全部 live 成员，接收方只接纳紧接着的下一个序号，变更通常在毫秒级可见。每个进程都持有全集群副本，宿主只需把变化投给本机连接；再跨进程广播一次会让远端客户端收到两份。
- 漏投的修复：接收方看到序号缺口，或每秒一次的摘要序号与本机副本不一致时，缓冲后续变更并向发送方要一份整表快照，快照之后按序重放缓冲；发送端发现某个对端没有入队时，在下一个 reconcile 周期（250ms）直接补发快照。漏投因此在约 1 秒到数秒内修复，每次只为缺失的那个对端发一份快照。
- 进程崩溃、被 membership 移出或换代后，其余进程在下一个 reconcile 周期丢弃它名下的条目，只在那里有连接的 uid 各离开一次，同一 topic 的全部离开在一个 diff 的 `leaves` 里。离开延迟的上界是 membership 判死的时间（phi accrual，由 `fabric.detector.phi_threshold` 与 `fabric.detector.gossip_interval` 决定，默认配置下为数秒）加 250ms。drain 退出的进程不逐条撤销，同样在离开 membership 时由其余进程清理。
- 网络分区期间各侧只看到本侧可达进程的登记，恢复后经摘要与快照收敛；跨分区的同一 uid 可能先离开再加入。

| 项 | 值 |
|---|---|
| 元数据 | 至多 `MAX_PRESENCE_META_BYTES`（512）字节的 JSON 文本 |
| uid | 1..=`MAX_TRACKED_UID_BYTES`（1024）字节 |
| topic 名 | 1..=`MAX_TOPIC_NAME_BYTES`（1024）字节 |
| 每进程登记条目 | `MAX_TRACKED_PRESENCES`（16384）个 (topic, 连接)，接收方用同一个值校验对端快照 |
| `topic_presence` 的 `limit` | 1..=`MAX_TOPIC_MEMBERS`（1024），越界返回 `TopicMembersError` |
| 失去同步时缓冲的增量 | 4096 条，满了丢最旧的 |
| 还没交给 listener 的变化 | 16384 条（等于每进程登记条目），超过时丢弃积压，涉及的 topic 改为 `presence_resync` |

每个进程持有全集群的登记，内存上界约为进程数 × 16384 × (topic + uid + 元数据) 字节。跟踪帧经 `SyncFrame::Topic` 走 `KIND_PRESENCE_SYNC`，与路由快照各自维护序号，字节钉在 `capabilities/presence/src/tests/tracking_wire.rs`。

## Metrics

`PresenceRuntime::render_metrics()` 输出快照同步的失败次数（按 reason）、完成次数、当前同步失败的对端数、全量对账请求次数、sequence 领先本机墙钟超过 24 小时而被拒的远端帧数、增量广播漏投的对端次数（`kxed_presence_delivery_miss_total`）与本机 sequence 越过墙钟允许领先量后重新编号的次数（`kxed_presence_clock_rebase_total`），合同见 [SPEC 第 8 节](../../docs/SPEC.md#8-presencepush-和-broadcast)，facade 把它并入 `/metrics`，独立组装的 host 需要自己暴露。某个对端的同步转入失败时记一条 warn，恢复时记一条 info，持续失败期间不重复告警。

`ConnMap::wire_drop_total()` 报告同一个 uid 上因为 wire 无法表示该帧而被单独跳过的 sink 次数，与 facade 导出的 `kxed_connection_wire_drop_total` 是同一个值。跳过是按 sink 降级：其余 sink 与跨节点扇出照常投递，调用方仍收到该 wire 的错误。

API 文档在本地用 `cargo doc --locked -p kxed-presence --open` 生成。
