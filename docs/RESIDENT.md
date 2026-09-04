# Resident：有状态长期实体

`kxed-resident` 提供有状态长期实体（Resident）：进程集合里的每个 `(NAMESPACE, ResidentId)` 在任意时刻至多在一个进程上处于激活状态，同一实体的调用严格串行。归属由放置视图上的 Rendezvous Hashing（HRW）现算，不被复制、存储或 gossip 出去。`N=1` 时候选集恒为本机，激活与调用走本地快路径；`N>1` 时同一套 API 在视图变化时把归属迁给新的赢家。（Fabric 底座同时提供两套放置内核：HRW 用于可从业务存储重建的单例实体 Resident；Pinned 放置用于不可持久化的临时长连接与会话如 Livewire，详见 `docs/LIVEWIRE.md`）。

Resident 不是持久化存储、不是消息队列、不是跨进程状态复制。框架不会在进程之间搬运内存状态：新 owner 一律通过 `Resident::activate` 从业务存储重建；停用、迁移或抢占时业务在 `deactivate` 里决定是否落盘。

## 1. 公开面与边界

| 类型 | 归属 | 说明 |
|---|---|---|
| `Resident` trait | 业务实现 | `activate`、`handle`、`deactivate` 与声明常量 |
| `ResidentCtx` | 框架传入 | `id()`、`namespace()`、`fence()`、`stop()`、`supersede()`、`state<T>()` |
| `ResidentRef<R>` | 业务持有 | `call`、`call_until`、`notify`、`stop`；可 clone、可跨 await 持有 |
| `ResidentId` | 业务构造 | 非空，最长 `MAX_RESIDENT_ID_BYTES`（256 字节） |
| `ResidentPlugin` / `ResidentSettings` | assembly | facade 自动接入；direct assembly 显式注册 |
| `ResidentCallError<E>` / `ResidentError` | 框架返回 | 见第 4 节 |

公开方法的参数与返回值闭包在 `ResidentId`、`&str`、`u64`、`bool`、`Arc<T>` 与业务类型之内。`NodeId`、`Dest`、`FabricHandle`、generation、owner 选择、租约和接管门控全部是框架内部机制，不进入 `kxed::prelude`。

facade 额外提供 `kxed::residents::resident::<R>(id)`（`ResidentRef::new` 的自由函数形式）和 `ResidentCtxExt::jobs()`（与 Task handler 共用的 `JobCtx` 出站面）。

## 2. 声明

`#[kxed::resident(...)]` 落在 `impl Resident for Type { .. }` 块上，补齐业务没有手写的关联类型与常量：

```rust
#[kxed::resident(
    namespace = "game.room",
    call = RoomCall, reply = RoomReply, error = RoomError,
    max_call = 4096, max_reply = 4096,
    idle = "5m",
)]
impl Resident for Room {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, RoomError>> { .. }
    fn handle<'a>(&'a mut self, call: RoomCall, ctx: &'a ResidentCtx) -> ResidentFuture<'a, Result<RoomReply, RoomError>> { .. }
}
```

| 参数 | 必填 | 说明 |
|---|---:|---|
| `call`、`reply`、`error` | 是 | `Call`/`Reply` 需 `Serialize + DeserializeOwned`；`Error` 额外需要 `Clone` |
| `max_call`、`max_reply` | 是 | 编码后字节上限，1..=`kxed_fabric::MAX_PAYLOAD - WIRE_HEADER_RESERVE`；`WIRE_HEADER_RESERVE` 固定 512 字节，为 wire 帧头（kind、version、`ResidentId`、reply limit）预留，否则顶格 payload 会使整帧超过 `MAX_PAYLOAD` |
| `idle` | 否 | humantime 字符串；`"0s"` 表示常驻直到迁移或 drain。省略时该声明的 `IDLE_TIMEOUT` 取哨兵值 `IDLE_TIMEOUT_UNSET`，运行期改用进程级 `residents.idle_timeout` |
| `namespace` | 否 | 默认为类型名 `stringify!(Type)` |
| `version` | 否 | 默认 `1`；owner 侧版本不匹配时调用方收到 `NotRegistered` |
| `kind` | 否 | 默认由 `NAMESPACE` 派生 |

