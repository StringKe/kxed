# 运行时心智模型

`kxed` 是 Rust backend framework。开发者在一份代码中编写 HTTP、WebSocket、业务 TCP、业务 UDP、Task、Cron、Event、Resident 和连接通知，构建一个 binary。它不是分布式框架产品、CLI 或文件生成器。

`N=1` 就是一台普通后端进程。增加进程只增加同构执行面，业务类型、handler 和提交 API 不变。成员身份、进程选择、迁移、选主、`NodeId`、`tell`、`ask` 和 `steal` 都属于运行时内部，不进入普通业务代码或 `kxed::prelude`。

## 1. 组合方式

facade crate `kxed` 提供可直接运行的完整默认 assembly：

- `App` 组合 HTTP、WebSocket、业务 TCP、业务 UDP 和运维端点；
- `TaskPlugin` 提供统一 Task 能力；
- Event 与 Presence 能力随 framework 一起工作；
- Fabric 提供进程内和进程间的有界执行底座；
- 官方集成和 custom Plugin 通过同一个生命周期图加入应用。

普通应用使用 `App::new()` 就得到这套 assembly，不需要逐个安装 framework 组件，也不存在需要应用选择的 framework plugin 集合。`App::plugin` 只用于应用明确增加的官方集成或 custom Plugin。

`kxed` 不是强制依赖边界。应用、替代 assembly 和第三方 Plugin 可以直接依赖 `kxed-core`、`kxed-task`、其他能力 crate、官方 `kxed-plugin-*` package 或第三方 package。facade feature 与 `kxed::plugins` 只提供相同公开类型的便利入口，不限制 direct package 组合。

```text
application
  |-- kxed facade -> complete framework assembly
  `-- direct assembly -> kxed-core + selected capability/plugin crates

framework/plugin lifecycle
  -> Fabric services
  -> bounded local and remote execution
```

两种组合方式共享同一 Plugin contract、Task contract 和协议语义，不形成 standalone 与 cluster 两套写法。

## 2. Fabric 与 Plugin 的边界

Fabric 是 Plugin 系统下方的 substrate，不是 Plugin。它负责内部 membership、session、mailbox、credit、ack、cancel、有界传输和内部路由。它不提供业务节点编程模型。

启动所有权固定为：

```text
typed config
  -> FabricKernel
  -> Plugin dependency graph
  -> framework transport admission
```

退出按相反依赖方向收口：先关闭公开 admission 和 Plugin 工作，再停止 Fabric。Plugin 不建立第二套成员网络，不自行绑定 framework listener，也不持有可以绕过生命周期的 Fabric handle。Task、Event 和 Presence 通过 framework 注入的窄接口使用 Fabric。

进程间能力是 N>1 的内部实现。请求落到哪个进程，普通 HTTP、WebSocket、TCP 和 UDP handler 就在哪个进程执行；只有显式 Task、result dispatch、Event、push、broadcast、Resident（`call`/`notify` 由 HRW 路由到 owner 进程）以及 Livecell（通过 Pinned 归址在集群内透明代理并在节点故障时通过 store 快照重挂恢复）可以使用跨进程路径。

## 3. Plugin 生命周期

Plugin 是编译进应用 binary 的 Rust module，不是动态库、安装包或生成文件。每个 Plugin 声明 concrete dependency、typed capability dependency、可选顺序和 typed state，manager 在执行 hook 前拒绝 duplicate、missing dependency、duplicate provider 和 dependency cycle。

统一生命周期如下：

```text
register
  -> build
  -> start resources
  -> ready and health barrier
  -> open admission
  -> reverse begin_drain
  -> reverse drain
  -> reverse shutdown
