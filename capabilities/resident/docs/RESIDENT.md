# Resident

`kxed-resident` 提供有状态长期实体（Resident）：集群内每个 `(NAME, ResidentId)` 在任意时刻至多在一个进程上处于激活状态，同一实体的消息处理严格串行。归属由放置视图上的 Rendezvous Hashing（HRW）实时计算，不存储归属表也不复制内存；`N=1` 走本机快路径，`N>1` 用同一套 API 在成员变化时将归属迁往新节点。

> [!NOTE]
> Fabric 底座提供两套放置内核：HRW 用于可从外部存储重建的单例实体 Resident；Pinned 放置用于绑定特定节点的临时会话（如 Livecell，见 [`LIVECELL.md`](../../../plugins/livecell/engine/docs/LIVECELL.md)）。Resident 不做跨节点内存同步，新 owner 一律经 `activate` 从业务存储重建，停用或迁移时在 `deactivate` 内按 `ctx.fence()` 条件落盘。

```mermaid
flowchart LR
    caller["调用方 ctx.resident::<R>(id)"] --> hrw["按放置视图 HRW 现算唯一 owner"]
    hrw --> gate["冷激活：接管门控 + activate 从存储重建并抬高 fence"]
    gate --> loop["Actor 邮箱串行执行 handle 与周期 tick"]
    loop --> deact["空闲 / 迁移 / 停机：deactivate 携带同一 fence 落盘回收"]
```

## 1. 公开面与边界