`NAMESPACE` 是实体类别的唯一身份：它参与放置 key digest，也是默认 `KIND` 的唯一派生来源（`kxed_core::kind_of(NAMESPACE, KIND_RESERVED)`）。因此把类型移到另一个 module 不会改变 wire kind，改 `NAMESPACE` 才等于换一类实体。启动期 `validate_residents` 对全部声明做 fail-closed 校验：`KIND` 重复、`NAMESPACE` 重复、`KIND <= kxed_fabric::KIND_RESERVED`、非法 namespace（空、含空白、非 ASCII、超长）或字节上限越界都阻止启动，不静默改写。两个不同 namespace 的派生 `KIND` 碰撞时显式指定其中一个 `kind`。

直接依赖 `kxed-resident` 的 consumer 手写全部常量并自行 `inventory::submit!` 一个 `ResidentDecl`；facade 宏生成同一份声明。

## 3. 生命周期

```text
Absent -> (route 判定本机是 owner, 接管门控放行) -> Activating -> Active
Active -> Idle | Relocated | Stopped | Shutdown | Superseded -> deactivate -> Absent
```

- 每个激活实体拥有一个 actor task 与一个深度为 `residents.capacity.mailbox` 的 inbox；`handle` 的 `&mut self` 独占性由此保证。
- `activate` 返回 `Err` 时排队中的调用收到 `Activate(E)`；超过 `residents.activate_timeout` 收到 `Timeout`，panic 收到 `Panic`。
- `deactivate` 超过 `residents.deactivate_timeout` 被 abort；该值不得大于 `call_timeout`。
- 生效的 idle timeout 是 `R::IDLE_TIMEOUT`，声明省略 `idle` 时改用进程级 `residents.idle_timeout`；在该时长内没有调用即以 `Idle` 停用，`Duration::ZERO` 表示常驻。
- `ctx.stop()` 与 `ResidentRef::stop` 以 `Stopped` 停用，下一次调用重新 `activate`。`ResidentRef::stop` 只作用于本机，不重定向。
- `ctx.fence()` 是 64 位 token，供业务对外部存储做 `UPDATE ... WHERE id = $1 AND fence < $new_fence` 的乐观锁防脑裂写入，语义见第 3.1 节。业务发现 CAS 被抢占时调用 `ctx.supersede()`，本次激活以 `Superseded` 停用，排队中的调用收到 `Superseded`。
- plugin drain 或 shutdown 以 `Shutdown` 停用全部实体；`ResidentPlugin` 没有任何声明时立即空转，不 provide service、不 spawn task。

### 3.1 fence 的单调性

fence 的高 32 位是**本次激活时刻**的 unix 秒，低 32 位是同一秒内的自增序列。取激活时刻而不是进程启动时刻，是因为接管方的激活必然晚于前任的激活，而它的启动时刻可能反而更早。

同一进程内的单调性由一个原子高水位保证：每次发放取 `max(当前秒基数, 高水位 + 1)`，墙钟回拨只让低位继续递增，不会让 fence 变小。

跨节点单调性由两条路径共同保证，取决于接管走哪条闸门：

- 走 release 握手时，前任在 `ResidentReleaseReply` 里回报自己的 fence 高水位，接管方在激活前 `fetch_max` 吸收它，因此同一秒内接管也严格递增。
- 跳过握手（单进程部署、`lease_wait`、视图已稳定超过 takeover window）时拿不到前任高水位，改由 takeover window 的 1 秒下限保证：接管方的激活秒严格大于前任的激活秒。