```

`build` 发布同步配置 state，`start` 获取异步资源并登记 owned service，`ready` 验证依赖真正可用。全部节点 ready 后才同时开放 service activation 和 admission。启动失败对已经启动的节点执行逆序 rollback，cleanup error 与原始错误一起返回。

退出是两轮独立的逆拓扑遍历。`begin_drain` 只停止接纳新工作，已接纳的工作继续；整轮返回之后才执行第一个 `drain`，`drain` 才等待在途工作收尾。两轮共享同一个 shutdown deadline，`begin_drain` 只占其中一段。需要子预算的 cleanup 从 `PluginDrain::total_budget()` 与 `slice(fraction, floor)` 派生，不写死常量。

运行期区分三个状态：

- activation：owned service 可以执行；
- admission：可以接纳新请求、Task 或消息；
- operational：资源仍可服务已经接纳的工作。

退出先关闭 admission，再等待在途工作，最后关闭 operational。一个 Plugin 的失败或超时不能跳过其他节点的 cleanup。

长期 async service 和动态有限 work 必须登记到所属 Plugin 的 managed task scope。每个 future 的单次 poll 有界且不执行 blocking I/O；deadline 到期后 manager abort 并 join 仍在运行的 async task。同步 CPU 或 blocking library 调用进入 process-scoped 有界 blocking pool。Rust 无法抢占已经开始的 blocking closure，因此这类 operation 必须自行限制输入、计算量和最长耗时，也不能依赖 App 或 Fabric shutdown 才能结束。

Plugin test harness 使用真实 dependency graph、typed config、state、health、managed task 和 shutdown clock。测试验证公开行为、失败回滚、readiness、drain 顺序和资源释放，不读取源代码字符串来证明产品正确性。

## 4. 统一 Config Repository

framework、能力 crate、官方 Plugin、第三方 Plugin 和应用配置都从一个 `ConfigRepository` 读取。底层解析复用 `config`、`dotenvy`、`serde` 和 `secrecy`；framework 只定义 namespace 所有权、覆盖顺序、typed schema、validation 和 secret-safe error，不重新实现 TOML、dotenv 或反序列化器。

覆盖顺序从低到高固定为：

1. 程序默认值。
2. `config/**/*.toml`。
3. `config/environments/<KXED_ENV>/**/*.toml`。
4. `.env`。
5. `.env.<KXED_ENV>`。
6. `KXED__<namespace>__<path>` 环境变量。
7. 显式 runtime override。

`KXED_CONFIG_DIR` 选择配置目录，`KXED_ENV` 默认 `local`。相对 TOML 路径形成 namespace，例如 `config/database.toml` 对应 `database.*`。一个 namespace 只有一个完整 schema owner；unknown field、反序列化失败、validation error、缺失 required secret 和 listener 冲突在启动前 fail closed。没有 schema owner 的应用 namespace 仍可作为 raw config 读取。

secret 使用 `SecretString` 等 redacted 类型，错误、日志、`Debug` 和 metrics 不输出明文。Plugin 通过 `ConfigSection` 声明并读取自己的 typed section，handler 不解析环境变量。

framework 使用独立 capability 开关裁剪同一个 binary 中的执行组件，不使用 `ROLE=all|gateway|worker` 或任何节点职责枚举：

| Config key | 默认值 | 控制内容 |
|---|---:|---|
| `server.public.enabled` | `true` | 业务 HTTP、WebSocket、TCP 和 UDP admission |
| `tasks.execution.enabled` | `true` | Normal 任务与 Map child 的执行；持久任务按数据库到期时间领取 |
| `tasks.scheduling.enabled` | `true` | Cron 扫描与 Map/MapReduce coordinator；显式内存模式另负责 At/After timer |

Task submission client、health、readiness、metrics 和内部接收防御始终存在。开关只改变本进程宣告和启动的 capability，不进入 Task 定义、handler 签名、Plugin identity 或业务分支。三项全开就是普通 backend。

## 5. 公开协议表面

### 5.1 HTTP

HTTP 直接使用 axum 的 Router、extractor、middleware、nest 和 merge。framework 保留：

- `GET /healthz`：进程存活；
- `GET /readyz`：配置、Fabric、Plugin、listener 和 admission 都可用；
- `GET /metrics`：Prometheus 文本指标。

业务 Router 不得占用这些路径。请求在最外层通过有界 semaphore 接纳，permit 持有到 response body 完成，因此 streaming body 也计入在途容量。业务容量满返回 503；运维端点使用独立的小型有界容量，不被业务流量耗尽。

HTTP pipeline 固定为：

```text
Security
  -> Session
  -> Authentication
  -> Authorization
  -> application before hooks
  -> Router
  -> application after hooks