| 类型 | 归属 | 职责与用法 |
|---|---|---|
| `Resident` trait | 业务实现 | 定义 `activate`、`tick`、`deactivate` 生命周期回调与声明常量 |
| `ResidentCtx` | 框架传入 | 提供 `id()`、`name()`、`fence()`、`ownership()`、`stop()`、`supersede()`、`is_stopping()`，以及与其他上下文同形的 `state`、`require_state`、`config` 与 `app()`（不带请求身份的 `&AppCtx`） |
| `ResidentRef<R>` | 业务持有 | 经 `ctx.resident::<R>(id)`（`AppCtxResidents`）零失败获取，提供 `call`、`call_until`、`notify`、`stop`，可 clone 与跨 `.await` 持有（位于 `kxed::resident` 模块） |
| `ResidentId` | 框架构造 | 非空，上限 `MAX_RESIDENT_ID_BYTES`（256 字节）；非法 id 推迟到调用时返回 400 `ResidentCallError::InvalidId`（code `resident_invalid_id`） |
| `ResidentPlugin` / `ResidentSettings` | 运行时组装 | facade 默认自动接入；底层组装显式注册 |
| `ResidentCallError<E>` / `ResidentError` | 框架返回 | 调用期与服务期错误枚举，映射见[第 4 节](#4-调用语义) |

类型封装、依赖读取与启动屏障约束如下：

- **内部概念隐藏**：公开签名只暴露 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型，`NodeId`、`Dest`、`FabricHandle`、generation 与租约门控均不进入 `kxed::prelude`。
- **错误非穷尽性**：`ResidentCallError`、`ResidentError`、`ResidentRegistrationError`、`ResidentIdError`、`WireError`、`ResidentSettingsError` 与 `ResidentSettingRule` 全部标注 `#[non_exhaustive]`。
- **`state` 读取口径**：业务上下文（`AppCtx`、`ResidentCtx`、`TaskCtx`、`MapCtx`、`ReduceCtx`）上 `require_state` 缺失返回 500 `state_not_registered`；Plugin 生命周期上下文（`PluginBuild`、`PluginRun`、`PluginStop`）上缺失直接令启动失败。
- **统一入口与启动屏障**：获取句柄唯一入口为 `AppCtxResidents::resident::<R>(id)`（未装或已关服务调用时返回 `ResidentCallError::Closed`），实体内可直接通过 `ctx` 提 Task、发 Event 或调 `push`。全图启动提交前，本地与远端调用统一返回 `Unavailable`。

## 2. 声明

在 `impl Resident for Type` 上写 `#[resident(...)]`（只放生命周期方法），每种消息定义为独立结构体并各自实现带 `#[handles]` 的 `Handles<M>`：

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

强类型调用与编译期检查规则如下：

- **按消息类型直返应答**：`call(Score(3)).await` 直接返回 `u64`（`call` / `call_until` 返回 `ResidentCallFuture<'_, R, Reply>`，`notify` 返回 `ResidentNotifyFuture<'_, R>`，调用时同步编码、`.await` 时发送；传入 `spawn` 前先克隆 `ResidentRef`；消息与应答须实现 `Serialize + DeserializeOwned`）。
- **漏写属性编译拦截**：`ResidentMessage<R>` 与 `HandlesAttribute<M>` 仅由宏在 `kxed::__private` 生成。漏写 `#[handles]` 报 E0277 `` `impl Handles<M> for T` is missing `#[kxed::handles]` ``，未实现对应消息报 E0277 `` `T` does not handle `M` ``；旧参数 `messages`、`call`、`reply`、`kind` 直接编译失败。

`#[resident(...)]` 支持的可选参数如下：

| 参数 | 必填 | 缺省值与约束 |
|---|---:|---|
| `max_call`、`max_reply` | 否 | 编码后字节上限，省略取协议上限 `MAX_RESIDENT_MESSAGE_BYTES`（65024，即 `kxed_fabric::MAX_PAYLOAD - WIRE_HEADER_RESERVE`，预留 512 字节帧头）；显式值仅用于收紧（`1..=65024`） |
| `error` | 否 | 全部消息共用的业务错误类型（须 `Serialize + DeserializeOwned + Clone`）；省略时从 `async fn activate` 的 `Result<Self, E>` 推断，含 `Self` 或非 `async fn` 时取 `AppErr` |
| `idle` | 否 | 空闲回收时长；`"0s"` 表示常驻直到迁移或停机排空；省略取 `IDLE_TIMEOUT_UNSET`，运行期沿用全局 `residents.idle_timeout` |
| `tick` | 否 | 周期回调间隔（如 `"5s"`）；省略取 `Duration::ZERO`，不注册定时器 |
| `name` | 否 | 跨进程稳定声明名（规则见 [SPEC 第 7.12 节](../../../docs/SPEC.md#712-跨进程名字与改名)）；泛型类型、复杂路径或非 ASCII 类型名必须显式指定 |

错误推断、名字键派生与滚动兼容规则如下：

- **禁用不可序列化的 `kxed::Result`**：`activate` 返回 `kxed::Result` 时编译失败并报 `` `Box<(dyn StdError + Send + std::marker::Sync + 'static)>` cannot be a Resident error ``。
- **wire 键校验**：`NAME` 决定放置哈希与 64 位 wire 键（`kxed_core::key_of`），消息名可用 `#[handles(name = "Name")]` 固定（见 [配置参考](../../../docs/CONFIGURATION.md#报告格式)）。启动期 `validate_residents` 对重名、键碰撞或越界上限直接拒绝启动。
- **CBOR 兼容**：未知消息名在冷激活前使 `call` 返回 `ResidentCallError::NotRegistered`、使 `notify` 丢弃并计 `kxed_resident_notify_drop_total{reason="codec"}`。新增字段加 `#[serde(default)]` 即可平滑升级（见 [SPEC 第 7.10 节](../../../docs/SPEC.md#710-载荷编码与兼容)，完整房间账本见 [`examples/full-backend/src/rooms/mod.rs`](../../../examples/full-backend/src/rooms/mod.rs) 与 [`ledger.rs`](../../../examples/full-backend/src/rooms/ledger.rs)）。

## 3. 生命周期

```mermaid
stateDiagram-v2
    [*] --> Absent
    Absent --> Activating: route 判定本机是 owner 且接管门控放行
    Activating --> Active
    Active --> Absent: Idle、Relocated、Stopped、Shutdown、Superseded 或 Interrupted，经 deactivate 回收
```

实体激活、邮箱预算、异常换代与乐观锁防护规则如下：

- **独占协程与双维邮箱预算**：每个激活实体独占一个 actor 协程与深度 `residents.capacity.mailbox` 的私有邮箱，全进程共享 `residents.capacity.mailbox_bytes` 字节预算（按编码长度加 128 字节槽位开销计费，满额返回 `Busy`）。冷激活依次预留「邮箱字节 -> 实例与 ID 名额 -> 接管门控」。
- **远端并发限流**：入站 `KIND_RESIDENT_CALL` 在单条 Session 的 24 个额度中至多占 16 个，单个实体同时在途的远端 `call` 至多 4 个（超限返回 `Busy` 并计 `kxed_resident_mailbox_reject_total{reason="remote_calls"}`），隔离慢实体。
- **激活失败与取消**：`activate` 返回 `Err`、超过 `residents.activate_timeout` 或 panic 时，同批排队调用分别收到 `Activate(E)`、`Timeout`、`Panic`；因停机或失去归属取消激活时不调 `deactivate`，排队调用收到 `Unavailable`。
- **处理超时或 panic 强制换代**：`handle` 超过 `call_timeout` 或 panic 时，立即以 `Interrupted` 销毁当前实例（排队调用退回 `Unavailable`，下次调用以更大 `fence` 重新 `activate`）。`deactivate(Interrupted, ..)` 只能清理外部句柄，切勿把半成品内存刷回存储（见 [`examples/resident-sql`](../../../examples/resident-sql/README.md#存储中断)）。
- **停用排空顺序**：停用先关闭邮箱退回未跑调用（`Superseded` 退回 `Superseded`，其余退回 `Unavailable`，Notify 计 `kxed_resident_mailbox_drop_total`），再在 `residents.deactivate_timeout` 内执行 `deactivate`。空闲到期传 `Idle`，调用 `ctx.stop()` 或本机 `ResidentRef::stop` 传 `Stopped`。
- **存储围栏 `ctx.fence()`**：每次激活拥有恒定的 64 位单调令牌。`activate` 必须先在存储上执行 `fence <= $fence` 条件更新并读回状态；影响行数为 0 说明已被新实例抢占，应立即调 `ctx.supersede()` 停用本实例。

进程停机分两阶段排空实体：

- **`begin_drain` 保活、`drain` 停用**：`begin_drain` 仅拒绝新的冷激活与接管，保留 `resident_hosting` 供上游在途请求继续访问已激活实体；进入 `drain` 后才撤销 `resident_hosting` 并以 `Shutdown` 停用全部实体，等待预算为 `min(call_timeout + deactivate_timeout + slice(0.1, 250ms), remaining - slice(0.1, 250ms))`：

| 停机收尾情形 | 框架处置行为 | 日志与退出信号 |
|---|---|---|
| 全部实体在预算内停用完毕 | 继续等待对端视图摘除本机并答复接任者 release 握手（见[第 6 节](#6-接管门控)） | 正常完成 |
| 等待预算耗尽 | 同步 abort 全部残余 actor 协程并在预留窗口内 join；未完项由 `CleanupBarrier::Shutdown` 二次兜底 | 写 warn；cleanup error 附剩余实体数与 join 状态 |
| 预算内停完，但有 `deactivate` 超时被取消或 panic | 内存状态可能未落盘，进程以非零退出码向发布系统报告异常 | cleanup error 记录异常收尾计数 |

- **停机拓扑约束**：`TaskPlugin` 与 `TransportPlugin` 均先于 `ResidentPlugin` 完成 drain，因此 `deactivate(Shutdown)` 内不可提交 Task（会收到 `Closed`，应直接写库），本机客户端连接也已关闭（告别帧应在自定义插件的 `begin_drain` 中发送，见 [DESIGN 第 19 节](../../../docs/DESIGN.md#19-退出设计)）。

内存缓冲由 `tick` 与 `deactivate` 共用同一个 `ctx.fence()` 条件落盘的标准写法如下：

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

声明 `#[kxed::resident(tick = "5s")]` 后，owner 按间隔调用 `tick(&mut self, &ctx)`：

- **串行免锁且不续空闲**：与 `handle` 在同一 `select!` 循环串行共享 `&mut self`；`tick` 不重置空闲计时，需要常驻必须显式配 `idle = "0s"`。
- **不截断与卡死诊断**：`tick` 不受 `call_timeout` 截断，执行期间会阻塞该实体的消息消费（已超时调用在出队时跳过并计 `kxed_resident_call_abandon_total`）。重活应交给 Task；若 `kxed_resident_tick_in_flight` 持续非零而 `kxed_resident_tick_total` 不涨，说明 `tick` 卡死（累计耗时见 `kxed_resident_tick_seconds_total`）。
- **错误不销毁实体**：`tick` 返回 `Err` 或 panic 仅递增 `kxed_resident_tick_error_total` 并写日志，不触发停用；归属丢失或停机时立即取消等待中的 `tick`，节流恢复后按 `MissedTickBehavior::Delay` 重算下一次，不补跑积压。

### 3.2 fence 的单调性

`fence` 高 32 位为激活时刻 Unix 秒，低 32 位为同秒自增序号。同进程内靠原子高水位 `max(当前秒基数, 高水位 + 1)` 递增，跨节点靠两条路径衔接：

- **握手路径吸收高水位**：前任在 `ResidentReleaseReply` 中附带自身高水位，接任方用 `fetch_max` 吸收。若前任秒基数领先本机墙钟超过 24 小时（86,400 秒），接任方拒绝吸收、递增 `kxed_placement_fence_skew_total` 并按未清除放弃握手（`claim_total{outcome="timeout"}`），防止异常时钟节点污染全集群。
- **免握手路径跨秒推进**：`lease_wait` 与稳定视图跳过握手时，门控等待窗口至少跨越 1 个整秒，保证新实例秒基数严格大于前任（前提是集群开启 NTP，时钟偏斜小于默认 4 秒的 takeover window）。单进程部署不等待，同秒内崩溃重启可能短暂遇到至多 1 秒的 CAS 拒绝。

#### 异常墙钟的排查与恢复

若某节点时钟曾大幅前跳并写入过存储（表现为 `kxed_placement_fence_skew_total`、`kxed_placement_fence_skew_max_seconds` 非零，日志出现带 `high_water` / `lead_secs` 的 error，业务报 503/409 CAS 拒绝），库中残留的大号 `F`（秒基数 `S = F >> 32`）需按以下四步安全恢复：

1. 暂停受影响实体的写入流量，隔离时钟异常节点并校准全集群 NTP（严禁人为拨快正常节点时钟去追异常值）。
2. 备份业务表，查询受影响表最大 `F` 算出 `S`（如 `SELECT id, fence FROM resident_counters`），并核查关联外部系统。
3. 确认旧异常进程彻底终止且无在途写入，等待真实墙钟自然越过 `S`（等待 `max(0, S + 1 - 当前秒)` 秒）后恢复服务。
4. 若前跳跨度过大无法等待，须在彻底隔离全部旧进程、完成数据备份后，在维护事务中将受影响行的 `fence` 重置为 `0` 再放开流量。

### 3.3 归属失效信号

已进入 `handle` 的代码不会因归属转移被强行 abort。除存储层 `fence` CAS 兜底外，持有长连接、自建定时器或执行纯内存读取的实体可通过 `ctx.ownership()`（`OwnershipToken`）主动收口：

- **非阻塞自检与异步监听**：`is_lost()` 按本地时钟零开销自检；`lost().await` 可放入 `tokio::select!` 监控自驱 I/O，一旦触发立即停止对外输出。
- **宿主机休眠墙钟兜底**：单调时钟在整机休眠期间停走，租约同时记录「续约墙钟 + `lease_duration` + 1 秒」截止线，任一时钟到期即判 `LeaseExpired` 回收实体。
- **虚拟机暂停（VM suspend）对端探针检测**：Hypervisor 冻结整虚机时本机双钟齐停，放置探针携带对端单调时钟并按 5 秒指数衰减累计领先量；任一对端领先达 `lease_duration / 2` 时立即撤销本机租约并计 `kxed_placement_clock_stall_total`（四节点 QEMU 暂停 6 秒实测 0..60ms 内撤销，见 [BENCH 第 3.5 节](../../../benchmark/docs/BENCH.md#35-resident-多进程门禁) R15；零陈旧读要求的业务仍需查库核对 `fence`）。
- **先撤信号再停用**：正常停用、租约失效回收、插件 drain/shutdown、激活失败及最后一个 `ResidentService` 析构前，都会先同步置位归属失效信号。

## 4. 调用语义

调用期限、排队过期跳过与发送前选路规则如下：

- **期限传递 `budget_ms`**：`call` 使用 `residents.call_timeout`，`call_until(message, Duration)` 指定相对超时（不足 1ms 直接返回 `Timeout` 不触发冷激活）。跨进程帧携带毫秒预算 `budget_ms`，owner 侧取它与 `activate_timeout + call_timeout` 的较小值，调用方超时自动发 `CancelAsk`。
- **过期调用出队即弃**：消息从邮箱取出时若调用方已超时放弃，actor 直接跳过并计 `kxed_resident_call_abandon_total`。收发两侧独立校验 `MAX_ENCODED_CALL_BYTES`；在 `every_process` 事件订阅中调 Resident 会放大 N 次并计 `kxed_resident_call_from_event_total`（见 [SPEC 第 7 节](../../../docs/SPEC.md#7-taskresult-dispatch-和-event)）。

发送前拒收或 owner 尚未执行 handler 时的重试分流如下：

| 拒收条件 | 框架处置策略 | 计入指标 |
|---|---|---|
| 收到 `NotOwner`，或发送前遇 `PeerDead` / `NoRoute` / `Closed`，且选路后本机视图 epoch 已更新 | 按新视图立即重选路由，最多 `residents.placement.max_redirects` 次，共享同一截止时间 | `kxed_resident_redirect_total` |
| 同上，但本机视图 epoch 未变 | 重选仍是同一节点，改为按 `Unavailable` 走[第 4.1 节](#41-框架级有界重试)退避重试，不扣重定向次数 | `kxed_resident_call_retry_total` |
| owner 侧接管握手未完、正在 drain、视图 degraded、租约过期或归属已陈旧 | owner 回复 `NotOwner`，调用方按上两行处理，避免在接管窗口内无间隔空转重发 | 同上 |
| 传输层背压（`AskError::is_backpressure`，对端信用或在途上限已满） | 按 `Busy` 走[第 4.1 节](#41-框架级有界重试)退避重试，不扣重定向次数 | `kxed_resident_call_retry_total`（耗尽记 `outcome="busy"`） |

`ResidentCallError<E>` 全部变体的语义、重试策略与 `AppErr` 状态码映射如下：

| 变体 | 触发原因 | 可否重试 | 转为 `AppErr` |
|---|---|---|---|
| `Business(E)` | `handle` 返回业务 `Err(E)` | 由业务错误分类决定 | 按 `E: Into<AppErr>` 透传；code `resident_business` |
| `Activate(E)` | `activate` 返回 `Err(E)`，`handle` 未运行 | 取 `E` 的分类；业务 503 时 `CallRetry` 可重发触发重新激活 | 按 `E: Into<AppErr>` 透传；code `resident_activate_failed` |
| `Unavailable` | owner 不可达、视图 degraded、接管门控进行中或租约过期 | 框架自动有界重试 | 503 `resident_unavailable` |
| `Busy` | 本机或远端实例数、邮箱深度、字节预算、单实体远端在途数或传输信用已满 | 框架自动有界重试 | 503 `resident_busy` |
| `Superseded` | 业务调 `ctx.supersede()` 时邮箱中尚未执行的排队调用（当前调用照常返回结果） | 框架不自动重发；业务重调将触发新激活重建 | 503 `resident_superseded` |
| `Closed` | 本进程 Resident 服务已关闭，handler 确定未执行 | 框架不自动重发；换其他存活节点可成功 | 503 `resident_closed` |
| `Timeout` | 截止时间内无应答（含 `activate` 超时），owner 可能已执行副作用 | 仅幂等操作可重发 | 504 `resident_timeout` |
| `Interrupted` | 请求发出后断连，或本机 actor 在执行中被停机预算耗尽 abort，可能已执行 | 仅幂等操作可重发 | 502 `resident_interrupted` |
| `ReplyUndeliverable` | handler 已执行，但应答或业务错误超 `MAX_ENCODED_REPLY_BYTES` / `reply_limit` 或编解码失败 | 仅幂等操作可重发 | 502 `resident_reply_undeliverable` |
| `TooLarge` | 请求超 `MAX_ENCODED_CALL_BYTES` 或激活错误超应答上限，handler 未执行 | 否，缩小载荷后再发 | 413 `resident_too_large` |
| `Codec` | 请求编解码失败或激活错误编码失败，handler 未执行 | 否，修正类型后再发 | 500 `resident_codec_failed` |
| `NotRegistered` | 远端 owner 未注册该实体名或消息名（滚动升级新旧并存期），handler 未执行 | 框架不自动重发；待对端升级后可重发 | 503 `resident_not_registered` |
| `Panic` | owner 侧 handler 发生 panic | 由业务幂等性决定 | 500 `resident_panic` |
| `InvalidId` | `ResidentId` 为空或超 256 字节，handler 未执行 | 否，修正 id 后再发 | 400 `resident_invalid_id` |

`CallFailure::class()` 的归类汇总如下（详见 [失败分类](../../../docs/GLOSSARY.md#失败分类) 与 [SPEC 第 7.8 节](../../../docs/SPEC.md#78-result-dispatch)）：

| 失败分类 | 覆盖变体 | 调用方处置准则 |
|---|---|---|
| `NotExecuted` | `ResidentCallError` 的 `Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered`；`ResidentError` 的 `Closed`、`Unavailable`、`Busy` | 确定未执行任何业务逻辑，原样重发安全（与转成 HTTP 503 的集合严格一致） |
| `Indeterminate` | `Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` | `may_have_executed()` 为真，按业务幂等性决定是否重发 |
| `Settled` | `InvalidId`、`TooLarge`、`Codec` | 确定性错误，原样重发结果不变 |
| 沿用内层 `E` | `Business(E)`、`Activate(E)` | 沿用 `E` 自身的 `CallFailure` 实现（已产生副作用后切勿返回业务 503，见 [SPEC 第 5.1 节](../../../docs/SPEC.md#51-http)） |

补充边界与 `notify` 投递语义如下：

- **本机未声明区分**：本机未声明该 Resident 类型时，`ResidentError::NotRegistered` 转为 500 `resident_not_declared`（装配缺陷），与远端版本差异导致的 503 `resident_not_registered` 区分。
- **actor abort 精确拆分**：actor 被停机 abort 时，仍在邮箱排队未见过的调用退回 `Unavailable`（远端收到 `NotOwner`），正在执行的调用返回 `Interrupted`（远端收到 `Timeout`），两者都不会误归为 `Panic`（完整帧解码规则见 [SPEC 第 12 节](../../../docs/SPEC.md#12-有界接纳和错误语义)）。
- **单向通知 `ResidentRef::notify`**：至多一次投递，与 `call` 共用发送侧 `Unavailable` / `Busy` 有界重试；接收方若已非 owner 则按自身视图至多转发一跳，第二跳仍不命中时丢弃并计 `kxed_resident_notify_drop_total{reason="relocated"}`。

### 4.1 框架级有界重试

为平滑吸收扩缩容与故障收敛窗口，`call`、`call_until` 与 `notify` 按 `residents.call_retry.*` 自动执行有界重试：

- **只重发未执行错误**：仅对确定未进过 handler 的 `Unavailable` 与 `Busy` 自动重发，每次重发递增 `kxed_resident_call_retry_total`。
- **确定性半程抖动与截止保护**：退避从 `initial_backoff` 指数增长至 `max_backoff` 并取 50%..100% 半程抖动；若下一次退避等待会越过调用 deadline，立即返回上一次错误而不拖成 `Timeout`。
- **冷启动 priming 等待**：远端请求命中尚未算出首份视图（bootstrapping）的新节点时，`call` 在 `release_timeout` 内等待、`notify` 在后台协程以 `call_timeout` 等待视图收敛后重判（超时仍未收敛的 notify 计 `kxed_resident_notify_drop_total{reason="bootstrapping"}`）。

## 5. 放置

### 放置与接管总览

每次调用在发起方本地对健康候选集做 HRW 哈希现算唯一 owner，无中心选主、无外部路由表：

```mermaid
flowchart TD
    call["ctx.resident(lobby).call(..)"] --> key["key = blake3(NAME, id)"]
    key --> view{"放置视图有效？（一致成员数 >= quorum）"}
    view -->|"否：degraded"| un["返回 Unavailable，框架在截止时间内重试"]
    view -->|"是"| cand["候选集：视图里 accepting 且承载 Resident 的进程"]
    cand --> hrw["对每个候选计算 HRW 分数，最高分者为 owner"]
    hrw --> loc{"owner 是本机？"}
    loc -->|"是"| inbox["投递本机 mailbox，同一实体串行执行"]
    loc -->|"否"| ask["经 Fabric ask 转发给 owner 进程"]
```

候选集须经至少 `fabric.placement.quorum` 个节点确认视图指纹一致才生效；增减单个节点仅迁移约 `1/N` 的实体。旧 owner 退出或崩溃后，新 owner 的接管与重建时序如下：

```mermaid
sequenceDiagram
    participant A as 进程 A（调用方）
    participant B as 进程 B（旧 owner）
    participant C as 进程 C（新 owner）
    participant S as 业务存储
    Note over B: B 停机或崩溃
    Note over A,C: gossip 感知成员变化，HRW 为 lobby 选出新赢家 C
    A->>C: call 转入新 owner C
    Note over C: 本地无实例，启动接管门控，当次调用先回 Unavailable 触发退避重试
    C->>B: 发送 release 握手询问是否已放手
    B-->>C: 优雅退出立即回 Released；崩溃失联则等满离开保持期（默认 7.5s）
    Note over C: 全部前任清除且满一个接管跨度
    C->>S: activate 携带更大 fence 认领并恢复状态
    C-->>A: 执行 handle 并返回结果
```

### 5.1 候选集与 HRW

候选集由同时满足 `accepting`、`EXTERNAL_ROOT` 门控、Task 执行能力（见 [推导默认值与键间约束](../../../docs/CONFIGURATION.md#推导默认值与键间约束)）、`resident_hosting` 且未被静默排除的存活节点组成，按 `NodeId` 升序对 `blake3(NAME, id)` 计算 128 位 HRW 分数。

`residents.hosting.enabled = false` 的节点只做调用转发而不承载实体；命令进程直接返回 `Closed`（见 [运维命令教程](../../../docs/guide/09-commands.md#命令进程里各能力的结局)）。

### 5.2 视图一致性 quorum

各节点每个 mesh tick 经 Fabric Session 直推带回显单调时钟戳的视图指纹；仅当指纹相同且回显在 3 秒内的节点数（含本机）达到 `fabric.placement.quorum` 时放置视图有效，否则进入 `quorum` degraded。对「UDP gossip 正常但 TCP Session 断连」的非对称故障，框架通过静默投票逐层剥离隔离节点：

| 观测条件 | 框架处置行为 | 指标与排查信号 |
|---|---|---|
| 连续 15 秒（`PLACEMENT_PROBE_SILENCE`）未收到某成员的直推探针 | 在 gossip kv `placement_silent` 报告该成员 | `kxed_fabric_placement_silent_peers` |
| 探针以 `<= 1s` 间隔连续正常到达满 3 秒 | 撤销对该成员的静默报告 | - |
| 本机自身 mesh tick 调度停顿超过 3 秒 | 重置沉默计时不误报对端；但停顿期对端可能将本机报为静默 | `kxed_fabric_mesh_tick_stall_total`（排查本机被排除时首查此项） |
| 某成员被至少 `quorum` 个节点（含本机）同时报告静默 | 按角色移出 Resident 候选集与显式内存 Cron 候选集（逐层剥离最高票隔离点，防排空整个角色） | `kxed_fabric_placement_excluded_peers` |

`quorum` 默认按 `fabric.placement.expected_nodes / 2 + 1` 推导，配置不满足多数派前提时启动直接失败：

| 部署规模 | `expected_nodes` | 推导 `quorum` | 故障容忍能力 |
|---|---:|---:|---|
| 单进程（`fabric.seeds` 为空且未开 `fabric.discovery.mode`） | 免填 | `1` | 单节点本地运行 |
| 2 进程 | `2` | `2` | 无容错：任一失联双方均 degraded |
| 3 进程 | `3` | `2` | 容忍 1 个节点失联 |
| 4 进程 | `4` | `3` | 容忍 1 个节点失联 |
| 5 进程 | `5` | `3` | 容忍 2 个节点失联 |

间接连通分区（A-B、B-C 互通，仅 A-C 不通）下的表现如下：

| 演进阶段 | 系统行为 | 监控信号 |
|---|---|---|
| A、C 经 B 转发 gossip | 三方成员投影与指纹一致，各自凭 B 的探针满足 quorum，owner 保持全局唯一 | `kxed_placement_degraded == 0` |
| A、C 互收不到探针满 15 秒 | A、C 互投 1 票静默，未达 `quorum >= 2`，双方均不被排除 | `kxed_fabric_placement_silent_peers > 0`，触发告警 `KxedPlacementPeerSilent` |
| A 调用落在 C 名下的实体 | Fabric 不做多跳转发，调用退避至超时返回 `Unavailable` 或 `Timeout`；B 上的调用完全正常 | `kxed_resident_call_total{outcome="unavailable"\|"timeout"}` |
| B 也收不到 C 探针并投静默票 | 票数达 quorum，C 被移出候选集，剩余节点按第 6 节接管其名下实体 | `kxed_fabric_placement_excluded_peers > 0` |

### 5.3 租约与 degraded

本地租约续期、`/readyz` 探针联动与迁出清扫规则如下：

- **租约续期与过期清场**：视图健康时 watch loop 持续将租约续至 `lease_duration`（degraded 期间每 `min(lease_renew_interval, 25ms)` 重判）。一旦租约过期，`route()` 立即返回 `Unavailable`，视图恢复后必须先把全部残留实体按 `Relocated` 停用清空（计 `kxed_placement_lease_teardown_total`）才恢复续约。
- **degraded 原因与就绪探针**：degraded 含 `empty`、`over_limit`、`quorum`、`quorum_undersized` 四种原因（见 [Fabric 传输](../../../crates/fabric/docs/FABRIC-TRANSPORT.md#fabricplacementquorum-的传输面含义)）。承载 Resident 的进程在首次收敛且接管门控放行前 `/readyz` 返回 503（锁存于 `kxed_placement_takeover_settled`）；运行期连续 degraded 满 30 秒同样摘除 `/readyz` 并置 `kxed_placement_readiness = 0`。
- **O(n log n) 分批迁出清扫**：视图变更时对在册实体拍排序快照，每 tick 清扫 256 个已迁出实体（默认 16384 上限约 1.95 秒扫完），同时每次 `route()` 实时校验当前归属兜底。

### 5.4 获得归属后重建

默认按需冷激活；需要在接管归属后立即主动拉起实体（如恢复倒计时）的场景有两种接入方式：

- **声明托管清单**：调用 `App::resident_roster::<R>(|ctx| async { keys })`，框架在启动与每次视图切换后自动对归属本机的 key 执行 `ensure_active()`。
- **自订放置监听**：通过 `ctx.residents()?.subscribe_placement()` 获取 `PlacementWatch`，视图变更唤醒后筛选 `ResidentRef::is_owned_local()` 为真的 key 调 `ensure_active()`，并对门控未放行项定时补试。

## 6. 接管门控

本机被判为冷实体的 owner 时，必须通过接管门控才能进入 `Activating`。核心时间常数定义：takeover window 为 `max(lease_duration + claim_grace, 1s)`，免握手下界默认 4.5s（`PLACEMENT_PROBE_TTL + lease_renew_interval + 1s`），离开保持期默认 7.5s（免握手下界加 `lease_duration`），接管跨度取两者较大值。门控按五步放行：

1. **判定是否可免握手**：仅当单进程从未见过对端，或视图、就绪与续约已连续稳定满一个接管跨度且 takeover window 不小于免握手下界（启动校验 `sweep 时限 + call_timeout + deactivate_timeout < 接管跨度`，违反触发规则 `placement_claim_grace`；默认 4s 窗口小于 4.5s，因此多进程默认一律走握手）时直接放行，记 `claim_total{outcome="skipped"}`。
2. **后台并发探测前任**：不满足免握手时，当次调用先返回 `Unavailable`，后台向全部潜在前任（其他在册候选、离开保持期内的节点与静默排除节点，受 `claim_concurrency` 限流）发送 `KIND_RESIDENT_RELEASE`（独立使用每条 Session 的 4 个控制面额度）。
3. **按前任应答处置**：

| 前任应答或网络状态 | 门控处置方式 |
|---|---|
| `Released`、`Absent` | 该前任已确认放手清除 |
| `Retained`（对方视图仍自认 owner）、`Busy`（正在排空） | 按指数退避加半程抖动重试（单次上限 1s，截止前保底留一次探测），绝不退化为盲等租约 |
| 传输层背压（`AskError::is_backpressure`） | 在同一前任上退避重试（记 `backpressure`） |
| 不可达（`is_never_delivered`）且已在非 degraded 视图确认离开或静默排除 | 等待「确认离开时刻 + 离开保持期」届满后视为清除（记 `lease_wait`） |
| 不可达但仍在视图内（或离开尚未经健康视图确认） | 继续向该前任重试探测 |
| 请求结果未知（`AskError::may_have_executed`） | 判定未清除并中止本轮握手 |

4. **等待接管跨度与核对代次**：全部前任清除后，继续等待 `ready_at()`（`max(进程就绪时刻, 最近续约时刻)`）满一个接管跨度，并核对 `(视图 epoch, 租约代次)` 未发生变化（变化记 `stale`，超时记 `timeout`）。
5. **单代次放行**：门控置为 `Cleared`，仅对当前 `(epoch, 租约代次)` 放行一次激活。

前任节点收到 release 询问时的应答表如下（每条应答均携带前任当前 `fence` 高水位）：

| 前任本机状态 | 返回应答 |
|---|---|
| 运行中无实例，复核视图仍判本机为 `Local` owner | `Retained`（虽未冷激活但归属仍在本机） |
| 运行中无实例，复核视图已非本机且二次核查仍无实例 | `Absent` |
| 运行中有实例，复核视图仍判本机为 owner | `Retained` |
| 运行中有实例，复核视图判定新 owner 正是询问方 | 触发 `Relocated` 停用，`release_timeout` 内停完回 `Released`，未完回 `Busy` |
| 运行中有实例，但视图指向第三方、处于 `Degraded`/`LeaseExpired`/`Bootstrapping` 或缺询问方身份 | `Retained` |
| `begin_drain` 后、`drain` 前：有实例 / 无实例 | 有实例按视图照常回 `Retained`；无实例因准入已关直接回 `Absent` |
| `drain` 后，实例正以 `Shutdown` 停用 | 在 `release_timeout` 内等其离表后回 `Released`，未完回 `Busy` |
| 请求帧解码失败 / kind 未注册 | 解码失败回 `Busy`（防误判清除）；kind 未注册回 `Absent` |

优雅停机期间，Resident `drain` 在本机实体全部停完后调用 `resident_peers_adopted` 等待对端更新视图，并额外停留 `2 × lease_renew_interval + release_timeout` 答复接任者的握手，使滚动发版只需一次往返即可无缝交接。

## 7. 容错边界

| 故障模型 | 安全与恢复机制 |
|---|---|
| 进程崩溃（SIGKILL） | chitchat 故障检测器（`phi_threshold = 8`、`gossip_interval = 500ms`）将其移出视图，新 owner 经 `lease_wait` 等满离开保持期后从存储重建（见 [BENCH 第 3.5 节](../../../benchmark/docs/BENCH.md#35-resident-多进程门禁) R13 / R0b） |
| 进程冻结或宿主机休眠（SIGSTOP / GC） | 本地双时钟租约在 `lease_duration` 内过期并拒绝后续调用；冻结前已在跑的 `handle` 由 `is_lost()` 自检与存储 `fence` CAS 拦截陈旧写入 |
| 对称网络分区 | 少数派失 quorum 后 degraded 并在租约到期后回收全部实体；多数派移出少数派后激活新实例并抬高存储 `fence`（见 [`examples/resident-sql`](../../../examples/resident-sql/README.md)） |
| 单向断连或仅断 TCP Session | 孤立节点 3 秒后 degraded 回收；多数派在探针沉默 15 秒达成 quorum 后将其静默排除，再等 7.5 秒离开保持期后安全接管（由 R10 / R11 验证，多机现状见 [当前性能结果](../../../docs/PERFORMANCE.md#5-未测或已过期的项)） |
| 时钟偏斜、quorum 配错与推送乱序 | 免握手依赖时钟偏斜小于 takeover window；`quorum` 过小由启动校验或运行期 `quorum_undersized` 拦截；`push` / `broadcast` 无围栏，迁移期需保序的推送在载荷内带单调序号 |

## 8. 配置

单键默认值见 [配置参考](../../../docs/CONFIGURATION.md#配置键)。启动期强制执行的跨字段时序约束如下：

| 跨字段约束 | 违例后果 | 设计原因 |
|---|---|---|
| `deactivate_timeout <= call_timeout` | 启动失败 | 停机 drain 预算按两者之和切分（第 3 节） |
| `lease_duration >= 4 × lease_renew_interval` | 启动失败 | 保证租约到期前至少有 3 次续期机会 |
| `release_timeout < call_timeout` 且 `< 接管跨度` | 启动失败 | 为握手截止前的最后一次探测预留完整应答窗口（第 6 节） |
| 开启免握手（`lease_duration + claim_grace >= 免握手下界`）时，`sweep 时限 + call_timeout + deactivate_timeout < 接管跨度` | 启动失败（`HandshakeSkipCoverage`） | 确保跳过握手的接管晚于健康前任彻底停用完毕 |
| `call_timeout + deactivate_timeout <= 9s 600ms` | 启动失败 | 12 秒停机总预算扣除两成调度与回收余量，超出必然截断 `deactivate` |
| `call_retry.max_backoff >= call_retry.initial_backoff` | 启动失败 | 指数退避上下界自洽 |
| 启用组网（`fabric.seeds` 非空或开启 `fabric.discovery.mode`）时 `quorum >= 2` 且满足 `expected_nodes` 严格多数派（单机时固定为 `1`） | 启动失败 | 严防少数派分区自认 owner（第 5.2 节） |

配置错误映射与集群一致性要求如下：

- **公开键路径报错**：`ResidentSettings::validate` 返回结构化 `ResidentSettingsError { field, rule }`，facade 将其渲染为完整配置路径（如 `config section residents: residents.placement.lease_duration must be at least 4 times residents.placement.lease_renew_interval`）。
- **集群一致键**：`residents.placement.*`、`residents.call_timeout`、`residents.capacity.instances`、`fabric.placement.quorum` 与 `fabric.placement.expected_nodes` 均为[集群一致键](../../../docs/CONFIGURATION.md#集群一致键)，节点间不一致会递增 `kxed_fabric_cluster_consistent_mismatch_total` 并触发 `KxedFabricClusterConsistentMismatched` 告警（部署规范见 [部署指南](../../../deploy/README.md)）。

## 9. 指标

实体生命周期与邮箱容量指标：

| 指标 | 类型 | 标签与统计口径 |
|---|---|---|
| `kxed_resident_instances`、`kxed_resident_instance_limit` | gauge | 本机当前激活实体数与容量上限（`residents.capacity.instances`） |
| `kxed_resident_mailbox_depth` | gauge | 本机全部在册实体邮箱中排队待取的消息总数（同 `ResidentMetricsSnapshot::mailbox_depth`） |
| `kxed_resident_mailbox_bytes` | gauge | 排队与处理中消息占用的邮箱字节预算（空闲归零，同 `ResidentMetricsSnapshot::mailbox_bytes`） |
| `kxed_resident_mailbox_reject_total` | counter | `reason` = `full`/`closed`/`bytes`/`remote_calls`，邮箱拒收计数 |
| `kxed_resident_mailbox_drop_total` | counter | 停用关邮箱时丢弃的排队 Notify 数量 |
| `kxed_resident_activate_total` | counter | `outcome` = `ok`/`business`/`panic`/`timeout`/`interrupted`（含让出、关停或租约失效打断） |
| `kxed_resident_activate_reject_total` | counter | `reason` = `capacity`/`degraded`/`stale`/`draining`/`lease_expired`（不含门控握手等待） |
| `kxed_resident_activate_in_flight`、`kxed_resident_deactivate_in_flight` | gauge | 本机正在执行 `activate` 与 `deactivate` 的实体数 |
| `kxed_resident_activate_seconds_total`、`kxed_resident_deactivate_seconds_total` | counter | `activate` 与 `deactivate` 累计执行秒数（含超时、panic 与中断） |
| `kxed_resident_deactivate_total` | counter | `reason` = `idle`/`relocated`/`stopped`/`shutdown`/`superseded`/`interrupted` |
| `kxed_resident_deactivate_force_total`、`kxed_resident_deactivate_panic_total` | counter | `deactivate` 超 `deactivate_timeout` 被强行 abort 的次数与 panic 次数 |
| `kxed_resident_supersede_total` | counter | 业务调用 `ctx.supersede()` 的次数 |

调用、消息处理与周期回调指标：

| 指标 | 类型 | 标签与统计口径 |
|---|---|---|
| `kxed_resident_call_total` | counter | `outcome` = `ok`/`business`/`activate`/`unavailable`/`busy`/`timeout`/`too_large`/`codec`/`superseded`/`closed`/`panic`/`not_registered`/`interrupted`/`reply_undeliverable`（记在调用方） |
| `kxed_resident_call_retry_total` | counter | 框架在 `Unavailable` / `Busy` 上实际执行的重试次数（单次调用多次重试累加多次） |
| `kxed_resident_redirect_total` | counter | 选路后因视图变更触发的重定向次数 |
| `kxed_resident_call_from_event_total` | counter | 在 `every_process` 事件订阅（及它触发的缺省订阅）中发起的 Resident 调用/通知次数 |
| `kxed_resident_call_abandon_total` | counter | 消息出队时因调用方已过截止时间而被直接跳过的次数（记在 owner 进程） |
| `kxed_resident_handle_total` | counter | `source` = `call`/`notify`，`outcome` = `ok`/`business`/`timeout`/`panic`/`too_large`/`codec`（记在 owner 进程） |
| `kxed_resident_handle_in_flight`、`kxed_resident_handle_seconds_total` | gauge / counter | `source` = `call`/`notify`，owner 进程在途 handler 数与累计执行秒数 |
| `kxed_resident_notify_forward_total`、`kxed_resident_notify_drop_total` | counter | 单跳转发次数与丢弃次数（`reason` = `relocated`/`unavailable`/`codec`/`unregistered`/`mailbox`/`forward_failed`/`bootstrapping`/`capacity`） |
| `kxed_resident_tick_total`、`kxed_resident_tick_error_total` | counter | `tick` 执行总次数与失败（`Err` 或 panic）次数 |
| `kxed_resident_tick_in_flight`、`kxed_resident_tick_seconds_total` | gauge / counter | 在途 `tick` 数与累计执行秒数（在途不归零且总数停滞代表 `tick` 卡死） |
| `kxed_resident_release_total` | counter | `outcome` = `released`/`retained`/`absent`/`busy`，前任应答 release 询问计数 |

放置视图、租约与接管门控指标：

| 指标 | 类型 | 标签与统计口径 |
|---|---|---|
| `kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded` | gauge | 当前放置视图代次、有效候选节点数与是否处于 degraded（0/1） |
| `kxed_placement_degraded_reason` | gauge | `reason` = `empty`/`over_limit`/`quorum`/`quorum_undersized` |
| `kxed_placement_quorum_agreeing_members`、`kxed_placement_quorum_size` | gauge | 认同本机视图指纹的节点数与所需的 quorum 阈值 |
| `kxed_placement_primed`、`kxed_placement_readiness` | gauge | 是否已算出首份视图（0/1）；放置面按 `/readyz` 口径是否健康（连续 degraded 超 30s 置 0） |
| `kxed_placement_unstable_identity` | gauge | `seeds` 非空却未显式固定 `fabric.node_id` 与 `fabric.generation` 时置 1 |
| `kxed_placement_lease_expire_total`、`kxed_placement_lease_teardown_total` | counter | 租约失效期间拦截路由的判定次数；视图恢复后执行全量清场的次数 |
| `kxed_placement_clock_stall_total` | counter | 对端单调钟领先达 `lease_duration / 2` 触发整机暂停租约撤销的次数 |
| `kxed_placement_left_at_evict_total` | counter | 离开保持窗口内前任记录槽溢出次数（溢出后重置 `takeover_settled` 等满整跨度） |
| `kxed_placement_fence_skew_total`、`kxed_placement_fence_skew_max_seconds` | counter / gauge | 本机墙钟落后于已知 `fence` 秒基数的次数与最大落后秒数 |
| `kxed_placement_takeover_settled` | gauge | `ready_at()` 已满一个接管跨度且视图与租约健康时为 1（冷激活只差 release 握手） |
| `kxed_placement_claim_total` | counter | `outcome` = `skipped`/`released`/`absent`/`retained`/`lease_wait`/`timeout`/`stale`/`backpressure` |

计数粒度与日志限频补充说明：

- **`kxed_placement_claim_total` 分母口径**：`skipped`、`timeout`、`stale` 按整轮接管计；`released`、`absent`、`retained`、`backpressure` 按单次前任应答计，`lease_wait` 按前任节点计。
- **日志限频与快照读取**：owner 侧 panic 写 error，超时、编解码失败及 notify/tick/activate 报错按实体名与类别每 10 秒限频写一条 warn（附 `suppressed`），常规 `call` 业务错误不写日志。全部指标均带 `# HELP`（`capabilities/resident/src/metrics/help.rs`），代码内可调 `metrics_snapshot()` 与 `placement_metrics_snapshot()` 读取。

## 10. 容量与验证

| 资源维度 | 硬上限 |
|---|---:|
| 集群活进程数 | `32` |
| 单进程激活实体数 | `residents.capacity.instances` |
| 进行中的接管握手 key 数 | `residents.capacity.instances`（带一个接管跨度 TTL） |
| 入站 notify 后台派生任务数（转发与等 primed） | `residents.capacity.instances`（满额记 `reason="capacity"` 丢弃） |
| 每轮差分迁出清扫步长 | `256`（跨 tick 轮转，整轮排序快照 `O(n log n)`） |
| 单个 key 并发探测前任数 | `residents.placement.claim_concurrency` |
| 单帧 wire 载荷 | `kxed_fabric::MAX_PAYLOAD` |
| `ResidentId` 字节长度 | `MAX_RESIDENT_ID_BYTES`（256 字节） |

验证体系横跨五层测试资产：

- **`crates/fabric`**：覆盖 quorum 判定、投影指纹忽略动态负载、双节点收敛与 `AskError::Interrupted` 拆分。
- **`capabilities/resident`**：覆盖 `fence` 单调与高水位吸收、门控纳秒边界、免握手交叉校验、休眠墙钟失效、激活/tick 取消、停机预算耗尽 abort+join，以及真实 gossip 上的握手与差分清扫。
- **`crates/kxed`**：覆盖 facade 编译面、配置预检、`/readyz` 翻转与 `cargo xtask rooms-cluster` 真实多进程 SIGSTOP/SIGKILL 账本零丢失迁移。
- **`kxed-resident-orchestrator`**（[BENCH 第 3.5 节](../../../benchmark/docs/BENCH.md#35-resident-多进程门禁)）：覆盖 3 节点稳态、SIGSTOP/SIGCONT/SIGKILL/SIGTERM、R10 五种网络分区、R11 间接连通分区与 R12 无固定 `node_id` 滚动替换。
- **`examples/resident-sql`**：覆盖 PostgreSQL / MySQL 停机、冻结与网络黑洞下的有界 503/504 响应及恢复后的 `fence` CAS 保护。

## 11. 放置与接管实现

### 11.1 候选集与 quorum

`FabricHandle::resident_hosts()` 与 `PlacementAgreement` 的内部机制要点：

- **高水位防对称脑裂**：未显式配置 `expected_nodes` 时，mesh tick 用历史活节点峰值 `peak > 1 && quorum <= peak / 2` 实时拦截对称分区（置 `QuorumUndersized`，仅优雅退出或显式复位可降峰值，见 [Fabric 传输](../../../crates/fabric/docs/FABRIC-TRANSPORT.md#fabricplacementquorum-的传输面含义)）。
- **24 字节直推探针与保底信用**：不依赖慢速 gossip kv，每 100ms 经 `KIND_PLACEMENT_VIEW` 直推 24 字节探针（3 秒回显新鲜度），独占每条 Session 256 个信用中的最后 1 个保底槽（`PROBE_CREDIT_RESERVE`）且免计 8 MiB 字节预算，确保业务打满带宽时探针绝不饿死。
- **逐层静默排除**：15 秒无探针写 `placement_silent`，逐层剥离达 quorum 的隔离节点并写进视图指纹（挂起恢复见[第 3.3 节](#33-归属失效信号)，启动约束见 [推导默认值与键间约束](../../../docs/CONFIGURATION.md#推导默认值与键间约束)）。

### 11.2 视图、租约与 admit

watch loop、`SweepPlan` 与实例表分片锁的并发不变式：

- **清场先于重续约**：租约一旦过期，下一轮 tick 优先向全表发 `Relocated` 并等 `active == 0` 后才允许重新续期，杜绝新旧代实例并存。
- **`verified_epoch` 快路径与 `SweepPlan`**：槽位缓存最近核验过的视图代次，同代次调用免重算 HRW；视图变更生成 `SweepPlan` 跨 tick 分批回收，`route()` 提交点二次复核 `still_owner`。
- **锁外 spawn 与双屏障析构**：分片写锁内仅做准入、代次复核与槽位占位，释放锁后再 spawn 带清理守卫的 actor 协程；`CleanupBarrier::Shutdown` 确保停机返回前所有 actor 彻底析构。

### 11.3 接管门控

`route()` 命中本机无槽位时推进 `Absent -> Claiming`（前任离开时刻 `left_at` 必须在非 degraded 健康视图下确认才起算）：

| 前任应答或传输状态 | 门控内部推进动作 |
|---|---|
| `Released` / `Absent` | 标记该前任已清除 |
| `Retained` / `Busy` | 指数退避加半程抖动重试（上限 `min(接管跨度 / 4, 1s)`），越过最后探测线的退避截断至最后探测点唤醒 |
| 传输不可达且健康视图已确认离开 | 等待至 `left_at + 离开保持期` |
| 传输不可达但仍在视图或未确认离开 | 原地重试探测 |

并发探测经 `buffer_unordered(claim_concurrency)` 限流，任一失败即短路退出；全员清除且 `ready_at` 满接管跨度、`(epoch, 租约代次)` 未变时置 `Cleared`。

### 11.3.1 fence 的跨节点单调

同进程靠原子高水位推进，跨节点在握手路径经 `ResidentReleaseReply` 的 `{outcome, fence}` 吸收前任高水位、在免握手路径靠至少 1 秒门控等待推高秒基数（见[第 3.2 节](#32-fence-的单调性)）。

### 11.3.2 tick

actor 主循环在同一 `biased` `select!` 中调度 `tick`、`handle`、停机、迁出与空闲到期；`tick` 执行中同时监听 `OwnershipToken::lost()`，不刷新空闲截止线，并用独立 unwind 边界隔离 panic。

### 11.3.3 调用侧的有界重试

`retry::retried_by_framework` 只对未消耗消息体的 `Unavailable` 与 `Busy` 做确定性半程抖动重发，受 `call_deadline` 硬截断；入站 `route_after_priming` 对冷启动 `Bootstrapping` 在 `release_timeout` 内原地等待首份视图，不白白消耗调用方重试预算。

### 11.4 终局错误与 notify

传输层错误通过穷尽匹配 `is_never_delivered()`、`is_backpressure()`、`may_have_executed()` 精确映射（见 [`FABRIC-TRANSPORT.md`](../../../crates/fabric/docs/FABRIC-TRANSPORT.md)）：

| 底层传输错误 | 传输层事实 | Resident 映射结果 |
|---|---|---|
| `AskError::Interrupted`、`AckError::Interrupted` | 请求已发出，应答前连接或进程断开 | 映射为终局 `ResidentCallError::Interrupted`（HTTP 502） |
| `PeerDead`、`Closed` | 确定未发出的前置拒绝 | 视图已变时触发重定向；视图未变时按 `Unavailable` 退避重试 |

owner 执行超时与应答超限分别编码为 `ResidentCallReply::Timeout` 与 `ReplyUndeliverable`；`notify` 走 `tell_acked`，非 owner 节点至多代转一跳。

### 11.5 取舍：gossip 成员、HRW 放置与 quorum，不用共识日志

Resident 与显式内存 Cron 采用「chitchat gossip + HRW 现算 + 3 秒新鲜度 quorum」实现单实例放置，不引入 Raft 共识日志（[SPEC 第 1 节](../../../docs/SPEC.md#1-产品定义)）：

| 架构维度 | 本机制表现 | 对应章节 |
|---|---|---|
| 网络分区取舍 | 一致性优先（CP）：少数派失 quorum 后 degraded 并在租约到期后清场，多数派继续服务；间接连通分区靠中间节点探针保持可用 | 第 5.2、7 节 |
| 扩缩容迁移开销 | 无选主与日志回放：成员变化重算 HRW 仅搬迁约 `1/N` 的 key，优雅停机握手一次往返交接，崩溃等待默认 7.5s 离开保持期 | 第 5.1、6、11.3 节 |
| 单实例隔离防线 | quorum 指纹、双时钟租约、静默排除、接管门控与 `OwnershipToken` 层层收敛，最终由单调 `ctx.fence()` 加业务存储 CAS 兜底 | 第 3.2、3.3、11.3.1 节 |
| 规模误配防护 | 启动期强制组网模式（`seeds` 非空或开启 `discovery.mode`）时 `quorum >= 2` 且过半；未填规模时由运行期峰值高水位 `QuorumUndersized` 自动熔断 | 第 7、11.1 节 |

这套设计明确划定了六条工程边界：

- **少数派停服**：分区期间少数派拒绝读写，被静默排除节点名下的实体需等排除与离开保持期届满后恢复。
- **有界时间一致**：候选集收敛受 3 秒探针 TTL 与网络延迟约束，不是跨节点线性化寄存器。
- **依赖基础时钟同步**：免握手要求节点间时钟偏斜小于默认 4 秒的 takeover window；虚机暂停快检依赖至少一个存活对端发探针。
- **持久化归业务存储**：框架不搬运内存，防脑裂最终靠业务存储校验 `fence` 兜底。
- **32 活节点上限**：超出 32 节点时放置面 `OverLimit` 拒绝新激活，普通无状态协议与本机 Task 照常运行（[FABRIC 第 2 节](../../../crates/fabric/docs/FABRIC.md#2-成员和-mesh)）。
- **单节点同秒重启窗口**：进程内存高水位不预读数据库，单节点同一秒内崩溃重启可能遇到至多 1 秒的 CAS 拒绝。
