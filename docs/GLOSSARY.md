# 术语表

kxed 文档里反复出现的术语在这里各给一句定义和主文档位置。定义只说明是什么，行为细节以主文档为准。

术语按读者分三节：写业务代码的人读第一节；部署和值班的人再读第二节；第三节是框架内部机制，排查 Fabric 与放置问题或改框架时才需要。第一节又分两部分：只写 HTTP、WebSocket、Task、Event 与 Resident 的后端读「后端能力」，用 Livecell、SDUI 或 Fly 写页面时再读「Livecell、SDUI 与 Fly」。每张表里英文术语按字母序在前，中文术语按拼音序在后。

第一次用 kxed、跟着 [上手教程](GUIDE.md) 写单进程应用时，先读这 10 条就够：facade、Reject、CallFailure、NotExecuted、Indeterminate、Resident、topic、Uid、声明 identity、持久模式。其余条目在用到对应能力或排查时再查；跑多进程前再读第二节的 seeds、expected_nodes、quorum、degraded、readiness、takeover settled 与进程内承认。

## 应用开发

### 后端能力

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| aliases | `#[task(aliases = ["old::Name"])]`：改名后的 Task 声明领取旧 identity 下未结束的持久记录，别名与新声明同 `version`；`#[on(E, durable, aliases = [".."])]` 让改名后的 durable 订阅者接回旧持久身份下的在途投递 | [SPEC 第 7.1 节](SPEC.md#71-封闭类型和声明) |
| attempt | Task 的一次执行尝试，在重试与接管之间单调递增；旧 attempt 的结算不能覆盖当前执行 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| begin_drain、drain | 停机的两轮逆拓扑遍历。`begin_drain` 只停止接纳新工作，全部返回后才执行 `drain` 等已接纳工作收尾 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| CallFailure | 跨能力出站调用错误共用的分类 trait，判定只有它一份实现：`code()`、`class()`、`retry_class()`、`is_retryable()`、`may_have_executed()`，分工见下方 [失败分类](#失败分类) | [GUIDE 第 9 节](GUIDE.md#跨能力调用一览) |
| CallRetry | 按 `FailureClass` 重发一次调用的工具：`NotExecuted` 总是重发，`Indeterminate` 只在声明幂等时重发，`Settled` 不重发 | [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) |
| CommitUnknown | Task 提交时存储确认丢失，写入可能已生效。错误带 TaskId，HTTP 映射为 504，应查询或用原幂等键重提 | [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| Cron schedule、occurrence | schedule 是一条 Cron 计划，分两种：`App::cron` 与 `declare_cron` 建的命名计划按名字对账，改内容是替换，删掉 `App::cron` 后下次启动取消；`schedule_cron` 建的内容计划由内容派生 `CronScheduleId`，改内容就是另一条计划。occurrence 是计划在某个时刻的一次触发，每次创建一个独立 Task | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| Expired | 持久 Task 终态记录过了 `tasks.results.ttl`、仍在宽限期内的状态。读成 410 `task_result_expired`，与从未存在或已回收的 404 区分 | [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果) |
| facade | crate `kxed`：默认 assembly 与便利再导出，不复制能力实现 | [SPEC 第 2 节](SPEC.md#2-应用依赖和入口) |
| fence | Resident 每次激活发放的 64 位单调 token，业务用它对外部存储做条件写，挡住前任 owner 的迟到写入 | [RESIDENT 第 3.2 节](RESIDENT.md#32-fence-的单调性) |
| idempotency key | Task 提交时的幂等键。同一声明、同一 key、同一内容在保留期内复用已有 Task，内容不同返回 `IdempotencyConflict` | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| Identity（认证身份） | `kxed::prelude::Identity`：认证 plugin 在一次请求或 WebSocket upgrade 上认证出的身份，含 guard、subject、可选 tenant 与 metadata，handler 用 `ctx.identity()` 取，没有认证 plugin 时为 `None`。与「声明 identity」无关 | [GUIDE 第 2 节](GUIDE.md#路由与错误参考)，认证见 [AUTH](AUTH.md) |
| identity（多义） | 文档与 API 里的 identity 有四种含义：认证身份 `Identity`（见上一行）；声明 identity（见「声明 identity」），含 durable 订阅者的持久身份，预检报告的 `identity:` 段、`DeclaredIdentity` 与 `IdentityKind` 列的是它，也一并列出 Resident 的 namespace 与消息名；`ResidentIdentity`，报 `#[resident]` 声明冲突时用的类型路径、namespace 与 wire 键三元组；`DeadLetterQuery::identity`、`TaskBacklog::identity` 这类按声明 identity 过滤或分组的字段。后三者都指声明，认证身份不参与选路与放置 | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| Indeterminate | 结果未知：请求已交出，对端可能已经执行，例如 `commit_unknown`、`*_timeout`、`*_interrupted`、`push_unconfirmed`。只在业务幂等时重发。同名的三处含义见 [失败分类](#失败分类) | [GUIDE 第 9 节](GUIDE.md#跨能力调用一览) |
| key（Task） | Task 里的 key 有两种：声明的 wire 键（`TaskSpec::KEY`，由声明 identity 派生的 `u64`，见第三节「wire 键」），`TaskRegistrationError::DuplicateKey` 在运行期注册时、`TaskRegistryError::DuplicateKey` 在全部声明安装时报它相撞；调用方给的字符串键，`ChildKey` 构造失败报 `TaskKeyError`，幂等键与亲和 key 越界报 `TaskOptionsError`。两类互不相关 | [SPEC 第 7.1 节](SPEC.md#71-封闭类型和声明) |
| kind（Event） | Event 的对外名字，写进 WebSocket JSON 信封的 `kind` 字段，取 `#[event(name = "..")]`，缺省为类型名；整个 binary 内必须唯一。它与跨进程信封用的声明 identity 是两个独立名字，`name` 只固定 WebSocket 上的 `kind` | [SPEC 第 7.9 节](SPEC.md#79-event) |
| kind（wire 与 Task 存储） | 除 Event 的 `kind` 外还有两种：Fabric 帧头的 wire kind，`0..=31` 是框架保留段，全部 `#[dispatch]` 共用 32；Task 存储记录的 `kind` 列，存的是声明的 64 位 wire 键（见第三节「wire 键」），必须大于 31。两者都不由业务填写 | [Fabric 传输](FABRIC-TRANSPORT.md#哪些流量跨执行面)、[Task 存储协议](../capabilities/task/STORAGE.md) |
| Lost | Task 终态之一：执行者消失且无法恢复，或接管次数超过上限 | [SPEC 第 7.2 节](SPEC.md#72-taskidhandle状态和结果) |
| NotExecuted | 确定没有执行：目标拒绝、容量满、停机或未送达，HTTP 一律 503，可以退避重发。同名的三处含义见 [失败分类](#失败分类) | [GUIDE 第 9 节](GUIDE.md#跨能力调用一览) |
| Plugin | 实现 `kxed_core::plugin::Plugin` 的组件：注册期 `declare`，再经 `build`、`start`、`ready`、`begin_drain`、`drain`、`shutdown` 进入统一生命周期，共用三种上下文 `PluginBuild`、`PluginRun`、`PluginStop` | [PLUGIN 第 3 节](PLUGIN.md#3-plugin-trait-的完整表面) |
| Presence | uid 到 WebSocket 连接位置的跨进程登记：`Ws::bind(uid)` 登记、`unbind()` 撤销，`push(uid, event)` 据此找到 uid 所在进程上的全部连接 | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| Reject | 一次投递没有被接纳的原因，目标 handler 未执行。`Ws::send_text`、`emit` 直接返回它，`PushError::Rejected` 与 `BroadcastError::Rejected` 内层带它。`Busy`、`Closed`、`PeerDead` 可以重发，转成 503；`NoRoute` 404、`TooLarge` 413、`Encode` 500 不可重发 | [GUIDE 第 2 节](GUIDE.md#路由与错误参考)，语义见 [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| Resident | 进程集合上的有状态长期实体：每个 `(NAMESPACE, ResidentId)` 至多在一个进程上激活，调用严格串行；每种消息写一个带 `#[handles]` 的 `impl Handles<M>` | [RESIDENT](RESIDENT.md) |
| Result dispatch | `#[dispatch]` 标注的一次请求响应函数，在具备执行资格的进程上执行并等待结果，不创建 TaskId | [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) |
| Settled | 结局已定，原样重发得到同样结果，例如 4xx 业务拒绝、`resident_business`。`CallRetry` 与持久重试都不重发，例外见 [失败分类](#失败分类) | [GUIDE 第 9 节](GUIDE.md#跨能力调用一览) |
| TokenScope | 有状态 token 的授权范围：`Account`、`Abilities` 或 `Revoked`，受限 token 的权限是账户权限与 abilities 的交集 | [AUTH](AUTH.md#签发与使用) |
| topic | `Ws::join(topic)` 加入的命名连接组，成员只登记在连接所在进程；`broadcast(topic, event)` 投递到全部进程上加入了该 topic 的连接，尽力投递、不保证顺序 | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| Uid | `Uid(Bytes)`：业务自定的用户标识，`Ws::bind` 绑定、`push` 寻址；同一 uid 可以同时绑定多条连接 | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| Unconfirmed（push） | `push` 的结局之一：推送已交出但没有拿到投递确认，可能已送达也可能没有，错误码 `push_unconfirmed`，HTTP 504 | [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| 持久模式 | Task 安装了共享 TaskStore 的模式：任务、计划、图与结果存在存储里，进程失效后由其他进程按租约接管 | [Task 存储协议](../capabilities/task/STORAGE.md) |
| 持久订阅 | `#[on(E, durable)]` 的订阅者：`emit_durable` 为每个持久订阅者提交一个持久 Task，至少执行一次；普通 `emit` 不执行它们。订阅者用 `ctx.durable_delivery_key()` 对副作用去重，发布方用 `emit_durable_with_key` 让重发不重复投递。投递记录按订阅者的持久身份找回它，持久身份与「声明 identity」同一规则 | [SPEC 第 7.9 节](SPEC.md#79-event) |
| 队列分组（queue） | `#[task(queue = "..")]` 把一类 Normal Task 的本进程并发限制在 `tasks.queues.<name>.concurrency` 之内，名额用尽时其他队列照常执行 | [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| 具名监听 | `App::tcp(name, ..)` 与 `App::udp(name, ..)` 注册的业务 TCP、UDP listener，地址取 `server.tcp.listeners.<name>.bind` 与 `server.udp.listeners.<name>.bind` | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| 声明 identity | `#[task]`、`#[dispatch]`、`#[event]` 的跨进程身份与 `#[on(E, durable)]` 订阅者的持久身份，缺省 `<crate 名>::类型名或函数名`，移动 module 不变，改 crate 名或名字会变；`identity = ".."` 显式固定，Task 与 durable 订阅者改名后用 `aliases` 接回旧记录。`#[resident]` 的对应物是 `namespace`，缺省取类型名。与认证身份 `Identity` 无关；Event 的 `name` 只决定 WebSocket 上的 kind，改 Event 类型名时 `name` 与 `identity` 都要固定 | [SPEC 第 3 节](SPEC.md#3-app-组合根) |
| 事务内提交 | `TaskService::submit_in` 在调用方的 sea-orm 事务里接纳 Task，事务回滚则 Task 不存在，只支持 SQL 存储 | [SPEC 第 7.4 节](SPEC.md#74-deadlineretry-和幂等) |
| 死信（Dead） | `#[task(dead_letter)]` 的失败终态：重试用尽、业务错误、panic、超时、编解码失败或接管用尽丢失时进入，按 `tasks.dead_letter_retention` 保留，可经 `TaskService::requeue_dead` 重新入队 | [SPEC 第 7.11 节](SPEC.md#711-死信优先级与队列分组) |
| 显式内存模式 | Task 没有安装 TaskStore 的模式：状态只在进程内存里，Cron 按 Fabric HRW 选 owner，进程消失即丢失 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| 形状指纹 | 宏从声明的字段 token 算出的 `u64`，经 Fabric 握手交换，发现改了形状却没抬 version 的对端；嵌套类型内部的变化捕获不到 | [SPEC 第 7.10 节](SPEC.md#710-wire-形状指纹) |

#### 失败分类

失败判定只有 `CallFailure` 一个入口。按要回答的问题查下表，每个问题只看一个方法或一道闸门：

| 要回答的问题 | 看什么 | 怎么判定 | 谁在用 |
| --- | --- | --- | --- |
| 调用方能否立即原样重发同一次调用；返回哪个 HTTP 状态码 | `class()`，取值 `FailureClass` 的 `NotExecuted`、`Indeterminate`、`Settled` | `NotExecuted` 一律 503，`Indeterminate` 是 502、504 或 500，`Settled` 用错误自己的状态码；其余方法的缺省值都由它推出。`is_retryable()` 只是 `class() == NotExecuted` 的布尔简写，Fabric 的 `Reject` 与存储层 `TaskStoreError` 的同名 inherent 方法结论相同 | `CallRetry`、`call_failure_status`、`app_err_of` |
| 失败后框架要不要退避再执行一次（持久重试） | `retry_class()` | 缺省等于 `class()`。与 `class()` 不同的来源有三种：没有记录分类的 `AppErr` 5xx（`AppErr::internal`、io 错误，503 除外）是 `Indeterminate`；seaorm `DbError` 未归类的库错误（code `database_error`，`class()` 为 `Settled`）是 `Indeterminate`，`?` 成 `AppErr` 后结论不变；`transparent` 包装与 `ResidentCallError::Activate` 委托内层。`Settled` 不重试 | durable 订阅、`NormalTask::should_retry` 的缺省实现、Fly `resource_error_of` |
| 副作用是否可能已经提交，重发前要不要先核对结果 | `may_have_executed()` | 缺省等于 `class() == Indeterminate`；没有记录分类的 `AppErr` 5xx（503 除外）与 seaorm `DbError` 的 `database_error` 为真，与 `retry_class()` 同一依据；`#[derive(CallFailure)]` 的 `Settled` 变体缺省为真，写 `executed = false` 才为假；`AppErr::new` 构造的 4xx 为假。不影响重试判定 | 业务的重发逻辑 |
| 客户端按什么分支 | `code()` | `CallFailure::code` 返回 `'static`，没有 code 或 code 来自 wire 时为 `app_error`；`AppErr` 的 inherent `code()` 返回 `Option<&str>`，含从 wire 解码的 code。与分类无关 | 响应 JSON 的 `error` 字段 |
| Task 一次 attempt 的哪类失败进入重试（第一道闸门） | `RetryPolicy` 选入的 `RetryableFailure` 类别 | 声明缺省 `RetryPolicy::none()` 不重试；`fixed` 与 `exponential` 缺省只选入 `NotExecuted`；`at_least_once()` 选入 `RetryableFailure::AT_LEAST_ONCE`，即除 `Codec` 外全部；`with_retryable_failures` 整体替换 | `#[task(retry = "at_least_once")]` 设声明缺省，提交点 `TaskOptions::with_retry` 覆盖；durable 订阅固定用 `at_least_once()` |
| 选入 `Business` 后这个业务错误是否重试（第二道闸门） | `NormalTask::should_retry(&error)` | 缺省 `error.retry_class() != FailureClass::Settled`，覆写时其余情况交回这条；两道闸门都放行才重试 | Task 声明 |
| 错误类型没有实现 `CallFailure` 时怎么办 | 编译期约束 | durable 订阅与声明 `retry = "at_least_once"` 的 Task：编译失败，首行指出该类型的失败分类未知；只在提交点 `with_retry` 选入 `Business` 的 Task：一律重试 | 给错误加 `#[derive(kxed::CallFailure)]` 或转成 `AppErr` |

`NotExecuted` 与 `Indeterminate` 在三个枚举里同名，含义按出处区分：`FailureClass` 的是 `class()` 与 `retry_class()` 的取值；`RetryableFailure` 的是 Task 远端执行确定没运行与结果未知这两类 attempt，不读 `class()`；`TaskFailure` 的是没选入或重试用尽后的 Task 结局，可重试错误用尽次数时是 `RetryExhausted`，`should_retry` 判为永久的是 `Business`。

例如 handler 写 `.map_err(AppErr::internal)?`，同一个 500 得到三种结论，各自来自上表的不同行：`class()` 是 `Settled`，因为没有记录分类的 `AppErr` 按状态码定 `class()`，只有 503 是 `NotExecuted`、502 与 504 是 `Indeterminate`，500 落到 `Settled`，所以 `CallRetry` 不立即重发；`retry_class()` 是 `Indeterminate`，因为没有记录分类的 5xx 分不出确定性错误与已提交副作用后的瞬时故障，durable 订阅据此退避重试；`may_have_executed()` 为真，与 `retry_class()` 同一依据，业务不能把它当作确定没执行。Task 还要先过第一道闸门：声明缺省不重试，`RetryPolicy::fixed` 也没有选入 `Business`；声明 `#[task(retry = "at_least_once")]` 或用 `with_retryable_failures` 选入 `Business` 后，第二道闸门按 `retry_class()` 放行。只想知道写什么时，看 [GUIDE 第 4 节的决策表](GUIDE.md#重试与错误分类)。框架错误与 plugin 错误转成 `AppErr` 时经 `AppErr::with_failure` 记下来源的分类，`?` 之后这些方法的结论不变。

### Livecell、SDUI 与 Fly

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| Alpine CSP 子集 | Alpine CSP 构建能解析的表达式范围：单个表达式、字面量、成员访问、调用、运算与赋值，不含多语句、箭头函数、模板字符串与全局对象。服务端模板与 `.alpine()` builder 只能写这个子集 | [LIVECELL](LIVECELL.md#alpine-csp-子集) |
| LiveError | Livecell 组件错误类型，kind 为 `Invalid`、`Forbidden`、`NotFound`、`Conflict`、`Unconfirmed`、`Unavailable`、`Internal`，决定 wire code、HTTP 状态码与日志级别 | [LIVECELL 第 5 节](LIVECELL.md#组件错误) |
| morph | Livecell 浏览器端按服务端返回的 HTML 就地更新 DOM 的方式 | [LIVECELL](LIVECELL.md) |
| Remount | Livecell owner 丢失 page 后，浏览器带 store 快照与表单脏值在新进程重新挂载页面 | [LIVECELL 第 8.3 节](LIVECELL.md#83-状态恢复) |
| Viewer | Livecell 运行时交给组件与 service 的可信访问者身份，不能由表单或事件里的字段构造 | [FLY](FLY.md#resource-与页面) |
| 派生校验 | `Validator::from_schema`：按 schema 收集渲染一遍，取回实际渲染的字段集合作为服务端校验范围 | [SDUI](SDUI.md#校验与提交面) |
| 输入非法 | Fly 的 `ResourceErrorKind::Invalid`：改了输入才会成功，不可重试，与冲突和存储故障分开 | [FLY](FLY.md#resource-与页面) |
| 提交面 | `Dehydrator` 产出、交给 Resource `create` 与 `update` 的数据。默认从表单派生，只含白名单字段 | [SDUI](SDUI.md#校验与提交面) |

## 部署与运维

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| admission | 接纳：在有界容量内决定是否收下一个请求、连接、Task 或帧，收不下时同步拒绝而不排进无界队列 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| backend auto | `session.backend`、`cache.backend`、`security.rate_limit.backend` 的缺省值：`redis.url` 非空时用 Redis，否则用进程内实现 | [SCALING](SCALING.md#扩容前后对照) |
| bootstrapping | 进程第一次成功刷新放置租约之前的状态。这期间调用方等待首次视图就绪，不立即失败 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| capability preset | 用 `server.public.enabled`、`tasks.execution.enabled`、`tasks.scheduling.enabled` 三个开关组合出的进程角色，例如 public 或 background。不是 API 或枚举 | [SPEC 第 10.3 节](SPEC.md#103-配置派生能力) |
| degraded | 放置面暂时不能决定 owner 的状态，原因取 `empty`、`over_limit`、`quorum`、`quorum_undersized`。degraded 期间不发放新归属 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| expected_nodes | `fabric.placement.expected_nodes`，部署声明的集群规模。没有显式 quorum 时 quorum 取 `expected_nodes / 2 + 1`；seeds 非空而两项都没给时启动失败 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| KXED_CONFIG_CHECK | 设为 `1` 时 binary 只加载并校验全部配置、不启动监听，通过退出 0，失败退出 78，用于发布前预检；`run()` 之前读配置的结果要交给 `App::exit_on_config_error`，直接用 `?` 时以 1 退出 | [CONFIGURATION](CONFIGURATION.md#配置预检) |
| lease | 租约。Resident 放置的进程租约按 `residents.placement.lease_ttl` 过期，冻结的进程据此自然失去资格；持久 Task 的领取也由存储租约保护 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| primed | 进程已经算出过第一份放置视图。未 primed 的进程处于 bootstrapping | [RESIDENT 第 9 节](RESIDENT.md#9-指标) |
| PSK | `fabric.psk`，全集群共享的预共享密钥，至少 32 字节；Fabric TCP 的 Noise 握手与 record 层、gossip 的 AEAD 封装都由它派生密钥，端点不全在回环时必须配置。集群只有组 PSK，没有单节点身份 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#fabricpsk-提供什么) |
| psk_accept | `fabric.psk_accept`，只用于接收的第二把钥。PSK 按三阶段滚动轮换时用它让新旧两组进程互通，发送一律用 `fabric.psk` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#密钥轮换) |
| quorum | 放置视图生效所需的指纹一致成员数（含本机），缺省由 `expected_nodes / 2 + 1` 推出，也可用 `fabric.placement.quorum` 显式给出。必须是活节点数的多数派 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| readiness | `/readyz` 的判定：listener 与运行时可接流量、plugin health 通过、放置面没有持续 degraded；承载 Resident 的进程还要求接管门控至少放行过一次，之后锁存 | [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| seeds | `fabric.seeds`：其他进程的 gossip 地址列表，gossip 端口缺省是 cluster 端口加 1。非空时进程按集群成员启动，要求给出 `expected_nodes`，并对进程内数据面做集群判定 | [GUIDE 第 8 节](GUIDE.md#8-跑多进程) |
| takeover settled | 接管门控已放行，`kxed_placement_takeover_settled` 为 1。承载 Resident 的进程在它第一次为 1 之前 `/readyz` 返回 503（`resident takeover pending`），之后锁存 | [RESIDENT 第 5.3 节](RESIDENT.md#53-租约与-degraded) |
| tasks.cron.generation | `App::cron` 声明的代次（`KXED__TASKS__CRON__GENERATION`，缺省 0）。每次发布递增，旧代次的进程不改写、不取消更高代次的计划；回退时要让旧声明重新生效就配一个更高的值 | [GUIDE 第 5 节](GUIDE.md#更换或取消计划) |
| trusted_proxy | 请求来源的采信策略。`security.trusted_proxy.policy` 取 `unset`、`peer` 或 `forwarded_headers`，业务端口离开回环时必须显式写；Livecell 与 Fly 的同名键缺省 `inherit`，跟随 Security | [SECURITY](../SECURITY.md) |
| 代次（多义） | 三个不同的概念：进程身份的 generation（Fabric，见框架内部机制一节）、Cron 计划的 incarnation（同内容重建复用 id 时取得的新代次）与部署配置的 `tasks.cron.generation`（`App::cron` 声明的发布代次）。日志与配置里的 `generation` 按出处区分 | [GUIDE 第 5 节](GUIDE.md#更换或取消计划) |
| 活进程上限 | 放置面最多 32 个活进程。超过时 Resident 与显式内存 Cron 拒绝新的激活，其余协议面照常服务 | [SCALING](SCALING.md#32-个活进程上限) |
| 接管门控 | 新 owner 冷激活 Resident 前的等待：完成与前任的 release 握手，或等满接管跨度（见第三节 takeover window、接管跨度）。门控第一次放行即 takeover settled | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 进程内承认 | `fabric.allow_process_local` 列出的数据（`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`）：承认集群里它们按进程各存一份。未列出而落到进程内实现时，带 seeds 启动的进程拒绝启动 | [SCALING](SCALING.md#进程内数据的判定) |
| 运维端口 | `server.management.bind`：`/healthz`、`/readyz`、`/metrics` 只在这里应答，业务端口离开回环时必须配置 | [deploy](../deploy/README.md#运维端口) |

## 框架内部机制

| 术语 | 定义 | 主文档 |
| --- | --- | --- |
| accepting | 本进程仍是有效的执行与放置成员。经 gossip 发布，plugin drain 全部结束时才变为假 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| AckBatch | Fabric 对 `tell_acked` 的批量确认，只证明帧已进入对端 mailbox，不证明 handler 已执行 | [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义) |
| ask、tell | Fabric 的两种发送原语。ask 等待一次应答，tell 只投递不等结果；都不进入 `kxed::prelude` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| assembly | 把 capability 与 plugin 装进同一个 `PluginManager` 的组合方式。facade 的 `App::new()` 是私有默认 assembly，应用也可以直接依赖各 crate 自己组装 | [SPEC 第 3.1 节](SPEC.md#31-plugin-系统) |
| credit | Fabric 每个 session 的发送信用，窗口 256 条。无信用时 tell 立即返回 `Busy` | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| Departing | 进程优雅退出时在关闭 Fabric session 前发出的控制帧，对端据此确认它已主动离开 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| Fabric | 进程之间的内部传输底座，负责成员、session、本机投递与放置视图。不是 Plugin，也不是业务 API | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| generation | 进程身份的代次。同一 `NodeId` 重启后 generation 变化，旧代次的帧与结算不再生效 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| HRW | Rendezvous Hashing：在候选集上对 key 逐个打分，最高分者为 owner。加入一个节点只迁移约 `1/N` 的 key，没有全局选主 | [RESIDENT 第 5.1 节](RESIDENT.md#51-候选集与-hrw) |
| incarnation | Cron 计划的代次。同内容重建复用 id 但取得新代次，旧代次的取消与宣告只作用于自己 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| membership | 经 chitchat gossip 维护的活进程集合，与 TCP session 状态分离 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| mesh | 活进程之间两两一条 TCP session 构成的网络 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| Pinned | Livecell page 的放置方式：page token 里带铸造进程的 tag，只做精确查找，不随成员变化重新打分 | [LIVECELL 第 8.1 节](LIVECELL.md#81-状态位置与-pinned-归址) |
| record 层 | Fabric TCP 在 Noise 握手之后的加密层：每条 record 是 u16 长度加 AES-256-GCM 密文，两个方向各用从 0 起的 nonce 计数器 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#安全与可观测性) |
| Seen window、tombstone | 显式内存 Cron 的去重窗口与已取消代次的记录，二者都有界 | [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| session（Fabric） | 一对活进程之间的一条多路 TCP 连接，承载 tell、ask、Reply 与控制帧 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md) |
| takeover window | `max(lease_ttl + claim_grace, 1s)`，release 握手结论的有效期 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| trace context | 跨进程帧上可选的 25 字节 trace id、span id 与 flags，Event、Resident 调用与 Task 执行帧带上它，对端 span 与入站请求同属一个 trace | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#trace-context) |
| work_intake | 本进程是否接纳新的 dispatch 与 Task 执行。停机开始时变为假，对端把它移出选路，Resident 放置不受影响 | [FABRIC-TRANSPORT](FABRIC-TRANSPORT.md#成员面与放置视图) |
| 不握手下界 | `PLACEMENT_PROBE_TTL + lease_tick + 1s`，默认 4.5 秒。takeover window 不短于它时，稳定视图下的接管可以跳过 release 握手 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 接管跨度 | takeover window 与离开保持期中较大者，默认 7.5 秒。新 owner 冷激活前至少要等满它或完成 release 握手 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 静默排除 | 连续 15 秒收不到某成员的放置探针、且被 quorum 个成员同时报告时，把它移出 Resident 与显式内存 Cron 的候选集 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| 离开保持期 | 不握手下界加 `lease_ttl`，默认 7.5 秒。从确认前任离开起算，等满后前任的租约一定已经失效 | [RESIDENT 第 6 节](RESIDENT.md#6-接管门控) |
| 视图指纹 | 每个进程每个 mesh tick 算出的 membership 投影指纹（`id`、`generation`、`accepting`、task gates、capabilities、`resident_hosting`），经 Fabric session 推送给每个成员。指纹与本机相同且 3 秒内新鲜的成员数（含本机）达到 quorum 时，放置视图才有效 | [RESIDENT 第 5.2 节](RESIDENT.md#52-视图一致性-quorum) |
| wire 键 | 声明 identity 经 `kxed_core::key_of` 派生的 64 位键，跨进程帧与 Task 存储用它区分声明；两条声明的键相同时启动失败。宏不接受 `kind` 参数 | [crates/macros](../crates/macros/README.md#wire-键) |