```

pipeline 在启动时构建并 seal，不在每个请求扫描 Plugin registry。request context 共享一个 `Arc`，身份在认证阶段 write-once 注入，ORM、Redis、cache 和业务 state 从 typed App state 取得。

### 5.2 WebSocket

WebSocket 默认从 HTTP upgrade，也可使用独立 listener。每条连接由一个 lifecycle-owned task 管理 reader、handler 和 writer。outbound 同时受 item、connection bytes 和 process bytes 三层预算约束；同一 typed Event fan-out 共享 immutable `Bytes` 或 `Utf8Bytes` allocation，不为每个连接重复 serialization 或深复制。

连接支持接收 frame、发送 typed Event 或 bytes、绑定 uid、加入 topic 和幂等关闭。关闭信号独立于 data queue，先停止新发送和 handler，再在统一 deadline 内按序写完已接纳 frame，随后清理 uid、topic、permit 和 metrics。

### 5.3 业务 TCP

业务 TCP 与 Fabric TCP 是两套协议。默认 codec 使用 length-prefixed frame，应用可提供支持 partial read 和连续多 frame 的自定义 framer。reader、handler、writer、连接预算、close 和 Presence 生命周期与 WebSocket 共用同一套连接抽象。

writer 保留原始 `Bytes` 到物理写完成，并使用有界 vectored batch；framing header 与 payload 分段持有，不为拼帧复制整份 payload。codec error、超长 frame、read error 和 EOF 半帧终止该连接，不把半条消息交给业务。

### 5.4 业务 UDP

一个 UDP 数据报触发一次有界 handler。reply 使用原始 bytes 或 typed Event；全部地址共享固定 writer queue 和 process byte budget，不为每个来源创建 channel 或 task。地址 bind 进入 Presence，并在 idle expiry、显式 unbind 或 shutdown 时释放。

UDP 不承诺连接、有序或可靠交付。需要确认、重试和幂等的业务协议由应用在 payload 层定义。

## 6. 唯一 Task 能力

Task 是后台工作、一次性定时工作、延时工作、周期工作和分布式计算的唯一产品模型。`kxed-task` 拥有声明 registry、提交、调度、队列、执行、重试、取消、结果、graph coordinator、metrics 和 drain；`TaskPlugin` 是这一整套能力唯一的 Plugin lifecycle owner。

facade 自动安装 `TaskPlugin`，普通应用不注册它。direct assembly 可以直接依赖 `kxed-task` 并把同一 `TaskPlugin` 放入自己的 Plugin graph。Cron、Map 和 MapReduce 都不是 Plugin，也不进入 Fabric kernel。

facade 默认 assembly 为三种 Task mode 和四种 trigger 安装持久执行。应用通过 `tasks.storage` 配置数据源，或用 `App::task_store` 注入存储，选择与进程数量无关。共享数据库与 namespace 的实例自动分担工作。持久 Cron 在事务中接纳 occurrence 并推进游标，图任务保存 mapper 完成态和有序子结果，供接管者恢复。`TaskService::new` 和未安装存储的独立 TaskPlugin 提供显式内存执行。配置、容量和恢复语义见 [Task 存储协议](../capabilities/task/STORAGE.md)。

Task 只有两个正交维度：

| 维度 | 值 | 含义 |
|---|---|---|
| trigger | `Now` | 接纳后立即进入可执行队列 |
| trigger | `At` | 在绝对时间到期后进入可执行队列 |
| trigger | `After` | 在相对延时到期后进入可执行队列 |
| trigger | `Cron` | 每个到期 occurrence 创建一个新的 Task instance |
| mode | `Normal` | 执行一次普通 Task handler |
| mode | `Map` | map root 产生 Normal child，等待全部 child terminal 后结束 |
| mode | `MapReduce` | 复用 Map child flow，再执行一次 ordered bounded reduce |

任何 trigger 都可以创建任何 mode。trigger 只决定何时创建 instance，mode 只决定 instance 如何执行。runtime 不按 trigger 或 mode 分裂 queue、plugin、生命周期或指标族。

### 6.1 身份和提交

`submit`、`submit_at` 和 `submit_after` 的 fresh admission 接纳一个 Task instance，返回 opaque `TaskId` 和 `TaskHandle<T>`。命中幂等记录时复用已有 Task。业务可以保存 id、typed 查询、等待或取消，但不能从 handle 取得进程身份或路由。`schedule_cron` 注册计划并返回 `CronHandle<T>`，同内容重复注册复用已有计划；每个 accepted occurrence 才产生独立 Task。默认持久模式提交成功表示数据库已确认接纳，不表示 handler 已成功。显式内存模式只确认本机有界队列接纳，不提供崩溃恢复。

Task definition 使用稳定 type identity 和显式 versioned payload schema。启动统一校验 duplicate kind、reserved kind、缺失 handler、mode/child contract、payload/result 上限和 Cron expression。payload 在 admission 编码一次为共享 `Bytes`，以实际 encoded bytes 精确取得 permit；queue、timer、retry、child graph 和 handoff 后续只移动或 O(1) clone 同一 allocation。N=1 只跳过 socket 与 Fabric frame，不跳过这次统一编码和 handler 前解码。

`TaskOptions` 冻结 execution deadline、重试策略、bounded idempotency key 和显式 cancellation linkage；总相对执行时限与单 attempt 时限的上限都是 24h。handle Drop 不取消 Task，Map/MapReduce child 始终链接 root 取消。`cancel()` 与完成竞争同一个终态提交，重复取消已取消任务返回 `Cancelled`，其他终态返回 `TooLate`。持久控制错误返回 `Storage`，显式内存 owner 不可达返回 `OwnerUnavailable`，两者都不改变已确认状态。重试策略限制 Normal handler 的 attempt、backoff、deadline 与失败类别，mapper/reducer 业务失败不隐式重试。故障接管可能重复执行未确认的业务，有副作用的 handler 必须用 TaskId 或业务 key 保证幂等。

非空 idempotency key 以声明 identity 和 key 为 scope。retention 内相同输入及 frozen options 复用已有 Task，不同内容返回 `IdempotencyConflict`。默认持久模式在同一数据库与 namespace 内跨进程、跨重启去重；显式内存模式仅在提交进程内去重。linked token 的 fingerprint 只记录有无，首个 token 是 canonical linkage；已经取消的 token 在编码前拒绝。存储终态与外部副作用不是同一个事务，业务条件写和 outbox 仍由应用负责。

`TaskService::lookup::<T>(TaskId).await` 在所有进程上使用相同 API，并校验声明 identity 与 schema version。持久查询直接访问共享存储，确认不存在或已过期才返回 `NotFound`，查询失败返回 `Storage`；显式内存模式还可能返回 `OwnerUnavailable`。Cron 使用 `lookup_schedule::<T>(CronScheduleId).await`，occurrence 查询按有界页返回 typed handle。`TaskHandle<T>::result()` 返回共享的 `Arc<TaskOutcome<T>>`；读取错误不是 Task 终态。

持久模式在数据库确认后返回 handle，恢复执行时预留本机容量；图协调器在领取前预留图内存。结果提交后释放本机配额，数据库按 TTL 保留结果。显式内存模式在返回 handle 前预留输入、协调器、幂等与最大结果容量，并在完成时缩减到实际结果大小。child 结果在 root 需要时不能过期；持久读取不消费结果，使 reducer 可以重放。

一次性提交可以冻结 absolute deadline 或 relative execution timeout。Cron schedule 只接受 relative timeout，并拒绝进程内 linked cancellation；每个 occurrence 被接纳时生成自己的 absolute deadline。`TaskContext::origin()` 以 `TaskOrigin::Instance` 或 `TaskOrigin::Cron` 表达来源，不暴露执行进程或路由。

### 6.2 Normal

Normal 状态机为：

```text
admitted -> scheduled -> queued -> running
         -> Succeeded | Failed | Cancelled | DeadlineExceeded | Lost
