# 术语表

kxed 文档里反复出现的术语在这里各给一句定义和主文档位置。定义只说明是什么，行为细节以主文档为准。英文术语按字母序排列，中文术语按拼音序排列在后。

## 英文术语

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| accepting | 本进程仍是有效的执行与放置成员。经 gossip 发布，plugin drain 全部结束时才变为假 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| AckBatch | Fabric 对 `tell_acked` 的批量确认，只证明帧已进入对端 mailbox，不证明 handler 已执行 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| admission | 接纳：在有界容量内决定是否收下一个请求、连接、Task 或帧，收不下时同步拒绝而不排进无界队列 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| assembly | 把 capability 与 plugin 装进同一个 `PluginManager` 的组合方式。facade 的 `App::new()` 是私有默认 assembly，应用也可以直接依赖各 crate 自己组装 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| Alpine CSP 子集 | Alpine CSP 构建能解析的表达式范围：单个表达式、字面量、成员访问、调用、运算与赋值，不含多语句、箭头函数、模板字符串与全局对象。服务端模板与 `.alpine()` builder 只能写这个子集 | [LIVECELL](LIVECELL.md#alpine-csp-子集) |
| ask、tell | Fabric 的两种发送原语。ask 等待一次应答，tell 只投递不等结果；都不进入 `kxed::prelude` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| attempt | Task 的一次执行尝试，在重试与接管之间单调递增；旧 attempt 的结算不能覆盖当前执行 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| begin_drain、drain | 停机的两轮逆拓扑遍历。`begin_drain` 只停止接纳新工作，全部返回后才执行 `drain` 等已接纳工作收尾 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| bootstrapping | 进程第一次成功刷新放置租约之前的状态。这期间调用方等待首次视图就绪，不立即失败 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| CallFailure | 跨能力出站调用错误共用的分类 trait：`code()` 与 `class()`（`FailureClass` 的 `NotExecuted`、`Indeterminate`、`Settled`），`is_retryable()` 与 `may_have_executed()` 由分类推出；HTTP 状态码由它推导，`NotExecuted` 一律 503 | [GUIDE 第 9 节](GUIDE.md#跨能力调用一览) |
| CallRetry | 按 `FailureClass` 重发一次调用的工具：`NotExecuted` 总是重发，`Indeterminate` 只在声明幂等时重发，`Settled` 不重发 | [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) |
| capability preset | 用 `server.public.enabled`、`tasks.execution.enabled`、`tasks.scheduling.enabled` 三个开关组合出的进程角色，例如 public 或 background。不是 API 或枚举 | [SPEC 第 10.3 节](SPEC.md#103-配置派生能力) |
| CommitUnknown | Task 提交时存储确认丢失，写入可能已生效。错误带 TaskId，HTTP 映射为 504，应查询或用原幂等键重提 | [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| credit | Fabric 每个 session 的发送信用，窗口 256 条。无信用时 tell 立即返回 `Busy` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| Cron schedule、occurrence | schedule 是一条 Cron 计划，由内容派生 `CronScheduleId`；occurrence 是它在某个时刻的一次触发，每次创建一个独立 Task | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| degraded | 放置面暂时不能决定 owner 的状态，原因取 `empty`、`over_limit`、`quorum`、`quorum_undersized`。degraded 期间不发放新归属 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| Departing | 进程优雅退出时在关闭 Fabric session 前发出的控制帧，对端据此确认它已主动离开 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| Expired | 持久 Task 终态记录过了 `tasks.results.ttl`、仍在宽限期内的状态。读成 410 `task_result_expired`，与从未存在或已回收的 404 区分 | [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果) |
| expected_nodes | `fabric.placement.expected_nodes`，部署声明的集群规模。没有显式 quorum 时 quorum 取 `expected_nodes / 2 + 1`；seeds 非空而两项都没给时启动失败 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| Fabric | 进程之间的内部传输底座，负责成员、session、本机投递与放置视图。不是 Plugin，也不是业务 API | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| facade | crate `kxed`：默认 assembly 与便利再导出，不复制能力实现 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| fence | Resident 每次激活发放的 64 位单调 token，业务用它对外部存储做条件写，挡住前任 owner 的迟到写入 | [RESIDENT 第 3.2 节](RESIDENT.md#32-fence-的单调性) |
| fuzz target | `fuzz/` 里针对一个不可信输入解码入口的 libFuzzer 入口，登记在 `kxed_fuzz::TARGETS`，由 `cargo xtask fuzz run` 运行 | [CONTRIBUTING](../CONTRIBUTING.md#fuzz) |
| generation | 进程身份的代次。同一 `NodeId` 重启后 generation 变化，旧代次的帧与结算不再生效 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| HRW | Rendezvous Hashing：在候选集上对 key 逐个打分，最高分者为 owner。加入一个节点只迁移约 `1/N` 的 key，没有全局选主 | [RESIDENT 第 5.1 节](RESIDENT.md#51-候选集与-hrw) |
| idempotency key | Task 提交时的幂等键。同一声明、同一 key、同一内容在保留期内复用已有 Task，内容不同返回 `IdempotencyConflict` | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| identity、kind、version | 跨进程 wire 的三元组。identity 是声明的稳定名字，kind 是 u16 路由号，version 是形状版本；三者对不上时接收侧拒绝 | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| incarnation | Cron 计划的代次。同内容重建复用 id 但取得新代次，旧代次的取消与宣告只作用于自己 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| Indeterminate | Task 远端执行的结局之一：请求已交出但结果未知，handler 可能已运行。默认不重试 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| kind（Event） | Event 的对外名字，写进 WebSocket JSON 信封的 `kind` 字段，取 `#[event(name = "..")]`，缺省为类型名；整个 binary 内必须唯一 | [SPEC 第 7.9 节](SPEC.md#79-event) |
| lease | 租约。Resident 放置的进程租约按 `residents.placement.lease_ttl` 过期，冻结的进程据此自然失去资格；持久 Task 的领取也由存储租约保护 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| LiveError | Livecell 组件错误类型，kind 为 `Invalid`、`Forbidden`、`NotFound`、`Conflict`、`Unconfirmed`、`Unavailable`、`Internal`，决定 wire code、HTTP 状态码与日志级别 | [LIVECELL 第 5 节](LIVECELL.md#组件错误) |
| Lost | Task 终态之一：执行者消失且无法恢复，或接管次数超过上限 | [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果) |
| membership | 经 chitchat gossip 维护的活进程集合，与 TCP session 状态分离 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| mesh | 活进程之间两两一条 TCP session 构成的网络 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| morph | Livecell 浏览器端按服务端返回的 HTML 就地更新 DOM 的方式 | [LIVECELL](LIVECELL.md) |
| NotExecuted | Task 远端执行的结局之一：handler 确定没有运行（目标拒绝、停机或未送达）。`RetryPolicy::fixed` 默认只重试这一类 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| Pinned | Livecell page 的放置方式：page token 里带铸造进程的 tag，只做精确查找，不随成员变化重新打分 | [LIVECELL 第 8.1 节](LIVECELL.md#81-状态位置与-pinned-归址) |
| Plugin | 实现 `kxed_core::plugin::Plugin` 的组件，经 `build`、`start`、`ready`、`begin_drain`、`drain`、`shutdown` 六个阶段进入统一生命周期 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| primed | 进程已经算出过第一份放置视图。未 primed 的进程处于 bootstrapping | [RESIDENT 第 9 节](RESIDENT.md#9-指标) |
| PSK | `fabric.psk`，全集群共享的预共享密钥，至少 32 字节；Fabric TCP 的 Noise 握手与 record 层、gossip 的 AEAD 封装都由它派生密钥，端点不全在回环时必须配置。集群只有组 PSK，没有单节点身份 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#fabricpsk-提供什么) |
| psk_accept | `fabric.psk_accept`，只用于接收的第二把钥。PSK 按三阶段滚动轮换时用它让新旧两组进程互通，发送一律用 `fabric.psk` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#密钥轮换) |
| quorum | 放置视图生效所需的指纹一致成员数（含本机），缺省由 `expected_nodes / 2 + 1` 推出，也可用 `fabric.placement.quorum` 显式给出。必须是活节点数的多数派 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| readiness | `/readyz` 的判定：listener 与运行时可接流量、plugin health 通过、放置面没有持续 degraded；承载 Resident 的进程还要求接管门控至少放行过一次，之后锁存 | [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| record 层 | Fabric TCP 在 Noise 握手之后的加密层：每条 record 是 u16 长度加 AES-256-GCM 密文，两个方向各用从 0 起的 nonce 计数器 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#安全与可观测性) |
| Remount | Livecell owner 丢失 page 后，浏览器带 store 快照与表单脏值在新进程重新挂载页面 | [LIVECELL 第 8.3 节](LIVECELL.md#83-状态恢复) |
| Resident | 进程集合上的有状态长期实体：每个 `(NAMESPACE, ResidentId)` 至多在一个进程上激活，调用严格串行 | [RESIDENT](RESIDENT.md) |
| Result dispatch | `#[dispatch]` 标注的一次请求响应函数，在具备执行资格的进程上执行并等待结果，不创建 TaskId | [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) |
| Seen window、tombstone | 显式内存 Cron 的去重窗口与已取消代次的记录，二者都有界 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| session（Fabric） | 一对活进程之间的一条多路 TCP 连接，承载 tell、ask、Reply 与控制帧 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| takeover window | `max(lease_ttl + claim_grace, 1s)`，release 握手结论的有效期 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| takeover settled | 接管门控已放行，`kxed_placement_takeover_settled` 为 1。承载 Resident 的进程在它第一次为 1 之前 `/readyz` 返回 503（`resident takeover pending`），之后锁存 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| TokenScope | 有状态 token 的授权范围：`Account`、`Abilities` 或 `Revoked`，受限 token 的权限是账户权限与 abilities 的交集 | [AUTH](AUTH.md#签发与使用) |
| Viewer | Livecell 运行时交给组件与 service 的可信访问者身份，不能由表单或事件里的字段构造 | [FLY](FLY.md#resource-与页面) |
| work_intake | 本进程是否接纳新的 dispatch 与 Task 执行。停机开始时变为假，对端把它移出选路，Resident 放置不受影响 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |

## 中文术语

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| 不握手下界 | `PLACEMENT_PROBE_TTL + lease_tick + 1s`，默认 4.5 秒。takeover window 不短于它时，稳定视图下的接管可以跳过 release 握手 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 承认键 | `*.allow_process_local_in_cluster`、`security.rate_limit.per_process_in_cluster` 这类配置键：显式承认集群里使用按进程分裂的存储是有意为之。不设时启动时已在集群中的进程拒绝启动；设了之后照常启动，运行期加入集群也不写 warn、不置分裂指标，行为不变 | [DESIGN 第 3.6 节](DESIGN.md#36-进程内状态的降级信号) |
| 持久模式 | Task 安装了共享 TaskStore 的模式：任务、计划、图与结果存在存储里，进程失效后由其他进程按租约接管 | [Task 存储协议](../capabilities/task/STORAGE.md) |
| 队列分组（queue） | `#[task(queue = "..")]` 把一类 Normal Task 的本进程并发限制在 `tasks.queues.<name>.concurrency` 之内，名额用尽时其他队列照常执行 | [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| 接管跨度 | takeover window 与离开保持期中较大者，默认 7.5 秒。新 owner 冷激活前至少要等满它或完成 release 握手 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 静默排除 | 连续 15 秒收不到某成员的放置探针、且被 quorum 个成员同时报告时，把它移出 Resident 与显式内存 Cron 的候选集 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| 离开保持期 | 不握手下界加 `lease_ttl`，默认 7.5 秒。从确认前任离开起算，等满后前任的租约一定已经失效 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 派生校验 | `Validator::from_schema`：按 schema 收集渲染一遍，取回实际渲染的字段集合作为服务端校验范围 | [SDUI](SDUI.md#校验与提交面) |
| 声明 identity | `#[task]`、`#[dispatch]`、`#[event]` 的跨进程身份，缺省 `<crate 名>::名字`，移动 module 不变，改 crate 名或类型名会变；`identity = ".."` 显式固定 | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| 事务内提交 | `TaskService::submit_in` 在调用方的 sea-orm 事务里接纳 Task，事务回滚则 Task 不存在，只支持 SQL 存储 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| 输入非法 | Fly 的 `ResourceErrorKind::Invalid`：改了输入才会成功，不可重试，与冲突和存储故障分开 | [FLY](FLY.md#resource-与页面) |
| 死信（Dead） | `#[task(dead_letter)]` 的失败终态：重试用尽、业务错误、panic、超时、编解码失败或接管用尽丢失时进入，按 `tasks.dead_letter_retention` 保留，可经 `TaskService::requeue_dead` 重新入队 | [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| 提交面 | `Dehydrator` 产出、交给 Resource `create` 与 `update` 的数据。默认从表单派生，只含白名单字段 | [SDUI](SDUI.md#校验与提交面) |
| 显式内存模式 | Task 没有安装 TaskStore 的模式：状态只在进程内存里，Cron 按 Fabric HRW 选 owner，进程消失即丢失 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| 形状指纹 | 宏从声明的字段 token 算出的 `u64`，经 Fabric 握手交换，发现改了形状却没抬 version 的对端；嵌套类型内部的变化捕获不到 | [SPEC 第 7.10 节](SPEC.md#710-wire-形状指纹) |
