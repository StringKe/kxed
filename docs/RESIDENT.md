# Resident：有状态长期实体

`kxed-resident` 提供有状态长期实体（Resident）：进程集合里的每个 `(NAME, ResidentId)` 在任意时刻至多在一个进程上处于激活状态，同一实体的调用严格串行。归属由放置视图上的 Rendezvous Hashing（HRW）现算，不被复制、存储或 gossip 出去。`N=1` 时候选集恒为本机，激活与调用走本地快路径；`N>1` 时同一套 API 在视图变化时把归属迁给新的赢家。（Fabric 底座同时提供两套放置内核：HRW 用于可从业务存储重建的单例实体 Resident；Pinned 放置用于不可持久化的临时长连接与会话如 Livecell，详见 `docs/LIVECELL.md`）。

Resident 不是持久化存储、不是消息队列、不是跨进程状态复制。框架不会在进程之间搬运内存状态：新 owner 一律通过 `Resident::activate` 从业务存储重建；停用、迁移或抢占时业务在 `deactivate` 里决定是否落盘。

## 1. 公开面与边界

| 类型 | 归属 | 说明 |
|---|---|---|
| `Resident` trait | 业务实现 | `activate`、`handle`、`tick`、`deactivate` 与声明常量 |
| `ResidentCtx` | 框架传入 | `id()`、`name()`、`fence()`、`ownership()`、`stop()`、`supersede()`、`is_stopping()`；`state`、`require_state`、`config` 与 `app()`（不带请求身份的 `&AppCtx`）和其他上下文同一写法 |
| `ResidentRef<R>` | 业务持有 | 由 `ctx.resident::<R>(id)`（`AppCtxResidents`，`id` 收 `impl Into<String>`）取得，取句柄本身不会失败；`call`、`call_until`、`notify`、`stop`；可 clone、可跨 await 持有。facade 里这些类型只在 `kxed::resident` 模块 |
| `ResidentId` | 框架构造 | 非空，最长 `MAX_RESIDENT_ID_BYTES`（256 字节）；非法 id 在 `call`、`notify` 或 `stop` 时返回 `ResidentCallError::InvalidId`，handler 里直接 `?` 转成 400、code `resident_invalid_id` |
| `ResidentPlugin` / `ResidentSettings` | assembly | facade 自动接入；direct assembly 显式注册 |
| `ResidentCallError<E>` / `ResidentError` | 框架返回 | 见第 4 节 |

公开方法的参数与返回值闭包在 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型之内。公开错误类型（`ResidentCallError`、`ResidentError`、`ResidentRegistrationError`、`ResidentIdError`、`WireError`，以及 `ResidentSettingsError` 与其中的 `ResidentSettingRule`）都是 `#[non_exhaustive]`，crate 外的 `match` 必须带通配臂。

state 的返回形状按调用位置区分：handler、实体与 Task 代码里，`AppCtx`、`ResidentCtx`、`TaskCtx`、`MapCtx` 与 `ReduceCtx` 的 `state` 返回 `Option<Arc<T>>`，用于可选依赖；同名的 `require_state` 返回 `Result<Arc<T>, AppErr>`，缺失时是 500 `state_not_registered`，用 `?` 直接传出；Plugin 生命周期上下文（`PluginBuild`、`PluginRun`、`PluginStop`）的 `require_state` 返回 `PluginResult<Arc<T>>`，缺失属于装配错误，用 `?` 传成 `PluginError` 让启动失败。`NodeId`、`Dest`、`FabricHandle`、generation、owner 选择、租约和接管门控全部是框架内部机制，不进入 `kxed::prelude`。

取 `ResidentRef` 只有 `AppCtxResidents::resident::<R>(id)` 一个入口；Resident service 不在、已 drain 或关闭时，调用返回 `ResidentCallError::Closed`。实体代码直接在 `ctx` 上提交 Task、发布 Event 或 push，扩展 trait 对任何上下文都可用。

## 2. 声明

`#[resident(...)]` 落在 `impl Resident for Type { .. }` 块上，块里只写 `activate`、`tick` 与 `deactivate`，宏补齐关联类型与常量。每种消息是一个独立类型，各写一个带 `#[handles]` 的 `impl Handles<M>`，宏把它登记到这个 Resident 的消息表：

<!-- 不编译：声明形状示意，方法体用 .. 省略，Room 与 Score 由应用定义 -->
```rust,ignore
#[resident(name = "game.room", idle = "5m")]
impl Resident for Room {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> { .. }
}

#[handles]
impl Handles<Score> for Room {
    type Reply = u64;

    async fn handle(&mut self, Score(points): Score, ctx: &ResidentCtx) -> Result<u64, AppErr> { .. }
}
```

`ResidentRef::call(Score(3)).await` 直接得到 `u64`，`call_until` 与 `notify` 同样按消息类型泛型，调用方没有需要匹配的其他 reply 分支。`call` 与 `call_until` 返回 `ResidentCallFuture<'_, R, Reply>`，`notify` 返回 `ResidentNotifyFuture<'_, R>`，两者都是普通 `Future`，消息在调用方法时编码，`.await` 之后才发出调用；消息是否登记在编译期检查，报错位置见下一段，可以直接交给 `tokio::time::timeout`、`join!` 或 `tokio::spawn`（future 借用 `ResidentRef`，spawn 前先 clone 进 `async move`）。消息与 reply 需 `Serialize + DeserializeOwned`。

能发给 `R` 的消息类型实现 `ResidentMessage<R>`，它与 `Handles` 的前提 `HandlesAttribute<M>` 都只由 `#[handles]` 实现，不要手写；`HandlesAttribute` 是 `#[doc(hidden)]`，facade 只在 `kxed::__private` 里导出它，rustc 的 help 行读作 `HandlesAttribute<M> is not implemented` 时就是缺了属性。写了 `impl Handles<M>` 但漏写 `#[handles]` 时编译失败，报错指向这个 impl 块里的类型名，是一条 E0277 `` `impl Handles<M> for T` is missing `#[kxed::handles]` ``；根本没有对应 impl 时，报错指向 `call`、`call_until` 或 `notify` 的消息实参，是一条 E0277 `` `T` does not handle `M` ``，提示补 `#[kxed::handles] impl Handles<M> for T`。`#[resident]` 上的旧参数 `messages`、`call`、`reply` 编译失败，报错指向 `#[resident(..)]` 里的这个参数，提示改为在每个 `impl Handles<Message> for Type` 上写 `#[kxed::handles]`。手写 `Resident` 时 `Call` 与 `Reply` 需 `Send + Sync`：远端发送跨 await 借用调用体，调用 future 才是 `Send`。

| 参数 | 必填 | 说明 |
|---|---:|---|
| `max_call`、`max_reply` | 否 | 编码后字节上限，省略时取协议上限 `MAX_RESIDENT_MESSAGE_BYTES`（65024，即 `kxed_fabric::MAX_PAYLOAD - WIRE_HEADER_RESERVE`），显式值只用来收紧，范围 1..=65024；`WIRE_HEADER_RESERVE` 固定 512 字节，为 wire 帧头（键、`ResidentId`、reply limit）预留，否则顶格 payload 会使整帧超过 `MAX_PAYLOAD` |
| `error` | 否 | 全部消息共用的业务错误，需 `Serialize + DeserializeOwned + Clone`；省略时取 `async fn activate` 返回的 `Result<Self, E>` 的 `E`，与 `#[task]` 相同，写 `Result<Self>` 这类单参数别名（如应用自己的 `type Result<T> = std::result::Result<T, MyError>`）时取别名里的错误类型；`E` 引用 `Self`（如 `Self::Error`）或 `activate` 写成返回 `impl Future` 的普通 `fn` 时是 `AppErr`；调用方在 `ResidentCallError::Business` 里拿到 handler 返回的这个错误。`activate` 不能返回 `kxed::Result`（`Box<dyn Error>` 不能序列化），写了时报 `` `Box<(dyn StdError + Send + std::marker::Sync + 'static)>` cannot be a Resident error `` 并给出改法，其后的 `Clone`、`Serialize`、`Deserialize` 约束报错是同一个原因 |
| `idle` | 否 | humantime 字符串；`"0s"` 表示常驻直到迁移或 drain。省略时该声明的 `IDLE_TIMEOUT` 取哨兵值 `IDLE_TIMEOUT_UNSET`，运行期改用进程级 `residents.idle_timeout` |
| `tick` | 否 | humantime 字符串，例如 `tick = "5s"`；省略即 `TICK_INTERVAL = Duration::ZERO`，不安排周期回调 |
| `name` | 否 | 跨进程名字，缺省值、重名与改名规则见 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名)；类型带泛型实参、不是普通路径或名字含非 ASCII 字符时编译期报错，必须显式写 `name` |