成立前提是集群时钟偏斜小于一个 takeover window（默认 `lease_ttl + claim_grace = 4s`，下限 1s）。偏斜超过该窗口时，一个墙钟落后的节点接管后可能发出比前任更小的 fence，业务的 CAS 会拒绝新 owner 的写入。生产部署必须开启 NTP 或等价时间同步，这是 fence 合同唯一的外部依赖。

## 4. 调用语义

`ResidentRef::call` 使用 `residents.call_timeout` 作为截止时间，`call_until` 显式指定。调用方先做本地编码尺寸检查，再按第 5 节的 `route()` 判定：本机 owner 直接投递 inbox；远端 owner 经 Fabric `ask` 发送 `KIND_RESIDENT_CALL`。收到 `NotOwner` 或远端在发送前拒绝时按新视图重新 `route`，最多 `residents.placement.max_redirects` 次，全程共享同一个截止时间。

| 错误 | 含义 | 是否可重试 |
|---|---|---|
| `Business(E)` | `handle` 返回 `Err` | 由业务决定 |
| `Activate(E)` | `activate` 返回 `Err` | 由业务决定 |
| `Unavailable` | owner 不可达、视图 degraded、接管门控进行中或租约过期 | 是 |
| `Busy` | 实例数、mailbox 深度或 id 字节预算已满；远端 owner 的同一组预算耗尽时按原样透传，不折成 `Unavailable` | 是 |
| `Superseded` | 处理期间本次激活被停用或抢占，本调用未执行完成 | 是 |
| `Timeout` | 截止时间内没有答复；owner 可能已执行 | 按幂等性 |
| `Interrupted` | 请求已交给传输层，答复到达前 session 或进程关闭；owner 可能已执行 | 按幂等性 |
| `TooLarge` / `Codec` | 编码越界或编解码失败 | 否 |
| `NotRegistered` | owner 进程未声明该类型或 `VERSION` 不匹配 | 否 |
| `Closed` | 运行时正在关闭 | 否 |
| `Panic` | owner 侧 handler panic | 由业务决定 |

`Timeout` 与 `Interrupted` 是终局：框架不重发、不重定向，是否重试由业务按幂等性决定。只有发送前的拒绝（对端已退休、session 未建立）才触发重定向。

`ResidentRef::notify` 是单向 at-most-once 投递：本机 owner 时 `Ok` 表示已进 inbox；远端时 `Ok` 只表示 owner 进程的传输层已收下。视图切换窗口内接收方若已不是 owner，会按自己的视图转发恰好一跳；第二跳仍不命中则丢弃并计入 `kxed_resident_notify_dropped_total{reason="relocated"}`。notify 不参与 `kxed_resident_call_total`。

## 5. 放置

### 5.1 候选集与 HRW

每个进程从 Fabric membership projection 计算候选集：`accepting`、具备 `EXTERNAL_ROOT` admission gate、具备 Task execution capability 且发布了 `resident_hosting` 的成员，加上满足同样条件的本机，按 `NodeId` 升序。候选集是 membership 投影的确定性纯函数，不依赖 TCP session 是否建立。`residents.hosting.enabled = false` 的进程不发布 `resident_hosting`，只能作为调用方。

声明了至少一个 `#[resident]` 时，`residents.hosting.enabled = true` 与 `tasks.execution.enabled = false` 的组合在 `ResidentPlugin::start` 就 fail-closed：候选集要求 Task execution capability，这样的进程会宣称 `resident_hosting` 却永远进不了自己的候选集，放置面对它恒为 degraded。修法是打开 `tasks.execution` 或把 `residents.hosting.enabled` 设为 `false`。

`key = blake3(NAMESPACE, id)` 的 128 位 digest 在候选集上做 HRW，最高分即 owner。加入一个节点只会把约 `1/N` 的 key 迁给它，其余 key 的归属不变。

### 5.2 视图一致性 quorum