```

Now 跳过等待时间但不绕过 admission。过去或等于当前时刻的 At 等价于 Now；`After(Duration::ZERO)` 是 `InvalidTrigger`，在 encode 和 TaskId 分配前同步拒绝。其他 At 与 After 到期时把同一 payload `Bytes` 移入 ready queue，不重新序列化。

`CronSchedule::parse` 只接受 UTC 5、6 或 7 field expression；5 field 补 seconds 与 year，6 field 补 year，拒绝 TZ prefix、命名 timezone 和 local-time 解释。持久 Cron 按数据库时间扫描，Task 接纳、occurrence 和游标在同一事务中提交。重启后按批次补跑，取消在数据库确认后阻止后续 occurrence，已经接纳的 Task 继续执行。同内容重建使用相同计划 id 和新 incarnation，旧 handle 不影响新代次。显式内存模式使用 HRW、Seen window 和成员确认，不回放整个执行面停止期间的 occurrence，具体限制见 SPEC。

### 6.3 Map

Map root 的 map stage 通过异步有界 emitter 逐个产生 Normal child。每个 child 必须带稳定 child key 和递增 ordinal；存活的 root owner 在自身 result/dedupe retention 内拒绝重复 key。child 不能是 Map 或 MapReduce，避免无界递归 graph；该去重不等于业务副作用 exactly-once。

emitter 在 child count、payload bytes、graph bytes 或 queue capacity 达到上限时 backpressure，不能先收集一个无界 `Vec` 再提交。map stage 显式 close 后，root 等待全部已接纳 child 进入 terminal，并形成固定大小 `MapReport { accepted, succeeded, failed, cancelled, deadline_exceeded, lost, attempts }`，五个 terminal 计数之和等于 accepted。全部 child 成功时 root 返回 `Succeeded(report)`；任一 child 非成功时返回 `Failed(TaskFailure::Children { report })`，调用方仍可取得摘要。报告不包含 child list、key、result 或 error，Map 也不执行 reduce；mapper failure、root cancel、root deadline 或 root Lost 形成各自 root outcome。

### 6.4 MapReduce

MapReduce 复用 Map 的 emit、去重、Normal child、等待和取消。mapper sealed 且全部 child terminal 后，coordinator 按 ordinal 向 reducer 提供 typed child outcome；成功与失败可以混合。持久模式保存 mapper 完成后的 Task 值，接管者从该值和完整结果序列重新执行 reducer，最终只有一个 root 终态生效。

图限制单项字节、总字节、child 数量、并发数和重排窗口。reducer 流式读取有序 outcome，不在框架内收集全部结果。持久读取保留数据库记录直到 root 不再需要；显式内存读取释放已消费的 graph pin。mapper 失败、未 seal 或 root 已终止时不执行 reduce。正常 shutdown 保留持久图供恢复，不提交业务取消。

MapReduce 的 deadline 覆盖 map、child、ordered wait 和 reduce 全流程。取消先停止新 child admission，再尽力取消 queued/running child 并释放 result permit。已经发生的外部副作用仍由业务幂等保证。

### 6.5 N>1 调度

Task runtime 从 Fabric 的有界 capability snapshot 选择 accepting executor，业务不能指定进程。选择只读取 lock-free snapshot 和 queue load，不在每次提交扫描、复制或排序全部成员。local 和 remote 路径都复用 admission 已经生成的 payload `Bytes`；remote 只增加有界路由 metadata 和 Fabric frame，不重新编码业务 payload。

持久任务由数据库租约确定当前执行者，没有全局 leader。新实例自动领取合格任务，旧租约不能续租或结算。退出停止接纳和领取，未完成任务、未到期 timer、Cron 游标及图状态保留，供其他进程恢复。显式内存模式的 owner 负责本机 timer 与图，退出窗口之外的 timer 被取消，进程整体消失后不接管或重建。

## 7. Event、Presence 与 Resident

### 7.1 Event

Event 是 typed、bounded、best-effort 的 server-side notification。一次 `emit` 对每个活进程的对应 handler 各尝试一次接纳，适合刷新本机 cache、更新进程内索引和触发观测，不保存历史，也不替代 Task。

每个 subscriber 有 item 和 byte budget，全部 subscriber 共享 process payload budget。同一次 fan-out 只持有一份 immutable body；每个 delivery 只增加 queue permit。decode failure 和 handler panic 隔离在 subscriber consumer 中并计入 metrics，随后继续处理下一条 Event。

`emit` 不向客户端连接写数据。客户端通知使用 Presence 的 `push` 或 `broadcast`。应用不能假设 Event 被每个进程处理一次就等于全局 exactly-once side effect。

### 7.2 Presence

Presence 是活动连接位置索引，不是用户数据库、设备历史或离线消息服务：

```text
connection bind(uid) -> runtime records connection location
push(uid, event) -> current owning process -> matching local connections
connection join(topic) -> process-local topic membership
broadcast(topic, event) -> active processes -> matching local connections
```

HTTP 用 `AppCtx`，连接 handler 用 `ConnCtx`，Task handler 用 `JobCtx::current()`；三者调用同一 `push`/`broadcast` 合同。`JobCtx` 不是 `TaskContext`：后者只描述当前 Task instance。uid、topic 和 payload 都有长度与总 bytes 上限。连接 rebind、unbind、close、UDP idle expiry 和 owner loss按单调 sequence 收敛。业务只能看到 opaque uid 和 typed result，不能看到 route 的 `NodeId`。跨进程接纳成功只表示远端有界路径已接纳，不表示客户端已经收到。

push 没有活动 route 时返回 `NoRoute`，不会写离线队列。broadcast 可能部分接纳；本机和远端 rejection 都进入低基数 metrics。需要可靠通知的业务把消息写入自己的持久存储，并在连接恢复后读取。

### 7.3 Resident

Resident 是有状态长期实体：账号、房间、会话这类需要串行处理且状态可以从存储重建的对象。业务实现 `Resident` trait 并用 `#[kxed::resident(...)]` 声明，通过 `ResidentRef<R>` 的 `call`/`notify` 访问：