`#[handles]` 可写 `name = "Name"` 固定消息名。`#[resident]` 与 `#[handles]` 都不接受 `kind`，写了编译失败。`config check` 预检报告的 `name:` 段列出每个 Resident 与它的消息名，改类型名或消息类型名前后各跑一次对比，格式见 [配置参考的报告格式](CONFIGURATION.md#报告格式)。

`NAME` 是实体类别的唯一身份：它参与放置 key digest，也是 wire 键的唯一派生来源（`kxed_core::key_of`，64 位）。因此把类型移到另一个 module 不会改变 wire 键，改 `NAME` 才等于换一类实体。启动期 `validate_residents` 对全部声明做 fail-closed 校验：`NAME` 重复、两条声明的键相同、非法名字（空、含空白、非 ASCII、超长）或字节上限越界都阻止启动，不静默改写，重名的报错写出两处类型路径。消息按消息名派生的 64 位消息键分派，同一 Resident 的两种消息派生出同一个键时启动失败；帧格式、键与上限不随消息数变化。两端消息集合不一致时，owner 没有这个消息名的 call 在冷激活之前返回 `ResidentCallError::NotRegistered`，notify 被丢弃并计入 `kxed_resident_notify_drop_total{reason="codec"}`。消息与 reply 按 CBOR 编码，兼容只按 serde 规则判断：加字段写 `#[serde(default)]` 与旧进程互通，改类型时 owner 解不开，call 返回 `Codec`，规则见 [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容)。

直接依赖 `kxed-resident` 的 consumer 手写全部常量并自行 `inventory::submit!` 一个 `ResidentRegistration`；facade 宏生成同一份声明。

可运行的完整声明见 [`examples/full-backend/src/rooms/mod.rs`](../examples/full-backend/src/rooms/mod.rs) 与 [`examples/full-backend/src/rooms/ledger.rs`](../examples/full-backend/src/rooms/ledger.rs)：`GameRoom` 覆盖 `activate` 重建、`handle` 串行调用、`tick = "1s"` 周期封盘、`TaskAffinity` 把结算 Task 送回同一进程，以及重复回执的幂等判定。运行方式与逐条说明见 [`examples/full-backend/README.md`](../examples/full-backend/README.md) 的「游戏房间」一节。

## 3. 生命周期

```text
Absent -> (route 判定本机是 owner, 接管门控放行) -> Activating -> Active
Active -> Idle | Relocated | Stopped | Shutdown | Superseded | Interrupted -> deactivate -> Absent
```

- 每个激活实体拥有一个 actor task 与一个深度为 `residents.capacity.mailbox` 的 inbox；`handle` 的 `&mut self` 独占性由此保证。
- 单实体深度乘实例数不能约束总内存，所以全进程另有 `residents.capacity.mailbox_bytes` 字节预算。每条 Call 与 Notify 在判定本机是 owner 之后、入队之前取得许可证，计费为编码后字节数加该 Resident 类型的固定开销：装箱的 envelope 与 oneshot 回执槽位按 `size_of` 求出，另加 128 字节覆盖 oneshot 的 Arc 计数、状态字、两个 waker、mpsc 槽位指针与分配取整，0 字节的调用因此同样计费。许可证随消息持有到 handler 返回，或在调用方放弃后出队跳过、handler panic 或超时、激活失败、停用清空邮箱时随消息一起归还。预算不足时本地与入站投递都立即返回 `Busy`（Notify 计为 `mailbox` 丢弃），不排队等待。
- 冷激活先取邮箱字节许可证，再预留实例名额与 id 字节，最后进入接管门控：字节预算耗尽时冷 key 不会执行 `activate` 从存储重建，也不占实例名额；实例已满时不发起接管握手，直接 `Busy`。发往远端 owner 的调用不占本机字节预算。
- 远端 call 在 owner 侧每个入站 ask 都占用 Fabric 每 session 24 个 handler 额度之一，直到应答或调用方取消；`KIND_RESIDENT_CALL` 自成一个类别，同一 session 上至多占其中 16 个，Task 与其他业务 ask 不排在它后面。同一实体同时在等的远端 call 至多 4 个，第 5 个在入邮箱前回 `Busy` 并计入 `kxed_resident_mailbox_reject_total{reason="remote_calls"}`，调用方按第 4.1 节退避：一个慢实体因此占不满 Resident call 的额度，同一 peer 发往其他实体的 call 不会排到它后面。本地 `ResidentRef::call` 不受这个上限约束，只受邮箱深度约束。
- `activate` 返回 `Err` 时排队中的调用收到 `Activate(E)`；超过 `residents.activate_timeout` 收到 `Timeout`，panic 收到 `Panic`。panic 边界覆盖调用回调以构造 future 和执行 future 两个阶段，适用于 `activate`、`handle`、`tick` 与 `deactivate`。
- `handle`（Call 与 Notify）超过 `call_timeout` 被取消或 panic 后，框架以 `Interrupted` 结束本次激活：这次调用照常得到 `Timeout` 或 `Panic`，排在后面的调用从未进过 handler，按下文的停用规则交回 `Unavailable` 重试，下一次调用以更大的 fence 重新 `activate`。原因是两件框架之外无法判定的事：实例的字段可能只更新了一部分；外部写入在提交途中被取消时结果未知，存储里可能已经是新值，发出的语句也可能还停在网络或冻结的数据库里，稍后才落地。同一个 fence 的下一次写入挡不住这条迟到写入，换一次激活后，新激活在 `activate` 里抬高存储里的 fence，迟到的旧写入随之被 CAS 拒绝。`deactivate(Interrupted, ..)` 仍会运行，用来释放连接与后台任务；字段在 `await` 前后分步修改的类型，在这个原因下不要把内存状态写回存储，以存储为准由新激活重读，只在同步代码里一次性改完字段的类型可以照常写回。示例见 [`examples/resident-sql`](../examples/resident-sql/README.md#存储中断)。tick 不受 `call_timeout` 约束，返回 `Err` 或 panic 时不停用实体，见第 3.1 节。
- `activate` 可能被取消：进程 shutdown 或本机失去归属时，框架丢弃正在执行的 `activate` future。同一轮里它已经完成也会被丢弃，这时不调用 `deactivate`；排队中的调用原样交回，按 `Unavailable` 重试到新的激活上。`activate` 与 tick 一样必须支持被取消，已经提交到外部系统的副作用由 fence CAS 兜底。
- `deactivate` 超过 `residents.deactivate_timeout` 被 abort；该值不得大于 `call_timeout`。
- 任何原因的停用都先关闭 inbox 并处理排队中、handler 从未见过的消息，再调用 `deactivate`：`Superseded` 下 Call 收到 `Superseded`，其余原因下 Call 原样交回，按 `Unavailable` 重试；Notify 计入 `kxed_resident_mailbox_drop_total`。`deactivate` 运行期间新到的 Call 被 inbox 拒绝，同样按 `Unavailable` 重试或重定向。排队调用因此不会等收尾跑完，也不会在调用方截止时刻到期后被报成终局 `Timeout`。
- 生效的 idle timeout 是 `R::IDLE_TIMEOUT`，声明省略 `idle` 时改用进程级 `residents.idle_timeout`；在该时长内没有调用即以 `Idle` 停用，`Duration::ZERO` 表示常驻。直接实现 trait 时写出的 `IDLE_TIMEOUT` 或 `TICK_INTERVAL` 超出 `Instant` 表示范围（例如 `Duration::from_secs(u64::MAX)`），分别按常驻与不安排 tick 处理。
- `ctx.stop()` 与 `ResidentRef::stop` 以 `Stopped` 停用，下一次调用重新 `activate`。`ResidentRef::stop` 只作用于本机，不重定向；停用请求排在已入队的调用之后，等待回复最多 `residents.call_timeout`，超时返回 `Timeout`，请求仍留在邮箱里按序生效。`activate` 拿到的 `ctx` 可以交给后台任务，在 actor 外调用 `stop()` 或 `supersede()` 同样会唤醒正在等待的 actor，之后出队的调用不再在本次激活上执行。
- `ctx.fence()` 是 64 位 token，供业务对外部存储做 `UPDATE ... SET fence = $fence, ... WHERE id = $1 AND fence <= $fence` 的乐观锁防脑裂写入，语义见第 3.2 节。同一次激活内 `ctx.fence()` 不变，多次写入与 `deactivate(reason, ctx)` 的保存都带同一个值，所以相等必须放行；存储里的 fence 更大才表示已被新 owner 接管，此时更新 0 行。业务发现 CAS 被抢占时调用 `ctx.supersede()`，本次激活以 `Superseded` 停用，排队中的调用收到 `Superseded`。`activate` 必须先做一次带本次 fence 的条件写，把存储里的 fence 抬到本次激活的值，再读回状态；最直接的写法是单条 `UPDATE ... SET fence = $fence WHERE id = $1 AND fence <= $fence RETURNING state`，更新 0 行即已被接管。只读不写的新 owner 挡不住前任的迟到写入；先读后抬 fence 同样不行，前任在读与抬 fence 之间提交的写入会被新 owner 基于旧读取的下一次写入覆盖，这次更新就此丢失。
- `ResidentPlugin::begin_drain` 拒绝新的冷激活与新的接管握手，但不动已激活实体：本机保留 `resident_hosting`、留在候选集里，已激活实体继续接受调用，直到 Resident 自己的 `drain` 撤销 `resident_hosting` 并开始停用。依赖 Resident 的 plugin（Task、业务 plugin、Transport 等在途请求）先于它 drain，这段时间里仍可调用已激活实体。整个进程的 `begin_drain` 轮跑完之后才会执行第一个 `drain` hook。
- plugin drain 或 shutdown 以 `Shutdown` 停用全部实体；`ResidentPlugin` 没有任何声明时立即空转，不 provide service、不 spawn task。drain 的等待与收尾：
  - actor 是每实体一条的裸 task，不在 PluginManager 的 managed task 组里，drain 因此显式等待：广播撤销归属并发 shutdown 信号后，以 `min(call_timeout + deactivate_timeout + PluginStop::slice(0.1, 250ms), PluginStop::remaining() - PluginStop::slice(0.1, 250ms))` 为预算轮询在册实体数直到归零。
  - `call_timeout` 覆盖 drain 开始时仍在执行的 `handle`：它不与 shutdown 竞争，结束或超时之后才轮到 `deactivate`。
  - 预算里的 grace 是 actor 从收到 shutdown 到真正开始跑 `deactivate` 之间的调度余量，按进程 drain 总预算切一成、下界 250ms：预算宽的部署给得起更长的调度抖动窗口，预算紧的部署也不会被这一段挤掉真正的收尾时间，上界由全局 deadline 兜住。减去的那一份 `slice(0.1, 250ms)` 是留给预算耗尽后 abort 再 join 的预留窗口。

  | 条件 | 行为 | 指标或日志 |
  |---|---|---|
  | 实体在预算内全部停用 | drain 再等对端放置摘掉本机并答复接任者的 release 握手，再返回，规则见第 6 节 | - |
  | 预算耗尽 | 同步 abort 全部 actor task，在预留窗口（进程 drain 总预算的一成，下界 250ms，不超过剩余期限）内 join。join 只用这段预留，期限已耗尽时 join 立即返回未完成。未 join 完的 actor（例如在 `deactivate` 里同步阻塞线程）由 shutdown 再次 abort 并 join，排在后面的 plugin 因此保有剩余预算 | 记录 warn；cleanup error 包含剩余实体数与是否 join 完成，期限耗尽时这两项事实照样报告 |
  | 全部实体在预算内停用，但 drain 期间有 `deactivate` 超过 `deactivate_timeout` 被取消或 panic | 这些实体的状态可能没有落盘，而停机阶段的指标与日志多半来不及被采集，退出码是发布流程唯一可靠的信号 | cleanup error 写明这类收尾的个数 |

  - PluginManager 继续清理其余 plugin，将 cleanup error 汇总到 shutdown 结果。
  - `ResidentPlugin` 的 cleanup barrier 是 `CleanupBarrier::Shutdown`：PluginManager 不用外层超时丢弃它的 shutdown future，hook 自己按 `ctx.remaining()` 与同一个下界保持有界。join 完成时业务状态已经真正析构；预算耗尽时返回 cleanup error 并如实报告仍有 future 存活，不把 abort 信号当作析构。
  - `ResidentService::Drop` 的语义不变，仍然只做同步归属撤销与容量清理，不 abort。
- 默认 assembly 里 `TaskPlugin` 注册在 `ResidentPlugin` 之后，逆序 drain 时先于 Resident 完成 drain 与关停。Resident 的 drain 窗口里以及 `deactivate(Shutdown)` 中提交 Task 一律返回 `Closed`；停用时要保存的状态直接写存储，不经 Task 异步落盘。
- `ResidentPlugin` 在依赖图上排在 `TransportPlugin` 之前 start，逆拓扑 drain 时因此排在 Transport 之后：`Shutdown` 触发的 `deactivate` 运行时，本进程持有的全部客户端连接已经关闭（见 [`DESIGN.md` 第 19 节](DESIGN.md#19-退出设计)步骤 3）。`deactivate` 不得依赖向自己的客户端推送告别帧。需要在停用前通知客户端的业务在自己的 custom plugin 里实现 `begin_drain`：Transport 的 `begin_drain` 只停止接纳新连接与新请求，已建连接保留到 Transport 的 `drain`，而全部 `begin_drain` 都排在任何 `drain` 之前，custom plugin 的 `begin_drain` 因此总能向已建连接发出最后一帧。

状态先缓存在内存、由 `tick` 与 `deactivate` 批量写回时，两处都从参数里的 `ctx` 取 fence 与依赖。`deactivate` 收到的 `ctx` 与本次激活的 `activate`、`handle`、`tick` 是同一份，fence 相同；它运行时归属已经撤销，写入被更大的 fence 挡住说明新 owner 已经接管，状态以新 owner 为准：

<!-- 不编译：`store::claim` 与 `store::commit` 是应用自己的 SQL，写法见 examples/resident-sql/src/store.rs -->
```rust,ignore
#[resident(name = "game.room", idle = "5m", tick = "5s")]
impl Resident for Room {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let db = ctx.db()?;
        let Some(state) = store::claim(&db, ctx.id().as_str(), ctx.fence()).await? else {
            ctx.supersede();
            return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "room is claimed by a newer activation"));
        };
        Ok(Room { db, state, dirty: false })
    }

    async fn tick(&mut self, ctx: &ResidentCtx) -> Result<(), AppErr> {
        self.flush(ctx).await
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, ctx: &ResidentCtx) {
        if let Err(error) = self.flush(ctx).await {
            tracing::warn!(%error, "room state was not saved before deactivation");
        }
    }
}

impl Room {
    async fn flush(&mut self, ctx: &ResidentCtx) -> Result<(), AppErr> {
        if self.dirty {
            if !store::commit(&self.db, ctx.id().as_str(), ctx.fence(), &self.state).await? {
                ctx.supersede();
            }
            self.dirty = false;
        }
        Ok(())
    }
}
```

### 3.1 周期回调 tick

`Resident::TICK_INTERVAL` 非零时，框架在 owner 进程上按该间隔调用 `Resident::tick(&mut self, &ctx) -> Result<(), Self::Error>`。声明写法是 `#[kxed::resident(tick = "5s")]`，省略即 `Duration::ZERO`，不安排 ticker。

tick 与 `handle` 在同一个 actor loop 的同一个 `select!` 里竞争，因此天然独占 `&mut self`：任何时刻只有其中一个在跑，业务不需要为周期逻辑再加锁，也不会看到 `handle` 与 tick 交错修改状态。

tick 不重置空闲计时。空闲判定用循环外维护的绝对截止点，只有真正收到调用才前移；tick 分支不碰它。当前回调结束后，已到期的 idle 优先于下一次 tick，连续逾期的 tick 不会阻止空闲回收。需要常驻必须显式声明 `idle = "0s"` 或把进程级 `residents.idle_timeout` 设为 `0s`。tick 内调用 `ctx.stop()` 或 `ctx.supersede()` 时，在本次回调结束后立即按对应原因停用，不等待下一次业务调用。

tick 没有执行时限，框架不用 `call_timeout` 或其他时长截断它。tick 执行期间同一实体的 actor 不从邮箱取调用，也不做空闲回收：排在后面的 `call` 与 `notify` 一直等到 tick 返回，调用方的截止时间先到时得到 `Timeout`，这些已放弃的 Call 在 tick 返回后出队时被跳过并计入 `kxed_resident_call_abandon_total`；空闲截止在 tick 期间到期时，本次回调结束后才按 `Idle` 停用。只有让出信号、shutdown 信号与归属失效会打断正在执行的 tick。耗时长或要等外部事件的周期工作不能直接写在 tick 里，应交给 Task 或 `activate` 里 spawn 的后台任务，tick 只做有界的状态推进。`kxed_resident_tick_in_flight` 报告正在执行的 tick 数，`kxed_resident_tick_seconds_total` 累计执行时长，卡住的 tick 表现为前者持续不归零而 `kxed_resident_tick_total` 不再增长。

tick 返回 `Err` 只让 `kxed_resident_tick_error_total` 加一并写一条 warn，不停用实体：一次周期性业务错误让整个实体掉线是错的，调用方也观察不到它。tick 里 panic 被独立的 unwind boundary 兜住，同样只计数并写 error，因为 actor task 死掉会在本机表里留下一个不可达 slot。

失去归属或开始 shutdown 时，框架停止后续 tick，并取消正在等待的 tick future，再进入 `deactivate`。让出信号、shutdown 信号与归属失效同时参与 tick 执行期间的等待，停用不依赖 tick 自行返回；租约按时钟到期即算归属失效，不等 watch loop 下一轮发出让出信号。tick 必须支持 future 被取消；取消不能撤回已经提交到外部系统的副作用，外部写入仍须使用归属检查与存储 fencing。

ticker 使用 `MissedTickBehavior::Delay`。进程被节流、被一次长调用卡住或刚从冻结恢复时，不补跑一串积压的 tick，那只会让刚恢复的实体被自己压垮；恢复后从当前时刻重新起算一个完整间隔。第一次 tick 也要等满一个间隔，不在 `activate` 之后立刻触发。

### 3.2 fence 的单调性

fence 的高 32 位是**本次激活时刻**的 unix 秒，低 32 位是同一秒内的自增序列。取激活时刻而不是进程启动时刻，是因为接管方的激活必然晚于前任的激活，而它的启动时刻可能反而更早。

同一进程内的单调性由一个原子高水位保证：每次发放取 `max(当前秒基数, 高水位 + 1)`，墙钟回拨只让低位继续递增，不会让 fence 变小。

跨节点单调性由两条路径共同保证，取决于接管走哪条闸门：

- 走 release 握手时，前任在 `ResidentReleaseReply` 里回报自己的 fence 高水位，接管方在激活前 `fetch_max` 吸收它，因此同一秒内接管也严格递增。秒基数领先本机墙钟超过 24 小时的回报值不吸收：它计入 `kxed_placement_fence_skew_total`，该次 release 按「可能已执行」判未清除并放弃本轮握手（`claim_total{outcome="timeout"}`）。该前任仍可达时每一轮握手都得到同一回报并放弃。前任集合是视图里除本机外的全部成员，不按 key 裁剪，所以受影响的是全集群每一次走握手的冷激活与接管（默认配置下 N>1 一律握手），不只是它名下的 key。高水位只增不减，墙钟修复后它回报的值仍领先，恢复条件是重启该进程、它离开视图，或真实时间追上它的高水位减 24 小时；该进程在回报领先超过 24 小时的高水位时写一条 error 日志，接管方的 `kxed_placement_fence_skew_total` 同时增长。不吸收的原因是一个越界值（如 `u64::MAX`）会让高水位饱和、此后每次发放同一个 fence，并经握手应答扩散到其他进程。
- 跳过握手（`lease_wait`、视图已稳定超过接管跨度）时拿不到前任高水位，改由等待中至少一个 fence 秒保证：接管方的激活秒严格大于前任的激活秒。
- 单进程部署直接激活，不等待。高水位在进程启动时从 0 起算，不从存储预读，所以进程在同一墙钟秒内崩溃重启并再次激活同一实体时，新 fence 可能小于存储里的值，CAS 更新 0 行。业务照常按被抢占处理并调用 `ctx.supersede()`，秒基数前进之后的激活恢复写入。N=1 没有第二个 owner，代价是至多一秒的写入被拒绝。

成立前提是集群时钟偏斜小于一个 takeover window（默认 `lease_duration + claim_grace = 4s`，下限 1s）。偏斜超过该窗口时，一个墙钟落后的节点接管后可能发出比前任更小的 fence，业务的 CAS 会拒绝新 owner 的写入。生产部署必须开启 NTP 或等价时间同步，这是 fence 合同唯一的外部依赖。

### 3.3 归属失效信号

`fence` 只保护业务写入外部存储的那一次 CAS，不能让框架代为断开业务自己持有的 socket、定时器或后台任务，这些副作用框架没有句柄。`ctx.ownership()` 返回一个可 clone 的 `OwnershipToken`：`is_lost()` 非阻塞自检，`lost().await` 挂起到归属失效，业务的读循环把它放进 `tokio::select!` 与自身 IO 竞争，翻真后必须立刻停止一切对外副作用（关闭 socket、取消定时器），不等 `deactivate` 被调用。token 绑定冷激活时刻的租约代次：租约到期或中途失效过，`is_lost()` 立即按时钟返回真，`lost()` 在租约到期时刻醒来，不等 watch loop 下一轮 tick 撤销。被 SIGSTOP 冻结的进程恢复运行后，业务在每次对外写之前调用 `is_lost()`，就不会在后继已经接管之后再发出一次写入；已经写出的字节与进行中的回调仍只由存储 CAS 加 `fence()` 保护。冻结期间内核仍保持旧连接打开，外部系统需要在新连接出现时淘汰旧连接的，按连接携带的 `fence()` 判定先后。

租约、放置探针新鲜度与 mesh tick 停顿检测都用 tokio `Instant`，底层是 Linux 的 `CLOCK_MONOTONIC` 与 macOS 的 `CLOCK_UPTIME_RAW`，这两个时钟在整机挂起（系统休眠、笔记本合盖）期间不走。只看单调钟时，挂起恢复后 `is_lost()` 还会在剩余租约内返回假，而后继可能已经接管。因此租约另记一个墙钟截止（续约时的墙钟加 `lease_duration` 再加 1 秒），单调钟与墙钟任一到期都算失效：挂起恢复后 `is_lost()` 立即返回真，放置判定返回 `LeaseExpired`，watch loop 的下一次 tick 按第 5.3 节整体回收，`lost()` 随回收的撤销醒来。多出的 1 秒只吸收 NTP 微调与调度抖动；后继最早在最后一次续约后再过 `lease_duration` 加一个不握手下界（至少 4 秒）才能接管，这个余量仍落在接管之前。代价与边界：

- 墙钟向前跳变超过剩余租约加 1 秒会让本机误判租约失效，全部实体按 `Relocated` 停用后重新经接管门控激活，只损失可用性。
- 墙钟回拨期间挂起检测失效，退回只看单调钟。
- 探针新鲜度与停顿检测仍只看单调钟，恢复后最多 `PLACEMENT_PROBE_TTL` 内本机仍按挂起前的探针成立 agreement 并续约。这不会恢复旧激活：续约前先判定租约已失效，租约代次加一，旧 token 永久失效，接管门控的等待锚点重置到这次续约，新的冷激活要等满一个接管跨度或经 release 握手。
- 虚拟机整体暂停时 guest 的单调钟与墙钟如何前进取决于 hypervisor，这一场景的验证状态为 `UNKNOWN`，见 [已知问题](KNOWN-ISSUES.md#vm-suspend-resident-lease)。

信号在以下路径同步撤销，且都排在对应停用动作之前，业务能在框架真正停用实体前先收口：

- 正常退出（Idle、Stopped、Superseded、Relocated 等不经 Shutdown 的路径）：`deactivate` 调用前撤销。
- 租约失效后的全量回收（第 5.3 节）：对每个已激活 slot 先撤销归属，再发 relocate 通知，回收路径不会把陈旧实体的自驱 IO 遗留到 TTL 之后。
- plugin drain 或进程 shutdown：先广播撤销全部在册 slot 的归属，再发 shutdown 通知；实际停用异步完成，撤销与通知是同步的两步。

`activate` 失败（超时、panic 或业务 `Err`）同样撤销归属后才移除 slot，避免半初始化状态下 token 长期读到未失效。actor 的外层 cleanup guard 在 spawn 前构造，正常结束、panic、取消、runtime 销毁，以及尚未被 poll 就取消的路径都撤销归属，并按本次 fence 移除 slot、归还实例与 id 字节容量。slot 的提交与 actor 的 spawn 分开；spawn 在分片锁外执行，取消清理不会重入同一把写锁。

最后一个 `ResidentService` 被 Drop 时同步关闭准入、撤销所有在册 slot 的归属并发出 Shutdown 信号。Drop 不等待 `deactivate`；需要可等待的退出时，应显式 `drain()` 后调用 `wait_drained(budget)`，返回 false 表示尚未排空。runtime 直接销毁时只保证同步归属撤销与容量清理，不能执行 async `deactivate`。

## 4. 调用语义

`ResidentRef::call` 使用 `residents.call_timeout` 作为截止时间，`call_until(message, Duration)` 显式指定从现在起的等待时长（相对时长，不是绝对时刻）；超过 30 年的值（包括 `Duration::MAX`）按 30 年计，表示实际上不设截止；截止时间已过（包括 `Duration::ZERO`）的调用在选路前返回 `Timeout`，不会冷激活实体。远端 call 的帧携带发送时调用方剩余的等待预算（`budget_ms`，相对时长，两端墙钟不必对齐），owner 侧从入站 handler 开始起最多等待该预算与本机 `residents.activate_timeout + residents.call_timeout` 中的较小者，超出回 `Timeout`；此前在 Fabric 入站 ask 额度上的排队时间不计入，调用方期限到后靠 `CancelAsk` 停止 owner 侧等待。因此 `call_until` 比后者更长的截止时间只覆盖选路、重定向与重试。

`budget_ms` 按毫秒截断：发送侧剩余不足 1ms 时不发出 ask，直接返回 `Timeout`；owner 侧解码帧之后、选路之前预算已经耗尽的同样回 `Timeout`，不冷激活实体。

Call 在邮箱里排队时调用方已经放弃（本地调用方截止时间已过，或远端 owner 的入站等待已到期），actor 出队时不再把它交给 handler，只计入 `kxed_resident_call_abandon_total`：慢 handler 或长 tick 造成的积压不会让后续已放弃的调用继续执行、把仍在等待的调用一并拖到超时。handler 开始执行之后调用方才放弃的，照常执行完。`budget_ms` 是不兼容的 wire 变更，滚动升级必须整批替换。

调用方先做本地编码尺寸检查，再按第 5 节的 `route()` 判定：本机 owner 直接投递 inbox；远端 owner 经 Fabric `ask` 发送 `KIND_RESIDENT_CALL`。下表各条都证明 handler 没执行过，区别在于怎么重试：

| 条件 | 处理 | 指标 |
|---|---|---|
| 收到 `NotOwner`，或发送前发现对端已退休、session 未建立、Fabric 已关闭（`PeerDead`、`NoRoute`、`Closed`），且选路之后本机视图 epoch 已变 | 按新视图重新 `route`，最多 `residents.placement.max_redirects` 次，全程共享同一个截止时间 | `kxed_resident_redirect_total` |
| 同上，但视图没变 | 重新选路仍选中同一个节点，因此按 `Unavailable` 走第 4.1 节的退避重试，不消耗重定向预算 | `kxed_resident_call_retry_total` |
| owner 侧接管握手未完成、drain、视图 degraded、租约过期或归属已陈旧 | owner 回 `NotOwner`，调用方按上两行处理，不会在接管跨度内对同一 owner 零等待连发 | 同上 |
| 传输层背压（`AskError::is_backpressure`：本机或对端的 peer credit、在途上限已满） | 按 `Busy` 走第 4.1 节的退避重试，不消耗重定向预算 | `kxed_resident_call_retry_total`；预算耗尽时 `kxed_resident_call_total{outcome="busy"}` |

接收侧在业务解码、冷激活和投递前独立检查本机声明的 `MAX_ENCODED_CALL_BYTES`，`call` 与 `notify` 使用同一上限。超过声明的 call 返回 `TooLarge`；notify 被丢弃并计入 `kxed_resident_notify_drop_total{reason="codec"}`。发送侧已编码成功不替代接收侧检查。

框架只对 Task 提交做 `every_process` 订阅的 origin 闸门（见 [`SPEC.md` 第 7 节](SPEC.md#7-taskresult-dispatch-和-event)），不拦截 `ResidentRef` 调用：`every_process` 订阅在每个进程各触发一次，里面的 `call`/`call_until`/`notify` 会随之放大 N 次，需要单点执行的副作用写在缺省或 `durable` 订阅里，或由发出 Event 的业务路径直接调用；`call_until`/`notify` 在 `ExecutionOrigin::EventHandler` 下会让 `kxed_resident_call_from_event_total` 加一，供运维观察这类放大，不改变调用结果。

| 错误 | 含义 | 重试 | 转成 `AppErr` |
|---|---|---|---|
| `Business(E)` | `handle` 返回 `Err` | 由业务决定 | 按 `E: Into<AppErr>` 透传；`CallFailure::code()` 为 `resident_business` |
| `Activate(E)` | `activate` 返回 `Err`，`handle` 没有运行 | 由业务错误的分类决定：`CallFailure::class()` 取 `E` 自己的分类，业务 503 时 `CallRetry` 重发，由新激活从存储重建 | 按 `E: Into<AppErr>` 透传；`CallFailure::code()` 为 `resident_activate_failed` |
| `Unavailable` | owner 不可达、视图 degraded、接管门控进行中或租约过期 | 是，框架自动重试 | 503 `resident_unavailable` |
| `Busy` | 实例数、mailbox 深度或 id 字节预算已满，或同一实体的远端在途 call 已达上限（第 3 节）；远端 owner 的同一组预算耗尽时按原样透传，不折成 `Unavailable`；发往远端 owner 的传输层背压同样报 `Busy` | 是，框架自动重试 | 503 `resident_busy` |
| `Superseded` | 业务调用 `ctx.supersede()` 停用本次激活时，排在 mailbox 里的调用从未进入 handler，统一收到此错误；触发 `supersede()` 的那次调用照常返回 handler 的结果 | 是，框架不自动重试，业务重新调用时由新激活从存储重建状态 | 503 `resident_superseded` |
| `Closed` | 本进程的 Resident 运行时正在关闭，handler 确定没有执行 | 是，框架不自动重试，由调用方换一个进程重发 | 503 `resident_closed` |
| `Timeout` | 截止时间内没有答复；owner 可能已执行。`activate` 超时时排队的调用同样收到 `Timeout`，这时 handler 未执行，但 `activate` 的副作用可能已发生 | 按幂等性 | 504 `resident_timeout` |
| `Interrupted` | 请求已交给传输层，答复到达前 session 或进程关闭；或本机 owner 的 actor 在 handler 执行中被 drain 预算耗尽后 abort；owner 可能已执行 | 按幂等性 | 502 `resident_interrupted` |
| `ReplyUndeliverable` | handler 已执行（或无法证明未执行），但 reply 或 `handle` 的业务错误超过 `MAX_ENCODED_REPLY_BYTES`、编码失败、超过调用方帧携带的 `reply_limit`，或调用方解不开应答；副作用可能已提交。owner 在本机与在别的进程时返回同一结局 | 按幂等性 | 502 `resident_reply_undeliverable` |
| `TooLarge` | handler 未执行：call 超过 `MAX_ENCODED_CALL_BYTES`（调用方发送前与 owner 接收侧都检查），或 `activate` 的错误超过 `MAX_ENCODED_REPLY_BYTES` | 否，缩小请求后可重发 | 413 `resident_too_large` |
| `Codec` | handler 未执行：call 编解码失败，或 `activate` 的错误编码失败 | 否，修正类型后可重发 | 500 `resident_codec_failed` |
| `NotRegistered` | handler 未执行：owner 进程未声明该 Resident 名或没有这个消息名，滚动升级期新旧 binary 并存时出现 | 是，框架不自动重试，owner 换成新版本后重发可能成功 | 503 `resident_not_registered` |
| `Panic` | owner 侧 handler panic | 由业务决定 | 500 `resident_panic` |
| `InvalidId` | handler 未执行：`ctx.resident::<R>(id)` 的 id 为空或超过 `MAX_RESIDENT_ID_BYTES`，调用时才报出 | 否，修正 id 后可重发 | 400 `resident_invalid_id` |

`CallFailure::class()` 把上表归成调用方能直接用的结论，判定规则见 [失败分类](GLOSSARY.md#失败分类)：

| 分类 | 变体 | 调用方可以做什么 |
|---|---|---|
| `NotExecuted` | `ResidentCallError` 的 `Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered`；`ResidentError` 的 `Closed`、`Unavailable`、`Busy` | handler 确定没执行，原样重发可能成功；与转成 503 的集合一致 |
| `Indeterminate`（`may_have_executed()` 为真） | `Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` | 无法证明 handler 没执行，副作用可能已提交，按业务幂等性决定是否重发 |
| `Settled` | `InvalidId`、`TooLarge`、`Codec` | 结局已确定，重发得到同样结果 |
| 取业务错误的分类 | `Business(E)`、`Activate(E)` | 能否重发只有业务知道：`class()` 与 `may_have_executed()` 取 `E` 的 `CallFailure` 实现，与它透传成 `AppErr` 的状态码一致，`?` 前后结论相同。业务 503 是 `NotExecuted`，`CallRetry` 会重发，handler 已提交副作用时不要返回 503；包着没有记录分类的 500 时是 `Indeterminate` |

`ResidentCallError<E>` 在 `E: CallFailure` 时实现 `CallFailure`；缺省的 `AppErr` 满足，自定义错误类型要 `CallRetry`、`class()` 或 `may_have_executed()` 时为它实现 `CallFailure`；这些方法只有 trait 一份实现，`ResidentCallError` 与 `ResidentError` 上没有同名的 inherent 方法。`activate` 被重发前已做过的 fencing 写不需要回滚：新激活用更大的 fence 认领同一行（第 3 节）。

`kxed::error::CallRetry` 按这个分类重发，用法见 [SPEC 第 7.8 节](SPEC.md#78-result-dispatch)。

框架自动重试的集合只有 `Unavailable` 与 `Busy`，比 `NotExecuted` 窄：`Superseded` 要由业务决定是否先重读状态，`Closed` 表示本进程在停机，`NotRegistered` 要等 owner 升级到认识这个 Resident 名或消息名的 binary，原地重试都没有意义。HTTP handler 里对 `call` 的结果直接用 `?`，`From<ResidentCallError<E>> for AppErr`（要求 `E: Into<AppErr>`）与 `From<ResidentError> for AppErr` 按上表转换，框架结局一律带 `resident_*` code，503 另带 `Retry-After: 1`；本进程的 `ResidentError::NotRegistered`（本机未声明该类型）是装配错误，为 500 `resident_not_declared`，与远端不认识时的 503 `resident_not_registered` 用不同 code。`Business` 与 `Activate` 里业务 `AppErr` 的状态码原样透传，副作用之后转出 503 的风险见 [SPEC 5.1](SPEC.md#51-http)。

`Timeout`、`Interrupted` 与 `ReplyUndeliverable` 是终局：框架不重发、不重定向，是否重试由业务按幂等性决定。

| 条件 | 框架处理 |
| --- | --- |
| 选路后视图已变时的 `NotOwner`，或发送前拒绝（对端已退休、session 未建立） | 触发重定向 |
| 视图未变时的 `NotOwner` 或发送前拒绝 | 按 `Unavailable` 退避重试 |
| 背压 | 按 `Busy` 退避重试 |
| actor 被 abort，调用排在执行中调用之后、handler 从未见过 | 原样交回并按 `Unavailable` 重试；远端调用方收到的 wire 应答是 `NotOwner` |
| actor 被 abort，调用正在执行 | 得到 `Interrupted`；远端调用方收到的 wire 应答是 `Timeout` |
| owner 侧 handler 自己 panic | `Panic`，abort 的两种情况都不会被报成 `Panic` |

`ReplyUndeliverable` 与 `TooLarge`/`Codec` 分开，是为了让调用方不会把「已执行、应答丢失」当成「请求被拒」重发，例如映射成 413 让客户端缩小请求后重试。owner 侧仍按原因计入 `kxed_resident_handle_total{outcome="too_large"}` 或 `kxed_resident_handle_total{outcome="codec"}`。

owner 侧 handler 超时在 wire 上编码为独立的 `ResidentCallReply::Timeout`，不再折进 `Busy`：`Busy` 只表示容量拒绝（未执行过），`Timeout` 表示可能已部分执行。

`ReplyUndeliverable` 与 `Timeout` 两个变体都追加在 `ResidentCallReply` 末尾，是不兼容的 wire 变更：集群内不能同时运行认识与不认识这些变体的两种 binary，滚动升级必须整批替换。

Resident 的全部帧（Call、Notify、Release 及其应答，以及其中的业务 Call、Reply 与错误载荷）都按有界解码，解出一个完整值之后仍有剩余字节时按 `Codec` 处理，不丢弃尾部继续执行。业务错误类型取 `AppErr` 时按 `(status, message, code, retry_after_secs, details)` 五元组编码，见 [`SPEC.md` 第 12 节](SPEC.md#12-有界接纳和错误语义)。

`ResidentRef::notify` 是单向 at-most-once 投递：本机 owner 时 `Ok` 表示已进 inbox；远端时 `Ok` 只表示 owner 进程的传输层已收下。视图切换窗口内接收方若已不是 owner，会按自己的视图转发恰好一跳；第二跳仍不命中则丢弃并计入 `kxed_resident_notify_drop_total{reason="relocated"}`。notify 与 `call` 共用第 4.1 节的有界重试，只重试确定没投递出去的 `Unavailable` 与 `Busy`（传输层背压报 `Busy`，对端已退休或 session 未建立报 `Unavailable`），at-most-once 不变；它不参与 `kxed_resident_call_total` 与 `kxed_resident_call_retry_total`。

### 4.1 框架级有界重试

放置面在每次成员变化后都需要一个收敛窗口，第一次冷激活必然撞上它。把这段窗口交给每个调用方各写一遍退避是框架的失职，因此 `call`、`call_until` 与 `notify` 内置有界重试，预算来自 `residents.call_retry.*`。

只有 `Unavailable` 与 `Busy` 会被重试。这两类都证明本次调用没有进过任何 owner 的 handler：`Unavailable` 是放置面还没收敛或没有可用 owner，`Busy` 是容量或 mailbox 满、请求被就地拒绝。本机 owner 停用、激活被中断或出队时已失去归属，已排进 mailbox 但还没执行的调用由 actor 原样交回，同样按 `Unavailable` 重试；远端 owner 的同一情况回 `NotOwner`，调用方视图已变时重定向，未变时按 `Unavailable` 重试。`Timeout`、`Interrupted` 与 `ReplyUndeliverable` 绝不重试，它们的 owner 可能已经执行；`Business`、`Activate`、`Superseded`、`TooLarge`、`Codec`、`NotRegistered`、`Closed`、`Panic` 框架同样不重试。其中 `Superseded`、`Closed` 与 `NotRegistered` 确定未进入 handler，属于 `NotExecuted`，由调用方或 `CallRetry` 决定何时重发，见上表。

退避从 `initial_backoff` 按指数增长到 `max_backoff`，并叠加半程抖动：实际等待落在基数的 50% 到 100% 之间，被同一次视图变化唤醒的一批调用因此不会在同一时刻再次一起撞上放置面。抖动的熵源是这个 key 的放置 digest 加进程内逐次调用的序号，不用随机数：同一个 key 的并发调用方也各自错开，重试节奏因此不可复现。

重试全程受同一个调用 deadline 约束。次数没用完不代表还等得起：下一次退避会越过 deadline 时立刻返回上一次的错误，绝不为了重试而让调用超时。`call` 每次真正发生的重试让 `kxed_resident_call_retry_total` 加一。

`ResidentCallError::Unavailable` 的公开语义没有变，它仍表示暂时没有可用的托管进程，只是现在框架已经替调用方重试过。业务仍可以按自己的策略再重试。

入站路径同样等待收敛：远端来的 `KIND_RESIDENT_CALL` 与 `KIND_RESIDENT_NOTIFY` 命中一个还没算过第一次放置视图的进程时，不立刻拒绝，而是等待视图 primed 后重判一次。`call` 的等待窗口是 `residents.placement.release_timeout`，它严格小于本机 `call_timeout`，等待因此不会把调用方的 ask 拖成语义更差的 `Timeout`；`notify` 在有界的后台任务里等待，不占用调用方，窗口取 `call_timeout`。等满仍未就绪的 notify 计入 `kxed_resident_notify_drop_total{reason="bootstrapping"}`，与「已知没有可用 owner」的 `unavailable` 分开统计。

## 5. 放置

### 5.1 候选集与 HRW

每个进程从 Fabric membership projection 计算候选集：`accepting`、具备 `EXTERNAL_ROOT` admission gate、具备 Task execution capability 且发布了 `resident_hosting` 的成员，加上满足同样条件的本机，按 `NodeId` 升序，再去掉被静默排除的成员（见第 5.2 节）。候选集只由 membership 投影与各成员经 gossip 发布的静默报告决定，不依赖本机 TCP session 是否建立。`residents.hosting.enabled = false` 的进程不发布 `resident_hosting`，只能作为调用方。运维命令的命令进程不在集群里，句柄上的调用立即返回 `Closed`，见 [命令进程里各能力的结局](guide/09-commands.md#命令进程里各能力的结局)。

候选集要求 Task execution capability，所以托管 Resident 的进程必须打开 Task 执行面，否则它会宣称 `resident_hosting` 却永远进不了自己的候选集，放置面对它恒为 degraded；这条约束在启动前判定，见 [推导默认值与键间约束](CONFIGURATION.md#推导默认值与键间约束)。

`key = blake3(NAME, id)` 的 128 位 digest 在候选集上做 HRW，最高分即 owner。加入一个节点只会把约 `1/N` 的 key 迁给它，其余 key 的归属不变。

### 5.2 视图一致性 quorum

HRW 只有在参与者看到同一份候选集时才唯一。为此每个进程每个 mesh tick 计算自己的 membership 投影指纹（`id`、`generation`、`accepting`、task gates、capabilities、`resident_hosting`，不含 queue depth 与 conn_count），经 Fabric session 直接推送给每个成员。每帧推送还带发送方的单调时钟戳，以及发送方最近一次从接收方收到的时钟戳；接收方以回显的这枚戳（它自己发出的时刻）作为对端指纹的新鲜时刻，对端采样指纹一定晚于它收到这枚戳，所以发送队列、内核缓冲、TCP 重传或接收端积压造成的迟到只会让记账偏早，旧指纹不会因为晚到而被当作新鲜。放置视图只有在指纹与本机相同、且新鲜时刻在 3 秒内的成员数（含本机）达到 `fabric.placement.quorum` 时才有效；否则视图 degraded，原因为 `quorum`。指纹同时作为 gossip kv `placement_view` 发布，但该副本没有时效上界，不参与计数。候选集来自 gossip membership，agreement 来自 session 推送，两者走不同的网络平面，分区下的组合结果见第 7 节。

gossip 仍通而 session 不通的成员由静默排除移出候选集。

| 条件 | 行为 | 指标或日志 |
| --- | --- | --- |
| 连续 15 秒（`PLACEMENT_PROBE_SILENCE`）收不到某成员的推送 | 把该成员发布到 gossip kv `placement_silent` | - |
| 推送以不超过 1 秒的间隔连续到达满 3 秒 | 撤销报告 | - |
| 本机 mesh tick 自身停顿超过 3 秒 | 重新计时，不把这段沉默算到对端；停顿期间本机也不推送，对端可能把本机报成静默 | `kxed_fabric_mesh_tick_stall_total`，写限频 warn；排查本机被排除时先看这个计数 |
| 被至少 `fabric.placement.quorum` 个成员（含本机）同时报告 | 按角色排除：发布了 `resident_hosting` 的退出 Resident 候选集，具备 `TASK_SCHEDULING` 的退出显式内存 Cron 候选集 | `kxed_fabric_placement_excluded_peers` |

报告者与被报告者都必须在当前 membership 里，自报不计；被排除的可能是本机自己。

计票逐层剥离：每层取被报告次数最高且达到 quorum 的一批成员，按角色排除其中声明该角色的成员，这一批的报告此后不再计票，然后重算下一层。被隔离的进程收不到任何人、报告所有成员，它先被剥离，它的报告就不会与一条尚未撤销报告的抖动链路叠加，把能互相通信的成员推过门槛。

各角色在某一层会让本角色的成员全部被排除时单独停止并保留已排除的层：三个进程互相报告时报告图是对称的，谁也分辨不出被隔离的是哪个，这时一个都不排除，被隔离成员名下的 key 要等抖动链路的报告撤销后才重新放置；唯一的 scheduler 被隔离时它只退出 Resident 候选集。quorum 为 1 时本机一票就够，因此不做静默排除。

指纹按被排除成员不发布 `resident_hosting`、不具备 `TASK_SCHEDULING` 计算，排除集不同的两个进程指纹不同、互不计入 agreement，所以排除只在 agreement 成立的一侧生效。`kxed_fabric_placement_excluded_peers` 是本机视图中在任一角色被排除的成员数；`ResidentHosts::excluded()` 只含 hosting 排除集，它是接管门控的前任集合。

quorum 由 `fabric.placement.expected_nodes` 推出：seeds 非空时取 `expected_nodes / 2 + 1`，运维只声明规模，扩缩容改副本数与 `expected_nodes` 两处。显式 `fabric.placement.quorum` 仍然有效，优先于推导值。

| 部署 | `expected_nodes` | 推出的 quorum | 容错 |
|---|---:|---:|---|
| `fabric.seeds` 为空 | 不写 | 固定 `1` | 单进程，无对端 |
| 2 进程 | `2` | `2` | 无容错：任一进程失联，双方都 degraded |
| 3 进程 | `3` | `2` | 容忍 1 个进程失联 |
| 4 进程 | `4` | `3` | 容忍 1 个进程失联 |
| 5 进程 | `5` | `3` | 容忍 2 个进程失联 |

少数派分区 degraded，多数派继续放置；少数派的 gossip 仍到达多数派时，多数派在静默排除之后接管，见第 7 节。

配置 fail-closed：seeds 非空而 `expected_nodes` 与 `quorum` 都没给，seeds 非空且 quorum 小于 2，或 seeds 为空且 `quorum > 1` 都拒绝启动。未达 quorum 的进程拒绝新的冷激活与接管、不刷新租约；已激活实体不再接受新调用（`Unavailable`），但不被主动停用。

间接连通的分区（A 与 B、B 与 C 互见，A 与 C 不互见）不会让集群 degraded：

| 条件 | 行为 | 信号 |
|---|---|---|
| A、C 之间的 gossip 经 B 转发 | 三方 membership 投影与指纹相同；A 凭 B 推来的探针、C 同样凭 B 的探针满足 agreement，放置照常成立，owner 唯一 | `kxed_placement_degraded` 为 0 |
| A 与 C 连续 15 秒收不到对方的探针 | A、C 互相报告对方静默，每个被报告者只有一票，`fabric.placement.quorum` 不小于 2 时谁都不被排除，C 留在 A 的候选集里 | 两端 `kxed_fabric_placement_silent_peers` 大于 0，`kxed_fabric_placement_excluded_peers` 为 0，告警 `KxedPlacementPeerSilent` |
| A 发往 C 名下 key 的调用（反向同理） | Fabric 不做隐式转发，A、C 之间没有 session，调用按第 4 节视图未变的发送前拒绝退避，截止时间内仍不可达时返回 `Unavailable` 或 `Timeout`；B 上的调用不受影响 | `kxed_resident_call_total{outcome="unavailable"}` 或 `{outcome="timeout"}` |
| B 也报告 C 静默 | 报告数达到 quorum，C 按角色退出候选集，按第 6 节接管 | `kxed_fabric_placement_excluded_peers` 大于 0 |

放置逻辑的这组结论由 `crates/fabric` 的单元测试 `an_indirectly_connected_pair_stays_placed_and_unexcluded` 证明，多进程场景是 `kxed-resident-orchestrator` 的 R11，见第 7 节。

### 5.3 租约与 degraded

放置 watch loop 每 `residents.placement.lease_renew_interval` 或 membership epoch 变化时重算一次视图，只在视图非 degraded 时把本进程租约续到 `lease_duration`。租约过期后 `route()` 无条件返回 `Unavailable`：被 SIGSTOP 冻结、GC 停顿或失去 gossip 的进程收不到任何撤销信号，但会在 `lease_duration` 内自然失去放置资格。degraded 期间重算间隔缩短到 `min(lease_renew_interval, 25ms)`。

租约一旦失效，失效期间其他进程可能已经接管本机的实体，进程内残留的实例状态不能再当作 owner 使用：视图恢复后 watch loop 先把全部已激活实体标记 `Relocated`（`kxed_placement_lease_teardown_total` 加 1），等它们全部停用完毕才重新续约，之后的调用是经过接管门控的全新激活。短于 `lease_duration` 的 degraded 抖动不触发回收，已激活实体在视图恢复后原样继续。

degraded 原因有四种：`empty`（候选集为空）、`over_limit`（活节点超过 32）、`quorum`（未达一致性 quorum）、`quorum_undersized`（配置的 quorum 持续不是活节点数的多数派）。进程启动后第一次成功刷新租约之前处于 bootstrapping，调用方在截止时间内等待首次视图就绪而不是立即失败；入站的远端 call 与 notify 走同一条等待，见第 4.1 节。

`quorum_undersized` 的告警看活节点数高水位，degraded 看当前活节点数并要求连续成立 30 秒，两处结论可以不同；判据、高水位的复位方法与取舍见 [Fabric 传输](FABRIC-TRANSPORT.md#fabricplacementquorum-的传输面含义)。

发布 `resident_hosting` 的进程把放置面接入 readiness：连续 degraded 超过 30 秒后 `/readyz` 返回 503，`kxed_placement_readiness` 置 0。窗口取 30 秒是因为滚动更新、gossip 收敛和短暂分区都会制造秒级 degraded 抖动，更短的窗口会让探针在正常收敛期间反复摘挂流量。runtime 每 500ms 采样一次 degraded，窗口的起点与恢复由采样决定，不取决于 `/readyz` 或 `/metrics` 何时被抓取；两次探针之间持续超过一个采样周期的恢复会让窗口重新计时。抖动窗口只在放置面曾经收敛过之后才生效：进程冷启动到第一次判定非 degraded 之前不给 grace，`/readyz` 直接返回 503，否则流量会被导向一个对 Resident 与 Cron 只会返回 `Unavailable` 的进程。不发布 `resident_hosting` 的进程候选集恒为空，degraded 对它没有含义，因此不受影响。该判定只影响 `is_ready`，不影响 `is_accepting`，避免「degraded -> 不 accepting -> 候选集更空 -> 更 degraded」的反馈环。

冷激活还受第 6 节接管门控约束：进程就绪或重新持有租约之后满一个接管跨度（默认 7.5 秒）才放行，这段时间对这些 key 的调用返回 `Unavailable`。发布 `resident_hosting` 的进程在门控第一次放行之前 `/readyz` 返回 503，原因行为 `resident takeover pending`；放行一次后锁存，之后租约失效再恢复只让门控重新等一个跨度，不再摘 readiness。门控不能在冷启动时跳过：旧 owner 被 SIGSTOP 时仍持有未到期租约，其余进程全部重启后既观察不到它，也拿不到它的 fence 高水位，没有外部持久状态能证明「不存在冻结的前任」，全新集群同样如此（第 6 节步骤 4 的锚点等待覆盖的正是这种前任）。

readiness 只挡外部负载均衡的流量：候选集按 `accepting` 计算，不看 readiness，集群内调用照样路由过来，由门控与第 4.1 节的重试兜底，所以不会形成「not ready -> 不进候选集 -> 门控永不放行」的死锁。代价只在进程启动时多等一个接管跨度，滚动发布每个进程多约 7.5 秒；租约恢复不再多出 503。`fabric.seeds` 为空且没见过远端成员的进程门控恒为放行，不受影响。

`kxed_placement_readiness` 只表达放置面 degraded 窗口，接管等待期间它仍为 1，而 `kxed_ready` 为 0。Resident 自己的可用性信号是 `kxed_placement_takeover_settled` 与 `PlacementMetricsSnapshot::takeover_settled`：为 1 时锚点等待已过，冷激活只剩前任 release 握手，框架在一次调用的重试预算内完成；为 0 时调用方会看到 `Unavailable`。

视图变化时 watch loop 做差分 sweep：每次采样最多检查 256 个已激活实体，把不再归本机的撤销归属并标记 `Relocated`。一轮开始时拍下全部 key 的快照并按放置 digest 排成环，之后每次采样从游标继续走 256 条，因此跑完一整圈是 O(n log n) 而不是每次都从第 0 个分片重扫的 O(n²)；代价是这一轮期间额外持有最多 `residents.capacity.instances` 条记录的快照，这也是 sweep 的内存上界。视图变化开启新一轮时重拍快照，但游标从上一轮停下的 digest 之后接着走满一整圈，不回到环首：视图每个 tick 都变时尾部实体也不会饿死，从任意时刻起至多 `ceil(n / 256) + 1` 次采样，快照里的每个实体都会被按最新视图判定一次，覆盖性不依赖表的迭代序。未跑完期间 tick 间隔缩短到 `min(lease_renew_interval, 25ms)`，所以视图变化后健康前任撤销任意一个 key 的归属最迟需要 `(ceil(capacity.instances / 256) + 1) × (min(lease_renew_interval, 25ms) + 5ms)`，其中 5ms 是每个 tick 的调度与计算余量；默认 16384 个实例约 1.95 秒，上限 262144 个实例约 30.75 秒。sweep 只负责主动回收，正确性由每次调用的 `route()` 保证：`route()` 判定某个 key 归属其他节点时，会主动让出本机残留的 slot。

### 5.4 获得归属后重建

框架不保存实体清单，因此没有「本机新获得某个 key 的归属就自动 `activate`」的因果链：`route()` 是唯一冷激活入口，只在有调用或入站帧命中时触发。视图变化后新 owner 上的实体在被第一次调用之前保持缺席，这对账号、房间这类需要在拿到归属后主动重建（例如恢复定时器、重新订阅上游）的业务是不够的。

框架提供的是查询与唤醒信号，重建逻辑由业务驱动：`ResidentService::subscribe_placement()` 返回 `PlacementWatch`，`changed().await` 在每次视图发布后返回 `Ok(())`，`ResidentService` 进入 drain（plugin drain、shutdown 或被 drop）后返回 `Err(ResidentError::Closed)`，订阅循环自己持有 service 时同样如此，据此退出；`epoch()` 只用于判重；`ResidentRef::is_owned_local()` 是纯查询，不走接管门控、不 reserve、不装 slot，因此不会触发冷激活，视图 degraded 时返回 `Err(Unavailable)` 而不是 `false`，「不知道」与「确定不是我」是不同的结论。

推荐模式：业务在自己的存储里维护实体清单，起一个常驻任务订阅 `subscribe_placement()`，每次唤醒后扫描清单，对 `is_owned_local()` 为 `true` 且尚未激活的 key 发 `notify` 触发 `activate`。N>1 下冷 key 的第一次路由要经过第 6 节的接管握手，notify 在自己的重试预算里等握手清除；进程就绪或重新持有租约后的一个接管跨度内握手不会放行，这段时间可能长于 `call_timeout`。notify 用尽重试仍返回 `Unavailable` 或 `Busy` 的 key，业务要在自己的定时器上继续重发，直到返回 `Ok` 或 `is_owned_local()` 不再为 `true`；`PlacementWatch` 只在视图变化时唤醒，视图稳定后不会再提醒。

这条路径的三个入口都可以从 facade 直接用：`kxed::resident::ResidentService`、`kxed::resident::PlacementWatch` 与 `ResidentRef::is_owned_local`。`ResidentService` 由 `ResidentPlugin::start` 放进 plugin state，取用方式是 handler 里的 `ctx.residents()?`（返回 `Result<Arc<_>, AppErr>`），或依赖它的 plugin 在 `start(&mut self, ctx: PluginRun)` 里 `ctx.require_state::<ResidentService>()`（返回 `PluginResult<Arc<_>>`）。没有任何 `#[resident]` 声明时 `ResidentPlugin` 不 provide service，两个入口都取不到，`ctx.residents()` 返回 500 `state_not_registered`；运维命令的进程不承载 Resident，`ctx.residents()` 返回 503 `resident_closed`。

## 6. 接管门控

`Absent -> Activating` 只有一个闸门。本机被判定为某个 key 的 owner 但没有该实体时：

takeover window 是 `max(lease_duration + claim_grace, 1s)`，也是 `Cleared` 结论的有效期。1 秒下限来自 fence：跳过握手的路径拿不到前任 fence 高水位，只能靠「接管方的激活秒严格大于前任的激活秒」维持单调，而 fence 的秒基数分辨率就是 1 秒。

不握手下界是放置 agreement 探针 TTL 加 `residents.placement.lease_renew_interval` 加一个 fence 秒（`kxed_fabric::PLACEMENT_PROBE_TTL + lease_renew_interval + 1s`，默认值下为 4.5 秒）。探针新鲜度按接收方自己发出、被对端回显的时钟戳记账（第 5.2 节），探针迟到只会让记账偏早，不需要为迟到另留余量。离开保持期是不握手下界加 `lease_duration`（默认 7.5 秒），从本机第一次在非 degraded 视图里确认某前任不在候选集起算：该视图有 quorum 背书，与前任赖以成立 agreement 的 quorum 至少共享一个成员，这个成员此后不再推送前任认可的指纹，前任最迟再过一个不握手下界失去 agreement，它最后一次续约的租约还能存活一个 `lease_duration`。多数派判离有先后，degraded 视图里看到的离开没有 quorum 背书，要等本机下一次得到非 degraded 视图才开始计时。这条论证还依赖各进程对同一成员的存活判定大致同步：chitchat 把间接收到的心跳同样交给 failure detector，心跳约一个 gossip 间隔传遍集群，不会出现部分成员持续纳入、其余成员持续排除同一进程的交替视图。接管跨度是 takeover window 与离开保持期中较大者（默认 7.5 秒）。

1. 若本进程从未观察到任何远端成员且 `fabric.seeds` 为空（按定义没有前任），或视图与本进程都已稳定超过一个接管跨度，直接激活（`claim_total{outcome="skipped"}`）。跳过握手不等前任回复。
   - 稳定的起点取视图最近一次变化、进程就绪和最近一次开始持有租约（首次续约或失效后恢复）三者中最晚者：本进程开始持有租约之前什么都没确认过，冻结进程在失效期间也什么都观察不到，「视图没变」不能证明没有前任。
   - 「当前视图只有本机」也不是理由：刚 join、gossip 尚未收敛的进程也只看得见自己。`fabric.seeds` 为空但运行期已经通过 gossip 观察到过远端成员的进程不走这条捷径，观察位一旦置起就不回落。
   - 「视图稳定」这条路径额外要求 takeover window 不短于不握手下界；更短的窗口一律走握手。原因：一个 gossip 滞后但仍存活的前任在探针 TTL 内还持有陈旧 agreement，失去 quorum 后要到下一次 watch tick 才发布 degraded，在那之前它仍能冷激活并发放 fence；只有本机的跳过激活晚于这个时刻至少一个 fence 秒，两边 fence 的秒基数才严格有序。
   - 默认配置的 4 秒窗口不满足该前提，N>1 下默认冷激活一律走 release 握手，多付一次 ask RTT；N=1 无 seeds 的短路不受影响。
   - 与本机同时看到视图变化的健康前任仍持有有效租约，它名下的实体不会因租约失效而停用，只有差分 sweep 走到这个 key 时才撤销归属（第 5.3 节）；在此之前 actor 继续执行已排队的调用与 `tick`。撤销之后在途 `handle` 还能跑满 `call_timeout`，`deactivate` 再跑满 `deactivate_timeout`。
   - 所以 takeover window 不短于不握手下界时，`ResidentSettings::validate` 还要求 sweep 撤销时限 `(ceil(capacity.instances / 256) + 1) × (min(lease_renew_interval, 25ms) + 5ms)` 加 `call_timeout` 加 `deactivate_timeout` 严格小于接管跨度，否则以字段 `placement_claim_grace` fail-closed 拒绝启动。修法是缩短这两个超时、降低 `capacity.instances`、加大 `claim_grace` 拉长接管跨度，或把 window 降到下界以下改走握手。握手路径没有这条约束，前任回 `Released` 之前已经跑完 `deactivate`。
   - 该门限用本机的 `residents.placement.lease_renew_interval` 估算前任发布 degraded 的延迟，因此集群内 `residents.placement.*` 必须同构，异构配置下跳过握手的推理不成立。
2. 否则把本次调用判成 `Unavailable`，并在后台对全部前任发起 `KIND_RESIDENT_RELEASE` 握手。前任 = 当前候选集去掉本机，加上一个离开保持期内确认离开或尚未确认离开的节点，以及仍在 gossip membership 里、被静默排除的成员；不按 HRW 排名裁剪，因为 join 之前的视图任何成员都可能是赢家。
3. 每个前任的判定：

| 前任回复 | 处理 |
|---|---|
| `Released`、`Absent` | 已清除 |
| `Retained`（对方视图仍判定自己是 owner）、`Busy`（排空未完成） | 按指数退避加半程抖动重试，单次退避不超过 1 秒，截止前留一次探测，绝不退化为等租约 |
| 传输层背压（`AskError::is_backpressure`） | 在同一前任上按同一套指数退避加半程抖动重试（`backpressure`）；背压不证明清除也不证明持有 |
| 联系不上（`AskError::is_never_delivered`）且已离开视图或被静默排除 | 等到本机确认它离开的时刻加离开保持期后视为清除（`lease_wait`）；离开尚未在非 degraded 视图里确认时只能重试。被静默排除成员的离开记录被有界环挤掉时，以当前非 degraded 视图的确认时刻为起点 |
| 联系不上但仍在视图里 | 只能重试同一个 ask |
| 对端可能已经执行（`AskError::may_have_executed`） | 判未清除并放弃本轮，重试换不来更强的结论 |

4. 全部前任清除后，再等到与步骤 1 相同的 `ready_at()` 锚点之后满一个接管跨度，即 max(进程就绪时刻, 最近一次开始持有租约的时刻) 起算，租约失效后重新续约会重置起点（覆盖启动前就已离开、本进程从未见过的前任）；且 `(视图 epoch, 租约代次)` 未变，才把该 key 标记为该代次下的 `Cleared`。任一维度变化则本轮结果作废（`stale`），超过一个接管跨度未完成则放弃（`timeout`）；下一次调用重新发起。等待期间每次醒来都重算锚点，因此中途发生的租约失效会立刻把等待延长而不是提前放行。
5. `Cleared` 只对同一 `(epoch, 租约代次)` 有效且只放行一次。

前任收到 release 请求时按自己的视图判定，请求方取 Fabric 会话认证的 `NodeId`；没有 slot 不等于不是 owner：

| 前任状态 | 应答 |
|---|---|
| 运行中，没有 slot，复核视图后仍判定自己是 `Local` owner | `Retained`（未冷激活但仍应持有归属） |
| 运行中，没有 slot，视图已不认为自己是 owner（`Foreign`、`Degraded`、`LeaseExpired`、`Bootstrapping`），复核之后再查一次仍没有 slot | `Absent`。首次查表与复核之间按旧视图插入的 slot 由第二次查表发现，复核之后的插入必须通过对同一份或更新视图的归属校验 |
| 运行中，有 slot，复核视图后仍是 owner | `Retained` |
| 运行中，有 slot，视图判定的 owner（`Foreign(owner)`）正是请求方 | 触发 `Relocated` 停用，`release_timeout` 内完成回 `Released`，未完成回 `Busy` |
| 运行中，有 slot，视图判定的 owner 是其他节点，或视图处于 `Degraded`、`LeaseExpired`、`Bootstrapping`，或缺少请求方身份 | `Retained`。持有组 PSK 的非接任者不能停用实体；视图滞后时接任者按退避重试，前任租约到期后 teardown 离表，之后改回 `Absent` |
| `begin_drain` 之后、`drain` 之前，有 slot | 已激活实体仍在服务，照常按视图回 `Retained` |
| `begin_drain` 之后，没有 slot | 直接回 `Absent`，不再看视图：watch loop 已停、视图冻结在「自己是 owner」，而 `route()` 在分片写锁内复核的准入标志只会由真变假，本机不会再冷激活 |
| `drain` 之后，slot 正在以 `Shutdown` 停用 | 等它在 `release_timeout` 内离表后回 `Released`，未完成回 `Busy` |
| 请求帧解不开 | `Busy`（不知道问的是哪个实体，不能回 `Absent`）；kind 未注册的请求回 `Absent` |

接任者要等 gossip 带来本机撤销的 `resident_hosting`、自己的 watch loop 下一次续约并发布新视图之后才会发起握手，而 facade 在 plugin shutdown 阶段最先执行 Mailbox shutdown、关闭 `HandlerSlot`，此后到达的 release 不再被回答，在 admission 回 `Closed`。所以 Resident 的 `drain` 在实体全部停用之后还要等交接：轮询 `FabricHandle::resident_peers_adopted`，直到每个 Resident 候选对端经放置探针发布的视图指纹都与本机撤销 hosting 后的视图一致，再停留 `2 × lease_renew_interval + release_timeout` 答复接任者的握手；这段等待以 `departed_hold` 与 drain 剩余预算（扣除 abort join 预留，再给其后收尾的 Event、Presence 留出总窗口的 10%、至少 250ms）中较小者为上限，没有其他 hosting 对端时立即结束，采纳或停留任一段被上限截短都记 warn，接任者对本机退化为 `lease_wait`。从未以接纳中且 hosting 的身份进入过候选集的进程（`residents.hosting.enabled=false`，或启动失败回滚）没有接任者需要交接，不做这段等待。优雅停机因此只需一次握手往返就能交接，不退化成崩溃时的 `lease_wait`；停留结束后才被路由到的冷 key 仍按 `lease_wait` 放行。

四种应答都携带前任当前的 fence 高水位，接管方在激活前吸收它。接管方每次 release ask 的截止取接管跨度剩余时间与 `call_timeout` 中较小者，`validate()` 要求 `release_timeout` 严格小于这两者。前任等满 `release_timeout` 后的 `Busy` 只在剩余接管跨度大于 `release_timeout` 时先于 ask 超时到达，走上表的退避重试；剩余跨度不足时 ask 先超时，按「可能已执行」判未清除并放弃本轮。下文的最后探测时刻保证最后一次探测仍留足 `release_timeout`。这个时序要求 release 一到就开始执行：`KIND_RESIDENT_RELEASE` 是 Fabric 的控制面 ask，不与业务 call 共用每 session 24 个入站 handler 额度、也不排在它们之后，而是取每 session 4 个的独立额度，取不到时立即回 Fabric `Busy`，接管方按背压退避重试；慢实体占满业务额度时握手因此仍得到 `Busy` 或明确结论，不会超时成 Uncertain。

同时进行中的握手 key 数以 `residents.capacity.instances` 为界，超出直接 `Busy`。每个 in-flight 条目带一个接管跨度长度的 TTL，由租约 tick 周期清扫，因此放弃或超时的握手不会永久占用预算。

单个 key 向多个前任的探测另有并发上限 `residents.placement.claim_concurrency`：任意时刻在途的前任探测不超过该值，任一前任未清除即短路，不再等其余结果。一次再平衡会让大量 key 同时冷激活，每个 key 又向全部前任扇出，无上限并发会直接打爆对端的 peer credit，握手集体退化成背压。

前任回 `Retained`、`Busy` 或背压（对端过载，`AskError::is_backpressure`）时在同一个前任上退避重试：退避从 120ms 起按指数增长，基数以接管跨度的四分之一与 1 秒中较小者为上限（接管跨度不短于 4 秒，合法配置下即 1 秒），并叠加半程抖动，实际等待落在基数的 50% 到 100% 之间；前任合法 Retained 数秒后才让出时，下一次探测至多再晚 1 秒。每个 key 对每个前任有一个最后探测时刻：截止时刻减 `release_timeout`，再按同一熵源提前退避上限的 50% 到 100%；会越过这个时刻的退避改在那一刻醒来，最后一次探测因此至少留足 `release_timeout` 等前任停用完回答；被截到截止时刻的退避醒来即判 `timeout`，不再探测。

抖动的熵源是 key 的放置 digest、前任 `NodeId` 与本轮握手序号，不用随机数；同一次再平衡唤醒的、指向同一前任的一批 key 因此各自错开，最后一次探测也不在同一刻打向前任，重试节奏不可复现。仍在视图里却联系不上的前任不进它的 handler，按固定 120ms 重试。背压既不是「前任仍持有 key」也不是「前任已清干净」的证据，所以它既不算清除，也不退化为等租约过期。

`KIND_RESIDENT_RELEASE` 的应答结构是 `{outcome, fence}`。这是不兼容的 wire 变更：集群内不能同时运行携带 fence 与不携带 fence 的两种 binary，滚动升级必须整批替换。

## 7. 容错边界

- 进程 crash：chitchat failure detector（`fabric.detector.phi_threshold` 默认 8，`fabric.detector.gossip_interval` 默认 `500ms`）把它移出 membership；新 owner 通过 lease_wait 或 release 握手接管。crash 前未落盘的状态丢失。一个租约内反复 SIGKILL 并以同一身份重启的再平衡风暴由 `kxed-resident-orchestrator storm`（R13）证明归属唯一、`activate` 从存储重建、账本不重复；seeds 全部不可达的冷启动进程凑不齐 quorum，调用返回 `Unavailable`，seed 可达后汇合恢复，由 `cold-start`（R0b）证明，见 [BENCH 第 3.5 节](BENCH.md#35-resident-多进程门禁)。
- 进程冻结（SIGSTOP、GC 停顿，以及第 3.3 节所述墙钟可检测的整机挂起）：租约在 `lease_duration` 内过期，冻结期间零服务；恢复后 actor 在开始 `activate` 之前、在每次执行 `handle` 或 `tick` 之前复核归属（`OwnershipToken` 加租约代次），`activate` 或 `tick` 执行期间租约到期同样打断它；已经排进 inbox 的调用因此被拒成 `Unavailable` 而不是用陈旧内存状态执行，已激活的实体以 `Relocated` 停用，未完成的激活计入 `kxed_resident_activate_total{outcome="interrupted"}` 且不调用 `deactivate`，再按恢复后的视图重新放置；`Relocated` 退出仍执行 `deactivate`，它的写入由 `fence` CAS 兜底。冻结前已经开始执行的 `handle` 不被打断：恢复后它在 `call_timeout` 内继续执行，期间可能与别处新激活的实例同时运行，它的写入由 `is_lost()` 自检与 `fence` CAS 拒绝，冻结期间尚未开始的回调不会与新实例并存执行。
- 少数派分区：degraded，新调用与已激活实体的调用一律 `Unavailable`：`locate_existing` 命中 `view.is_degraded()` 就返回 `Degraded`，已激活实体不再接受任何调用，但也不被主动停用。degraded 期间租约停止刷新，一旦按 `residents.placement.lease_duration` 失效，watch loop 在下一轮 tick 立即把本机全部已激活实体整体标记 `Relocated` 并等待停用完成，不等分区恢复、不逐个实体单独判定，回收判定排在 degraded 早退之前。`IDLE_TIMEOUT` 独立计时，可能先于租约失效单独触发某个实体的停用。
- 多数派：少数派的 gossip 同样到不了多数派时，多数派把它移出 membership，继续放置并在少数派上的旧实例仍驻留时激活新实例；两边不会同时处理调用，但旧实例进行中的 `handle` 不被抢占。存储层的 compare-and-set 加 `fence()` 是防止旧实例晚到写入的最后一道防线，前提是新实例的 `activate` 已按第 3 节先做过一次 fencing 写；SQL 上的完整写法见 [`examples/resident-sql`](../examples/resident-sql/README.md)。
- 只断 Fabric session 而 gossip 仍可达，或只断被隔离进程的入站方向（它发出的 gossip 仍到达多数派）：被隔离进程仍在多数派的 gossip membership 里。它收不到推送，约 3 秒后 degraded 并按租约回收实体。多数派在它沉默满 15 秒后各自报告，报告数达到 quorum 时经 gossip 传播把它移出候选集并重新放置；接管方按第 6 节把它当作仍可能持有 key 的前任，默认配置下再等本机在非 degraded 视图里确认排除后的 7.5 秒。在此之前该进程名下的 key 一律 `Unavailable` 或 `Timeout`，`kxed_fabric_placement_silent_peers` 大于 0；排除之后 `kxed_fabric_placement_excluded_peers` 大于 0。分区恢复后推送以不超过 1 秒的间隔连续到达 3 秒报告撤销，它重新进入候选集。一个进程只与部分成员失联、报告数不足 quorum 时它留在候选集里，从失联成员发起的调用不可用，这属于间接连通分区，行为见第 5.2 节。
- 时钟偏斜：`fence()` 的跨节点单调性在跳过 release 握手的接管路径上依赖「接管方激活秒 > 前任激活秒」。集群时钟偏斜超过一个 takeover window 时该前提不成立，旧 owner 的晚到写入可能挤掉新 owner。这是 fence 合同唯一的外部依赖，见第 3.2 节。
- 网络分区的多进程证据是 `kxed-resident-orchestrator` 的 R10：docker 放置下 3 个进程分别切断 TCP session、UDP gossip、两者、单向入站与只丢被隔离进程发出的 gossip，账本没有重复执行，五个场景多数派都在窗口内接管且接管之后被隔离进程不再执行调用，经静默排除的两个场景接管不早于 15 秒；除只丢出向的场景外，探针 TTL 之后两侧不同时成立 agreement（见第 10 节）。间接连通分区由同一 harness 的 R11 注入：取 owner A、bridge B 与第三个进程 C，只切断 A 与 C 之间两个方向的 TCP 与 gossip，窗口 30 秒，判据同 R10 的安全性判据（账本无回退、重复或跳号，接管后旧 owner 不再执行），可用性只作 INFO。docker 放置的当前结果见[故障矩阵的网络分区表](FAULT-MATRIX.md#网络分区)；多机 ssh 放置（`KXED_BENCH_SSH_NETFILTER=1`）最近一次是 `e3868034` 在 AWS 参考环境 3 台物理测试机上的运行，R10 五种分区与 R11 都 3/3 PASS，见 [2026-10-07 AWS 记录](verification/2026-10-07-aws-e386.md#resident-r0-r11-与多机网络分区c7b)，此后的 revision 在多机上是 UNKNOWN，见[当前性能结果的未测项](PERFORMANCE.md#5-未测或已过期的项)。
- `fabric.placement.quorum` 配得不是活节点数的多数派时，对称分区两侧可以同时成立 agreement 并各自激活同一实体。运行期信号是按高水位判定的 `kxed_fabric_placement_quorum_undersized`；按当前活节点数判定并持续 30 秒后，放置面另以 `quorum_undersized` degraded fail-closed，两个口径的差异见第 5.3 节。配置了 `fabric.placement.expected_nodes` 时这条错误在启动期就被拒绝：quorum 必须是声明规模的严格多数派。
- push 与 broadcast 不带 fence：它们是无序、无补偿的尽力投递，不查询 `PlacementView` 或 `ResidentCtx::fence`。归属迁移期间旧 owner 的 `deactivate` 与新 owner 的 `activate` 可以各自向持有连接的进程 push，两批帧经不同 mesh session 到达，顺序不确定。需要顺序或去重的业务必须在 payload 内自带单调序号。

## 8. 配置

`residents.*` 与 `fabric.placement.*` 的键名、环境变量、默认值与单字段范围只在 [配置参考](CONFIGURATION.md#配置键) 维护一份。本节列出跨字段约束，它们决定第 3 节与第 6 节的时序推理是否成立：

| 约束 | 违反时 | 原因 |
|---|---|---|
| `deactivate_timeout` 不大于 `call_timeout` | 启动失败 | drain 预算按两者之和切分（第 3 节） |
| `lease_duration >= 4 × lease_renew_interval` | 启动失败 | 租约在失效前至少有 3 次续约机会 |
| `release_timeout` 小于 `call_timeout` 与接管跨度 | 启动失败 | 最后一次 release 探测要在截止前留足 `release_timeout`（第 6 节） |
| `lease_duration + claim_grace` 不短于不握手下界时，sweep 撤销时限 + `call_timeout` + `deactivate_timeout` 小于接管跨度 | 启动失败，规则为 `HandshakeSkipCoverage` | 跳过握手的接管必须晚于健康前任停用完毕（第 6 节步骤 1） |
| `call_timeout + deactivate_timeout` 不超过 9s 600ms | 启动失败 | 停机窗口 12 秒扣掉调度余量与 abort 后 join 各一成，超出时 drain 中的 `deactivate` 必然被截断 |
| `call_retry.max_backoff` 不小于 `call_retry.initial_backoff` | 启动失败 | 指数退避的上下界 |
| `fabric.seeds` 非空时 quorum（显式值或 `expected_nodes / 2 + 1`）`>= 2`，两项都没给时启动失败；为空时等于 1；显式 quorum 与 `expected_nodes` 同时给出时 `quorum * 2 > expected_nodes` 且 `quorum <= expected_nodes` | 启动失败 | 少数派不能自认 owner（第 5.2 节） |

除停机窗口与 `fabric.placement.*` 两行外，其余约束由 `ResidentSettings::validate` 执行，失败返回结构化的 `ResidentSettingsError { field, rule }`，`rule` 是 `ResidentSettingRule`（`Range`、`NotAbove`、`Below`、`NotBelow`、`AtLeastFourTimes`、`HandshakeSkipCoverage`），界限用 `ResidentSettingBound`（`Count` 或 `Duration`）表示，错误不回显配置值。`ResidentPlugin::build` 与直接构造运行期的 `ResidentService::new` 都执行这项校验，后者返回 `Result<ResidentService, ResidentSettingsError>`。facade 在此之外校验停机窗口，并把 `field` 改写成 `residents.*` 公开键，例如 `config section residents: residents.placement.lease_duration must be at least 4 times residents.placement.lease_renew_interval`。

集群内各进程的 `residents.placement.*` 必须一致，异构配置下第 6 节跳过握手的推理不成立；这些键与 `residents.call_timeout`、`residents.capacity.instances`、`fabric.placement.quorum`、`fabric.placement.expected_nodes` 都是[集群一致键](CONFIGURATION.md#集群一致键)，运行中与某个成员不同时 `kxed_fabric_cluster_consistent_mismatch_total` 持续增长并触发告警 `KxedFabricClusterConsistentMismatched`。

部署资产只写 `fabric.placement.expected_nodes`，不写 quorum：compose `split` 两进程为 `2`（quorum 2）；k8s `app` 三副本为 `3`（quorum 2），`split` 四副本为 `4`（quorum 3）；EC2 各 env 文件按实例数写；rollback overlay 单副本清空 seeds。`tests/deploy/static.sh` 拒绝清单里出现 `KXED__FABRIC__PLACEMENT__QUORUM`，`cargo xtask ec2-env-contract` 与 `cargo xtask kustomize-contract` 用与框架同一规则推出的 quorum 校验滚动不变量与多数派。

承载 Resident 的进程首次 `/readyz` 200 至少要等 gossip 汇合加一个接管跨度（默认 7.5 秒，第 5.3 节）。Kubernetes 的 readinessProbe 在首次成功之前失败不计次，参考清单的阈值不需要为此调大；各部署的写法见 [部署指南](../deploy/README.md)。

## 9. 指标

| 指标 | 类型 | 标签 |
|---|---|---|
| `kxed_resident_instances`、`kxed_resident_instance_limit` | gauge | |
| `kxed_resident_mailbox_depth` | gauge | 本机全部在册实体 mailbox 中已投递、actor 尚未取走的消息数之和，抓取时按 slot 求和；`ResidentMetricsSnapshot::mailbox_depth` 读同一个值 |
| `kxed_resident_mailbox_bytes` | gauge | 当前被排队与处理中消息占用的邮箱字节预算，口径与 `residents.capacity.mailbox_bytes` 的计费相同；空闲时回到 0，持续不回落说明许可证泄漏。`ResidentMetricsSnapshot::mailbox_bytes` 读同一个值 |
| `kxed_resident_activate_total` | counter | `outcome` = ok/business/panic/timeout/interrupted，`interrupted` 是 `activate` 未开始或未返回时收到让出、关停或租约失效 |
| `kxed_resident_activate_reject_total` | counter | `reason` = capacity/degraded/stale/draining/lease_expired，`draining` 是 `begin_drain` 之后拒绝的冷激活，`lease_expired` 是本机租约失效时拒绝的冷激活；等待接管握手的冷激活不计入，见 `kxed_placement_claim_total` |
| `kxed_resident_deactivate_total` | counter | `reason` = idle/relocated/stopped/shutdown/superseded/interrupted |
| `kxed_resident_deactivate_force_total` | counter | `deactivate` 超过 `deactivate_timeout` 被 abort 的次数 |
| `kxed_resident_deactivate_panic_total` | counter | `deactivate` panic 的次数 |
| `kxed_resident_call_total` | counter | `outcome` = ok/business/activate/unavailable/busy/timeout/too_large/codec/superseded/closed/panic/not_registered/interrupted/reply_undeliverable，记在调用方进程 |
| `kxed_resident_handle_total` | counter | `source` = call/notify，`outcome` = ok/business/timeout/panic/too_large/codec，记在执行 handler 的 owner 进程；notify 的业务错误、超时与 panic 只在这里可见 |
| `kxed_resident_mailbox_reject_total` | counter | `reason` = full/closed/bytes/remote_calls |
| `kxed_resident_mailbox_drop_total` | counter | |
| `kxed_resident_notify_forward_total` | counter | |
| `kxed_resident_notify_drop_total` | counter | `reason` = relocated/unavailable/codec/unregistered/mailbox/forward_failed/bootstrapping/capacity，`capacity` 是 notify 派生任务预算已满，或本机冷激活时实例数、id 字节预算、握手占位已满；接收侧丢弃不回传给发送方，发送方的 `Ok` 只表示传输层已收下 |
| `kxed_resident_supersede_total`、`kxed_resident_redirect_total` | counter | |
| `kxed_resident_call_retry_total` | counter | 框架在 `Unavailable`/`Busy` 上真正发生的重试次数；一次调用重试多次就记多次，与 `kxed_resident_call_total` 之比是每次调用的平均重试次数，可以超过 1 |
| `kxed_resident_call_from_event_total` | counter | 在 `every_process` 订阅（`ExecutionOrigin::EventHandler`）里发起的 `call`/`call_until`/`notify` 次数，也包括 `every_process` 订阅里 `emit` 触发的缺省订阅；其余缺省订阅与全部 `durable` 订阅不计，见第 4 节 |
| `kxed_resident_call_abandon_total` | counter | Call 出队时调用方已放弃等待（本地调用方截止时间已过，或远端 owner 的入站等待已到期），因此没有交给 handler 的次数，记在 owner 进程；见第 4 节 |
| `kxed_resident_tick_total`、`kxed_resident_tick_error_total` | counter | tick 调用次数与其中失败（业务 `Err` 或 panic）次数，tick 结束后计数 |
| `kxed_resident_tick_in_flight` | gauge | 本机正在执行的 tick 数；tick 持续不归零而 `kxed_resident_tick_total` 不再增长，说明有 tick 卡住并挡住了对应实体的调用，见第 3.1 节 |
| `kxed_resident_tick_seconds_total` | counter | 全部 tick 的累计执行秒数，含被让出、关停或归属失效取消的 tick；与 `kxed_resident_tick_total` 的增量之比是平均单次耗时 |
| `kxed_resident_activate_in_flight`、`kxed_resident_deactivate_in_flight` | gauge | 本机正在执行的 `activate` 与 `deactivate` 数 |
| `kxed_resident_activate_seconds_total`、`kxed_resident_deactivate_seconds_total` | counter | `activate` 与 `deactivate` 的累计执行秒数，含超时、panic 与被打断的回调；与 `kxed_resident_activate_total`、`kxed_resident_deactivate_total` 的增量之比是平均单次耗时，慢但成功的回调只在这里可见 |
| `kxed_resident_handle_in_flight` | gauge | `source` = call/notify，本机正在执行的 handler 数，记在 owner 进程 |
| `kxed_resident_handle_seconds_total` | counter | `source` = call/notify，handler 的累计执行秒数，含超时与 panic，不含 reply 编码检查；与 `kxed_resident_handle_total` 同一 `source` 的增量之比是平均单次耗时 |
| `kxed_resident_release_total` | counter | `outcome` = released/retained/absent/busy |
| `kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded` | gauge | |
| `kxed_placement_degraded_reason` | gauge | `reason` = empty/over_limit/quorum/quorum_undersized |
| `kxed_placement_quorum_agreeing_members`、`kxed_placement_quorum_size` | gauge | 认同本机放置视图的成员数；放置不降级所需的认同成员数 |
| `kxed_placement_lease_expire_total` | counter | 按判定计数：租约失效期间每次放置判定（冷激活与已激活实体的调用）各记一次，不是租约失效的次数；失效次数看 `kxed_placement_lease_teardown_total` |
| `kxed_placement_lease_teardown_total` | counter | 租约失效后视图恢复时的全量回收次数 |
| `kxed_placement_left_at_evict_total` | counter | 离开视图的前任记录被窗口挤掉的累计次数；被挤掉的前任不进握手目标集，这是一条 fail-open 路径 |
| `kxed_placement_fence_skew_total` | counter | 本机墙钟落在一个已知 fence 的秒基数之后的累计次数 |
| `kxed_placement_fence_skew_max_seconds` | gauge | 观察到的最大落后秒数；非零表示第 3.2 节的时钟前提正在被破坏 |
| `kxed_placement_primed` | gauge | 1 表示本进程已经算出过第一份放置视图，0 表示仍在 bootstrapping；没有放置面的进程（未声明 Resident 或未加入集群）恒为 1 |
| `kxed_placement_takeover_settled` | gauge | 1 表示第 6 节第 4 步的 `ready_at()` 锚点之后已满一个接管跨度、视图健康且租约有效，冷激活只剩前任 release 握手；0 表示门控仍在等待、视图 degraded 或租约失效。watch loop 每次 tick 采样，翻为 1 至多比门控晚一个 `lease_renew_interval`，不会早于门控。`fabric.seeds` 为空且没见过远端成员的进程、不发布 `resident_hosting` 的进程与未声明 Resident 的进程恒为 1 |
| `kxed_placement_unstable_identity` | gauge | `seeds` 非空但未显式配置 `fabric.node_id` 与 `fabric.generation`；对应日志是 info，告警以这个 gauge 为准 |
| `kxed_placement_readiness` | gauge | 1 表示放置面按 readiness 计为可用；0 表示本进程 `resident_hosting=true` 且连续 degraded 超过 30 秒 |
| `kxed_placement_claim_total` | counter | `outcome` = skipped/released/absent/retained/lease_wait/timeout/stale/backpressure，计数粒度见下文 |

`kxed_placement_claim_total` 的各 `outcome` 计数粒度不同，不能把全部 outcome 相加当作分母。`skipped` 每次跳过握手的冷激活记一次；`released`、`absent`、`retained`、`backpressure` 每个 release 应答记一次，同一前任的每次重试都会再记；`lease_wait` 每个按等租约判为清除的前任记一次；`timeout` 与 `stale` 每轮握手记一次，`timeout` 也包括对端可能已执行而放弃的一轮。背压占比只在 `released|absent|retained|backpressure` 之内计算。`claim_concurrency` 是单个 key 的在途探测上限，本机排队等待这个上限没有单独的指标。

owner 进程在以下情况写日志，字段带 Resident 名 `resident`，handler 相关的另带 `source`：handler panic 与 activate panic 写 error；handler 超过 `call_timeout` 被取消、notify 的 handler 返回 `Err`、reply 或业务错误超过 `MAX_ENCODED_REPLY_BYTES` 或编码失败、activate 超时或返回 `Err`、`deactivate` 超过 `deactivate_timeout` 被取消写 warn；`deactivate` panic 写 error，tick 返回 `Err` 写 warn、panic 写 error。call 的业务错误已交给调用方，不写日志；activate 被让出或关停打断属于正常交接，只计入 `interrupted`。这些日志按 Resident 名与事件类别（activate 失败、handler panic、handler 超时、reply 编码失败、notify 业务错误、tick 错误、tick panic、deactivate panic、deactivate 超时）每 10 秒至多放行一条，窗口内其余的条数计入下一条的 `suppressed` 字段；精确次数以对应的计数器为准。

上表全部 family 都输出 `# HELP`，文本来源是 `capabilities/resident/src/metrics/help.rs`。`ResidentService::metrics_snapshot()` 与 `placement_metrics_snapshot()` 提供同一份计数的类型化视图，供测试与 host 做值断言。`kxed_placement_readiness` 例外：它由 facade runtime 渲染，因为放置面是否计入 readiness 是 host 的判定而不是 `kxed-resident` 的内部状态。

## 10. 容量与验证

| 项 | 上限 |
|---|---:|
| 活进程 | 32 |
| 每进程激活实体 | `residents.capacity.instances` |
| 进行中的接管握手 key | `residents.capacity.instances`，每条带一个接管跨度的 TTL |
| 入站 notify 派生任务（转发与等 primed） | `residents.capacity.instances`，许可随任务持有到结束，满则丢弃并计 `reason="capacity"` |
| 每轮差分 sweep | 256，跨 tick 连续轮转直到覆盖全部激活实体；整轮 O(n log n)（每轮开始给快照排序），轮内快照最多 `residents.capacity.instances` 个 key |
| 单个 key 同时探测的前任数 | `residents.placement.claim_concurrency` |
| wire payload | `kxed_fabric::MAX_PAYLOAD` |
| `ResidentId` | `MAX_RESIDENT_ID_BYTES` |

验证资产：

- `crates/fabric`：quorum 判定、投影指纹忽略负载只跟踪放置事实、两个真实进程收敛到同一指纹、`AskError::Interrupted` 与发送前拒绝的区分。
- `capabilities/resident`：fence 的进程内单调与前任高水位吸收、接管门控的纳秒级边界、前任集合、握手 `(epoch, 租约代次)` 绑定与 stale、takeover window 的 1 秒下限、跳过握手对 window 覆盖探针 TTL 的前提、跳过握手时超时与接管跨度的配置交叉校验、墙钟检测整机挂起后的租约失效、租约失效后已排队调用的拒绝、`activate` 被关停或让出打断及排队 Call 交回 `Unavailable`、`activate` 超过 `activate_timeout` 时本地排队调用与远端调用方都收到 `Timeout`、卡住的 future 被丢弃且下一次调用以更大的 fence 重新激活、执行中的 tick 被关停、让出或租约按时钟到期打断、notify 派生任务预算、drain 预算耗尽后的 abort 与 join 以及 plugin shutdown 返回前 actor future 已析构；真实 gossip 上的 release 握手、单次 notify 等到握手清除并激活冷 key、notify 单跳转发与丢弃计数、租约失效后的全量回收、差分 sweep 的跨 tick 轮转、wire round-trip、配置 fail-closed、hosting 与 `tasks.execution` 的交叉 fail-closed。
- `crates/kxed`：facade 编译面、`residents` 配置 section、显式内存 Cron owner 在 quorum 未成立时返回 `Unavailable`、放置面持续 degraded 后 `/readyz` 与 `kxed_placement_readiness` 的翻转、接管门控首次放行前 `/readyz` 为 503 及放行后的锁存。`cargo xtask rooms-cluster` 在真实进程上证明全部 `/readyz` 200 时门控已放行，SIGSTOP 与 SIGKILL 后房间迁移且落账不重。
- 多进程 harness `kxed-resident-orchestrator`（`benchmark/`，门禁表见 `BENCH.md` 第 3.5 节）：3 个真实进程上的稳态单 owner、SIGSTOP 接管、SIGCONT 恢复后的残留回收与重新握手、SIGKILL 接管、SIGTERM 清退，以全局计数账本断言不回退不重复，并断言同一 key 的每次接管 fence 严格递增；该 harness 开启 `fabric.psk`。docker 放置与多机 ssh 放置下另注入 5 种网络分区（R10）与不可传递分区（R11），多机结果见第 7 节。`rolling` 子命令（R12）用不设 `fabric.node_id` 的 3 个进程，在 6 个 key 持续调用期间逐个 SIGTERM 原进程并在同一槽位以新身份替换，逐 key 断言计数连续、换 owner 时 fence 严格上升、全部替换后只有新进程执行调用。
- `examples/resident-sql`：`activate` 与 `handle` 依赖的 PostgreSQL 或 MySQL 停机、冻结与黑洞期间调用有界返回文档化的 503 或 504，故障解除后不重启即恢复，恢复后的激活 fence 严格大于故障前，带故障前 fence 的写入被 CAS 拒绝。