HRW 只有在参与者看到同一份候选集时才唯一。为此每个进程每个 mesh tick 把自己的 membership 投影指纹（`id`、`generation`、`accepting`、task gates、capabilities、`resident_hosting`，不含 queue depth 与 conn_count）作为 gossip kv `placement_view` 发布。放置视图只有在与本机发布相同指纹的成员数（含本机）达到 `fabric.placement.quorum` 时才有效；否则视图 degraded，原因为 `quorum`。

| 部署 | `fabric.placement.quorum` | 容错 |
|---|---:|---|
| `fabric.seeds` 为空 | 固定 `1` | 单进程，无对端 |
| 2 进程 | `2` | 无容错：任一进程失联，双方都 degraded |
| `N` 进程 | `N/2 + 1` | 少数派分区 degraded，多数派继续放置 |

配置 fail-closed：`seeds` 非空且 `quorum < 2`，或 `seeds` 为空且 `quorum > 1` 都拒绝启动。未达 quorum 的进程拒绝新的冷激活与接管、不刷新租约；已激活实体不再接受新调用（`Unavailable`），但不被主动停用。间接连通的分区（A 与 B、B 与 C 互见，A 与 C 不互见）会让全部三方指纹互不相同，整个集群 degraded 直到 membership 收敛：这是选择一致性优先于可用性的直接后果。

### 5.3 租约与 degraded

放置 watch loop 每 `residents.placement.lease_tick` 或 membership epoch 变化时重算一次视图，只在视图非 degraded 时把本进程租约续到 `lease_ttl`。租约过期后 `route()` 无条件返回 `Unavailable`：被 SIGSTOP 冻结、GC 停顿或失去 gossip 的进程收不到任何撤销信号，但会在 `lease_ttl` 内自然失去放置资格。degraded 期间重算间隔缩短到 `min(lease_tick, 25ms)`。

租约一旦失效，失效期间其他进程可能已经接管本机的实体，进程内残留的实例状态不能再当作 owner 使用：视图恢复后 watch loop 先把全部已激活实体标记 `Relocated`（`kxed_placement_lease_teardown_total` 加 1），等它们全部停用完毕才重新续约，之后的调用是经过接管门控的全新激活。短于 `lease_ttl` 的 degraded 抖动不触发回收，已激活实体在视图恢复后原样继续。

degraded 原因：`empty`（候选集为空）、`over_limit`（活节点超过 32）、`quorum`（未达一致性 quorum）。进程启动后第一次成功刷新租约之前处于 bootstrapping，调用方在截止时间内等待首次视图就绪而不是立即失败。

发布 `resident_hosting` 的进程把放置面接入 readiness：连续 degraded 超过 30 秒后 `/readyz` 返回 503，`kxed_placement_readiness` 置 0。窗口取 30 秒是因为滚动更新、gossip 收敛和短暂分区都会制造秒级 degraded 抖动，更短的窗口会让探针在正常收敛期间反复摘挂流量。不发布 `resident_hosting` 的进程候选集恒为空，degraded 对它没有含义，因此不受影响。该判定只影响 `is_ready`，不影响 `is_accepting`，避免「degraded -> 不 accepting -> 候选集更空 -> 更 degraded」的反馈环。

视图变化时 watch loop 做差分 sweep：每轮最多检查 256 个已激活实体，把不再归本机的标记 `Relocated`。轮次用代际标记推进，跨 tick 连续轮转直到覆盖本轮视图下的全部激活实体，覆盖性不依赖表的迭代序；未跑完期间 tick 间隔缩短到 `min(lease_tick, 25ms)`。sweep 只负责主动回收，正确性由每次调用的 `route()` 保证：`route()` 判定某个 key 归属其他节点时，会主动让出本机残留的 slot。

## 6. 接管门控

`Absent -> Activating` 只有一个闸门。本机被判定为某个 key 的 owner 但没有该实体时：

takeover window 是 `max(lease_ttl + claim_grace, 1s)`。1 秒下限来自 fence：跳过握手的路径拿不到前任 fence 高水位，只能靠「接管方的激活秒严格大于前任的激活秒」维持单调，而 fence 的秒基数分辨率就是 1 秒。