```text
resident::<Room>(id).call(RoomCall::Join { .. }) -> owner process -> Room::handle
```

框架保证任意时刻同一 `(NAMESPACE, id)` 至多有一个激活实例，`handle` 串行执行；`N=1` 时 owner 恒为本机，`N>1` 时由放置视图上的 HRW 决定，视图变化时实体在旧 owner 以 `Relocated` 停用、在新 owner 重新 `activate`。框架不搬运内存状态：`activate` 从业务存储重建，`deactivate` 决定是否落盘，`ctx.fence()` 供存储层做 compare-and-set 乐观并发控制防脑裂写冲突。fence 的高 32 位是本次激活时刻的 unix 秒，低 32 位是同秒内自增；跨节点单调由「前任在 release 应答里回报 fence 高水位」和「接管窗口至少 1 秒」共同保证，前提是集群时钟偏斜小于一个 takeover window，因此生产部署必须开启 NTP 或等价时间同步。

多进程下放置只在参与者看到同一份成员视图时有效（`fabric.placement.quorum`），未达 quorum 的进程返回 `Unavailable` 而不是制造第二个 owner。`Timeout` 与 `Interrupted` 表示 owner 可能已经执行，是否重试由业务按幂等性决定。业务看不到 `NodeId` 或 owner 选择；完整合同见 [`RESIDENT.md`](RESIDENT.md)。