1. 若本进程从未观察到任何远端成员且 `fabric.seeds` 为空（按定义没有前任），或视图与本进程都已稳定超过一个 takeover window，直接激活（`claim_total{outcome="skipped"}`）。稳定的起点取视图最近一次变化、进程就绪和最近一次租约失效后续约三者中最晚者：冻结进程在失效期间什么都观察不到，「视图没变」不能证明没有前任。「当前视图只有本机」也不是理由：刚 join、gossip 尚未收敛的进程也只看得见自己。`fabric.seeds` 为空但运行期已经通过 gossip 观察到过远端成员的进程不走这条捷径，观察位一旦置起就不回落。
2. 否则把本次调用判成 `Unavailable`，并在后台对全部前任发起 `KIND_RESIDENT_RELEASE` 握手。前任 = 当前候选集去掉本机，并上一个 takeover window 内离开视图的节点；不按 HRW 排名裁剪，因为 join 之前的视图任何成员都可能是赢家。
3. 每个前任的判定：

| 前任回复 | 处理 |
|---|---|
| `Released`、`Absent` | 已清除 |
| `Retained`（对方视图仍判定自己是 owner）、`Busy`（排空未完成） | 退避重试，绝不退化为等租约 |
| 联系不上且已离开视图 | 等到 `left_at + lease_ttl + claim_grace` 后视为清除（`lease_wait`） |
| 联系不上但仍在视图里 | 只能重试同一个 ask |

4. 全部前任清除后，再等到与步骤 1 相同的 `ready_at()` 锚点之后满一个 takeover window，即 max(进程就绪时刻, 最近一次租约失效恢复时刻) 起算，租约失效后重新续约会重置起点（覆盖启动前就已离开、本进程从未见过的前任）；且 `(视图 epoch, 租约代次)` 未变，才把该 key 标记为该代次下的 `Cleared`。任一维度变化则本轮结果作废（`stale`），超过 takeover window 未完成则放弃（`timeout`）；下一次调用重新发起。等待期间每次醒来都重算锚点，因此中途发生的租约失效会立刻把等待延长而不是提前放行。
5. `Cleared` 只对同一 `(epoch, 租约代次)` 有效且只放行一次。

前任收到 release 请求时只依赖自己的视图：本机没有该实体回 `Absent`；自己的视图仍判定自己是 owner 回 `Retained`；否则触发 `Relocated` 停用，在 `release_timeout` 内完成回 `Released`，未完成回 `Busy`。四种应答都携带前任当前的 fence 高水位，接管方在激活前吸收它。

同时进行中的握手 key 数以 `residents.capacity.instances` 为界，超出直接 `Busy`。每个 in-flight 条目带一个 takeover window 长度的 TTL，由租约 tick 周期清扫，因此放弃或超时的握手不会永久占用预算。

`KIND_RESIDENT_RELEASE` 的应答结构是 `{outcome, fence}`。这是不兼容的 wire 变更：集群内不能同时运行携带 fence 与不携带 fence 的两种 binary，滚动升级必须整批替换。

## 7. 容错边界