## 8. 有界资源与性能合同

kxed 不用无界 queue、task 或 result collection 隐藏压力。HTTP request、连接、Fabric frame、Task、Task graph、Event、Presence、Plugin task 和 blocking work 都同时限制 item 与 bytes。满载返回 typed rejection、503 或按协议定义丢弃，并记录稳定 metric。

热路径遵守以下所有权规则：

- immutable payload 使用 `Bytes`、`Arc<str>` 或 `Arc<T>` 做 O(1) clone；
- Task payload 在 admission 编码一次，并按实际 bytes 精确计费；
- queue、timer、retry、handoff 和 fan-out 只移动或 O(1) clone shared allocation；
- 不在 shard lock、registry lock 或 membership lock 内执行网络 I/O、encode 或 O(N) clone；
- membership、Presence 和 topic route 通过预计算的 `Arc` snapshot 读取；
- Map emitter、ordered reduce 和 writer batch 通过 permit 反压生产者。

公开 rejection 至少区分 `Busy`、`Closed`、`PeerDead`、`NoRoute` 和 `TooLarge`。接纳成功不是业务成功；timeout 不是业务未执行。retry 必须受次数和 deadline 约束，并使用 idempotency key。

Task 使用统一的 `kxed_task_*` 指标族，label 限定为 mode、trigger、outcome、route 和固定 reason。指标覆盖 admission、queue items/bytes、scheduled items、running、attempt、terminal outcome、cancel、handoff、graph child、result reservation、Cron schedule/occurrence、ordered outcome、reduce 和 duration。

## 9. 退出路径

`App::run()` 处理 SIGINT 和 SIGTERM；测试和嵌入通过可等待的 `Running` shutdown 使用同一流程：

1. readiness fail closed，并关闭 HTTP、WebSocket、TCP、UDP、Task、Event 和 Plugin work admission。
2. 全部 Plugin 按逆拓扑各跑一遍 `begin_drain`，只停止接纳；整轮返回后才进入 drain。
3. transport 停止 listener 并释放端口，在统一 deadline 内等待 HTTP body、连接 handler、writer 和 UDP work；deadline 到达时取消 HTTP 连接 owner 并等到取消完成，随后清理 Presence。
4. Task 关闭 external root gate 和 Cron occurrence admission。内存模式允许已接纳 Map/MapReduce root 继续提交自己的 Normal child、retry 和 settlement，并交接 Cron Seen window；退出窗口之后才到期的内存 At/After timer 被结算为 `Cancelled`。持久模式停止领取任务和扫描计划，等待已开始的存储操作，未提交终态的任务与计划保留供恢复。drain 完成或期限到达后关闭 internal gate，取消并等待本机 owned task，释放全部 permit。
5. Event、custom Plugin 和官方 Plugin 完成 drain；manager abort 并 join超时的 owned async task。
6. Plugin graph 逆拓扑 shutdown，聚合全部错误并释放 typed state。
7. Fabric 最后关闭 session、mailbox、ack、cancel、membership 和 owned task。

显式 shutdown 幂等。强制终止不保留内存 Task、Event 或连接通知。安装持久存储的 Task 和 Cron 按数据库已提交记录恢复，业务副作用仍需幂等。完整 drain 依赖可等待 shutdown，不依赖 `Drop` 猜测异步完成。

## 10. 官方集成、测试与部署边界

官方 integration package 提供成熟生态能力并完整进入 Plugin lifecycle：

| 能力 | 实现 |
|---|---|
| Security | tower-http、tower-governor 与可信代理边界 |
| Session | Tower Sessions 的 memory 或 Redis store |
| Authentication | JWT、bounded Argon2 和 request identity |
| Authorization | Casbin domain RBAC 和有界 decision cache |
| Cache | Moka 有界本机 cache |
| Redis | Fred pool、readiness 和 typed state |
| ORM | SeaORM 的 PostgreSQL、MySQL 或 SQLite connection |
| Server-Driven UI | `kxed-plugin-livecell` 把 `kxed-livecell` runtime 与可选的 `kxed-livecell-sdui` schema 层接进 lifecycle，合同见 [`LIVECELL.md`](LIVECELL.md) |

每个 package 可以由 `kxed` feature 便利暴露，也可以被应用或第三方 assembly 直接依赖。外部资源连接在 start 建立，ready 验证，`begin_drain` 停止接纳，drain 等待在途工作，shutdown 释放；request before/after hook 使用同一 sealed HTTP pipeline。

framework 验证分为四层：crate behavior test、Plugin/Task harness、真实进程协议与 shutdown smoke、release benchmark。Task合同门禁覆盖typed TaskId lookup、`Arc<TaskOutcome<T>>`共享、Lost、`ResultReadError::ResultExpired`、TaskOptions/retry/idempotency/linked cancellation、过去At、非法After(0)、UTC Cron normalization与schedule/occurrence cardinality、固定计数MapReport及其all-success/children-failure outcome、mixed child outcome reduce、result预留与graph pin、stale/duplicate settlement、双admission gate、execution/scheduling独立组合和全部permit release。测试必须从公开 API 观察状态、结果、metrics、socket 和退出行为，不把源代码文本、文件名或生成字符串当作运行正确性的证据。

`examples/` 展示 facade 和 direct package 的普通应用。`deploy/` 只提供 Docker Compose、NGINX、Caddy、EC2、Kubernetes Gateway API 和 Kubernetes Ingress 的可复制配置示例，不是 framework runtime 验收。任何 Kubernetes runtime 验证只允许在本机现有 OrbStack 集群显式使用 `--context orbstack`。