- 进程 crash：chitchat failure detector（phi 8，gossip 500ms）把它移出 membership；新 owner 通过 lease_wait 或 release 握手接管。crash 前未落盘的状态丢失。
- 进程冻结：租约在 `lease_ttl` 内过期，冻结期间与恢复后到重新验证视图之间零服务；恢复后全部残留实体以 `Relocated` 停用，再按恢复后的视图重新放置，冻结期间在别处激活的实例不会与残留实例并存服务。
- 少数派分区：degraded，新调用一律 `Unavailable`，已激活实体保持驻留直到分区恢复后视图重算、被判定 `Relocated` 或 `IDLE_TIMEOUT` 到期。
- 多数派：继续放置并在少数派上的旧实例仍驻留时激活新实例；两边不会同时处理调用，但旧实例进行中的 `handle` 不被抢占。存储层的 compare-and-set 加 `fence()` 是防止旧实例晚到写入的最后一道防线。
- 时钟偏斜：`fence()` 的跨节点单调性在跳过 release 握手的接管路径上依赖「接管方激活秒 > 前任激活秒」。集群时钟偏斜超过一个 takeover window 时该前提不成立，旧 owner 的晚到写入可能挤掉新 owner。这是 fence 合同唯一的外部依赖，见第 3.1 节。
- 网络分区下的多进程行为在真实进程 harness 中的验证状态为 `UNKNOWN`（本仓库进程 harness 覆盖冻结与 crash，不覆盖分区；见第 10 节）。
- `fabric.placement.quorum` 配得不是活节点数的多数派时，对称分区两侧可以同时成立 agreement 并各自激活同一实体。运行期信号是 `kxed_fabric_placement_quorum_undersized`，不 fail-closed。

## 8. 配置

| Config key | Environment key | 默认值与范围 |
|---|---|---|
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` |
| `residents.capacity.instances` | `KXED__RESIDENTS__CAPACITY__INSTANCES` | `16384`，范围 1..=262144 |
| `residents.capacity.mailbox` | `KXED__RESIDENTS__CAPACITY__MAILBOX` | `64`，范围 1..=4096 |
| `residents.capacity.id_bytes` | `KXED__RESIDENTS__CAPACITY__ID_BYTES` | `8MiB`，范围 1..=256MiB |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.activate_timeout` | `KXED__RESIDENTS__ACTIVATE_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.deactivate_timeout` | `KXED__RESIDENTS__DEACTIVATE_TIMEOUT` | `2s`，范围大于 0 且不超过 `30s`，且不大于 `call_timeout` |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m`，不超过 `24h`；`0s` 常驻。只对省略 `idle` 的 `#[resident]` 声明生效，声明里写了 `idle` 就以声明值为准 |
| `residents.placement.lease_tick` | `KXED__RESIDENTS__PLACEMENT__LEASE_TICK` | `500ms`，范围 `50ms`..=`5s` |
| `residents.placement.lease_ttl` | `KXED__RESIDENTS__PLACEMENT__LEASE_TTL` | `3s`，不超过 `60s` 且 `>= 4 * lease_tick` |
| `residents.placement.claim_grace` | `KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE` | `1s`，不超过 `30s` |
| `residents.placement.release_timeout` | `KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT` | `1s`，不超过 `60s` 且 `< call_timeout` |
| `residents.placement.max_redirects` | `KXED__RESIDENTS__PLACEMENT__MAX_REDIRECTS` | `3`，范围 0..=8 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `1`；`seeds` 非空时必须 `>= 2`，`seeds` 为空时必须为 `1` |

越界或跨字段矛盾由 `ResidentSettings::validate` fail-closed 拒绝，错误只含字段名不回显配置值。

部署资产中的 quorum：compose `split` 两进程为 `2`；k8s `app` 两副本为 `2`，`split` 四副本为 `3`；EC2 `public` 与 `background` 各 env 文件按实例数写死；rollback overlay 单副本清空 seeds 并设为 `1`。`cargo xtask ec2-env-contract` 与 `cargo xtask kustomize-contract` 校验这些值与 seeds 的配对。

## 9. 指标

| 指标 | 类型 | 标签 |
|---|---|---|
| `kxed_resident_active`、`kxed_resident_instances_limit` | gauge | |
| `kxed_resident_activate_total` | counter | `outcome` = ok/business/panic/timeout |
| `kxed_resident_activate_reject_total` | counter | `reason` = capacity/degraded |
| `kxed_resident_deactivate_total` | counter | `reason` = idle/relocated/stopped/shutdown/superseded |
| `kxed_resident_deactivate_forced_total` | counter | |
| `kxed_resident_call_total` | counter | `outcome` = ok/business/activate/unavailable/busy/timeout/too_large/codec/superseded/closed/panic/not_registered/interrupted |
| `kxed_resident_mailbox_reject_total` | counter | `reason` = full/closed |
| `kxed_resident_mailbox_dropped_total` | counter | |
| `kxed_resident_notify_forwarded_total` | counter | |
| `kxed_resident_notify_dropped_total` | counter | `reason` = relocated/unavailable/codec/unregistered/mailbox/forward_failed |
| `kxed_resident_superseded_total`、`kxed_resident_redirect_total` | counter | |
| `kxed_resident_release_total` | counter | `outcome` = released/retained/absent/busy |
| `kxed_placement_epoch`、`kxed_placement_candidates`、`kxed_placement_degraded` | gauge | |
| `kxed_placement_degraded_reason` | gauge | `reason` = empty/over_limit/quorum |
| `kxed_placement_quorum_agreeing`、`kxed_placement_quorum_required` | gauge | |
| `kxed_placement_lease_expired_total` | counter | |
| `kxed_placement_lease_teardown_total` | counter | 租约失效后视图恢复时的全量回收次数 |
| `kxed_placement_unstable_identity` | gauge | `seeds` 非空但未显式配置 `fabric.node_id` 与 `fabric.generation` |
| `kxed_placement_readiness` | gauge | 1 表示放置面按 readiness 计为可用；0 表示本进程 `resident_hosting=true` 且连续 degraded 超过 30 秒 |
| `kxed_placement_claim_total` | counter | `outcome` = skipped/released/absent/retained/lease_wait/timeout/stale |

`ResidentService::metrics_snapshot()` 与 `placement_metrics_snapshot()` 提供同一份计数的类型化视图，供测试与 host 做值断言。`kxed_placement_readiness` 例外：它由 facade runtime 渲染，因为放置面是否计入 readiness 是 host 的判定而不是 `kxed-resident` 的内部状态。

## 10. 容量与验证

| 项 | 上限 |
|---|---:|
| 活进程 | 32 |
| 每进程激活实体 | `residents.capacity.instances` |
| 进行中的接管握手 key | `residents.capacity.instances`，每条带一个 takeover window 的 TTL |
| 每轮差分 sweep | 256，跨 tick 连续轮转直到覆盖全部激活实体 |
| wire payload | `kxed_fabric::MAX_PAYLOAD` |
| `ResidentId` | `MAX_RESIDENT_ID_BYTES` |

验证资产：

- `crates/fabric`：quorum 判定、投影指纹忽略负载只跟踪放置事实、两个真实进程收敛到同一指纹、`AskErr::Interrupted` 与发送前拒绝的区分。
- `crates/resident`：fence 的进程内单调与前任高水位吸收、接管门控的纳秒级边界、前任集合、握手 `(epoch, 租约代次)` 绑定与 stale、takeover window 的 1 秒下限；真实 gossip 上的 release 握手、notify 单跳转发与丢弃计数、租约失效后的全量回收、差分 sweep 的跨 tick 轮转、wire round-trip、配置 fail-closed、hosting 与 `tasks.execution` 的交叉 fail-closed。
- `crates/kxed`：facade 编译面、`residents` 配置 section、Cron owner 在 quorum 未成立时返回 `Unavailable`、放置面持续 degraded 后 `/readyz` 与 `kxed_placement_readiness` 的翻转。
- 多进程 harness `kxed-resident-orchestrator`（`benchmark/`，门禁表见 `BENCH.md` 第 3.5 节）：3 个真实进程上的稳态单 owner、SIGSTOP 接管、SIGCONT 恢复后的残留回收与重新握手、SIGKILL 接管、SIGTERM 清退，以全局计数账本断言不回退不重复，并断言同一 key 的每次接管 fence 严格递增；该 harness 开启 `fabric.psk`。网络分区 `UNKNOWN`。
