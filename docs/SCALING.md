# 扩容指南

一个 kxed 进程扩到多个进程时，handler 与应用结构不用改写，要换的是配置与数据源：Fabric 地址让进程互相发现，进程内的数据要换成共享存储或显式承认按进程分裂。有两处行为随进程数变化，扩容前要核对代码：`every_process` 订阅按进程数放大执行次数，跨进程调用多出几种错误结局，见 [代码要核对的两处](#代码要核对的两处)。本文按顺序列出要改的项、每项的判据与验证方法。

合同细节见 [SPEC 第 10 节](SPEC.md#10-n1n1-和进程能力)，部署清单见 [deploy](../deploy/README.md)，配置键见 [配置参考](CONFIGURATION.md)。

## 扩容前后对照

| 项目 | 单进程 | 多进程 |
|---|---|---|
| Fabric 地址 | 缺省回环加内核分配的临时端口，不需要配置 | `fabric.cluster.bind` 写私网地址，`fabric.seeds` 写至少一个其他进程的 gossip 地址；bind 写具体 IP 时宣告地址取 bind，bind 是 `0.0.0.0` 或经过 NAT 时再设 `fabric.cluster.advertise` 与 `fabric.gossip.advertise` |
| Fabric 密钥 | 回环上不需要 | 端点离开回环时必须配置 `fabric.psk`（至少 32 字节），全集群同一份 |
| 集群规模 | 不需要 | `fabric.placement.expected_nodes` 写稳态进程数，quorum 由它推出多数派 |
| Task 存储 | 没写 `tasks.storage.url` 时，开了 `seaorm-*` 且 `database.url` 指向 SQL 库（内存 SQLite 除外）就用业务库，否则用 SQLite 文件 `kxed-tasks.sqlite`，规则见 [配置参考](CONFIGURATION.md) 的 `tasks.storage.url` 行 | 共享的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey，全部进程同一个 Task 存储与 `tasks.storage.namespace`；`database.url` 已经是共享 SQL 库时不必另写 `tasks.storage.url`，否则全部进程写同一个 `tasks.storage.url`。维护模式（`down`、`up`）与队列控制（`task queue pause`、`resume`、`update` 与代码里对应的 `TaskService` 方法）写在这个存储的共享控制行里，一处执行对共用它的全部进程生效。没有 Task 声明与 durable 订阅的应用不把业务库当 Task 存储打开，维护状态写进业务库的共享控制表，同样对共用它的全部进程生效；既没有 Task 存储也没有业务库时只能写本机的 `kxed-maintenance` 文件，多进程配置下 `down` 与 `up` 拒绝执行，见 [运维命令](guide/09-commands.md#内建命令) |
| 应用密钥 | 任意值 | `app.key`、`app.previous_keys` 与 `app.url` 全部进程取同一组值：一台签发的签名 URL、签名 token、加密值与 signed、private cookie，在另一台才验得过、解得开；这三个键是[集群一致键](CONFIGURATION.md#集群一致键) |
| 通知（`NotifyPlugin`） | `database.url` 指向的库 | `kxed_notifications`、`kxed_notify_outbox` 与 `kxed_notify_dead_letter` 三张表在全部进程共用的 SQL 库里，各进程的 relay 按租约分摊 outbox，见 [Notify 的 N>1](../plugins/notify/README.md#n1) |
| 功能开关（`FeaturesPlugin`） | `database.url` 指向的库 | 覆盖表 `kxed_features` 在全部进程共用的 SQL 库里，各进程按 `features.refresh_interval` 重读，见 [features 的 N>1](../plugins/features/README.md#n1-的一致性) |
| 运行期设置（`SettingsPlugin`） | `database.url` 指向的库 | 设置表 `kxed_settings` 在全部进程共用的 SQL 库里，各进程按 `settings.refresh_interval` 重读，保存以版本为条件，见 [settings 的 N>1](../plugins/settings/README.md#n1-的一致性) |
| Session、Cache、限流 | 进程内实现 | 编入 facade feature `cluster-backends`（它编入 `redis` 与 `task-redis`，并为已选入的 `session`、`cache`、`security` 打开 Redis 后端；或逐项的 `session-redis`、`cache-redis`、`security-redis`，只开 `redis` 不够），注册 `RedisPlugin` 并设 `redis.url`，再把三者的 `backend` 写成 `redis`（缺省 `memory` 不随注册的 plugin 改变）；session 也可以存进共享数据库：编入 facade feature `session` 加任一 `seaorm-*`，注册 `SeaOrmPlugin` 与 `SessionPlugin::new()`，并设 `session.backend = "database"` |
| 认证记录 | 任意 `AuthStore` | 注册连共享数据库的 `SeaOrmPlugin`，用 `AuthPlugin::new().with_database(accounts)`，start 时建表；自管连接时把 `SqlAuthStore` 交给 `with_store`；`MemoryAuthStore` 与内存 SQLite 按下节判定 |
| Search | 任意引擎 | `search.engine = "memory"` 只适合单进程；多进程用 `database` 或外部引擎 |
| 对象存储 | `ObjectStorePlugin::memory()` 或 `object_store.local.root` 可用 | `ObjectStorePlugin::new()` 加 `object_store.s3.*` 指向 S3 兼容存储 |
| Livecell 上传与资产 | 本地目录 | `UploadHandler` 写全集群可读的共享存储；`livecell.assets.local_dir` 内容全集群一致 |
| `SecurityPlugin` | 回环上可省 | 业务端口离开回环时必须注册，这是代码改动 |
| 运维端口 | 回环上可省 | 业务端口离开回环时必须配置 `server.management.bind` |
| 来源采信 | 回环上可省 | 注册了 SecurityPlugin 而业务端口离开回环时，必须写 `security.trusted_proxy.policy` |
| `#[on(E, every_process)]` 订阅 | 执行一次 | 每个活进程各执行一次，N 个进程执行 N 次；缺省 `#[on(E)]` 与 `durable` 订阅不受影响 |
| 调用的错误结局 | 远端类结局不出现 | 多出跨进程投递的结局，见下节 |

## 代码要核对的两处

### 按进程数放大的订阅

`#[on(E, every_process)]` 让 `emit` 在每个活进程上各触发一次本地订阅者。N=1 时发一封欢迎邮件、写一行库或 `push` 一次的 `every_process` 订阅者，扩到 3 个进程后各做 3 次。订阅者里调用 Resident、`push`、`broadcast` 或直接写库同样被放大；从 `every_process` 订阅者里提交 Task 会被拒绝，报错给出改法。缺省的 `#[on(E)]` 只在 emit 所在进程执行一次，不随进程数放大。

| 订阅者做的事 | 写法 |
|---|---|
| 刷新本进程的 cache、内存索引或本机指标 | `#[on(E, every_process)]`，每个进程都要做。投递是尽力而为：`emit` 返回 `Ok` 只表示至少一方接纳，某个进程订阅队列满、断连或滚动升级期解不开载荷时那一份被丢弃，它的本地 cache 一直是旧值，`emit` 不报错（见下节「`emit` 的 `Ok` 不覆盖每个进程」）。读到旧值会出错的数据改用 Redis 后端的共享 `Cache`，或给本地 cache 设短 TTL 兜底 |
| 只该做一次、丢了也能接受（通知类） | 缺省 `#[on(E)]`，只在 emit 所在进程执行一次，at-most-once |
| 只该做一次、不能丢（发邮件、记账） | `#[on(E, durable)]`，发布处照常写 `ctx.emit(event).await`，经持久 Task 至少执行一次；handler 首参写 `&TaskCtx`，用 `ctx.delivery_key()` 对副作用去重；发布方要重发时写 `.key(k)` |

三种投递方式的合同见 [SPEC 第 7.9 节](SPEC.md#79-event)。

### 跨进程才出现的结局

下表的结局在 N=1 时不出现或只在停机等边界出现，N>1 下随成员变化、断连与收敛期变常见。按分类处理即可：`NotExecuted` 可以退避重发，`Indeterminate` 可能已经执行，只有业务幂等时才重发。

| 结局 | code 与状态码 | 分类 | 出现条件 | 处理 |
|---|---|---|---|---|
| `Reject::PeerDead` | `peer_dead`，503 | `NotExecuted` | 目标进程的 session 不存在或投递期间失效，例如 `emit` 本机没有接纳且全部对端断连 | 退避重发 |
| `emit` 的 `Ok` 不覆盖每个进程 | 不是错误，`emit` 返回 `Ok` | 不适用 | 本机或任一对端接纳即 `Ok`；其余进程的投递被拒（session 队列满、断连）计入 `kxed_topic_partial_busy_total`，对端订阅队列满时计入该进程的 `kxed_event_drop_total`，滚动升级期订阅者解不开的载荷被丢弃并计入 `kxed_event_decode_reject_total`。N=1 只有本机一份，不出现 | 每个进程都必须执行的订阅（清本地 cache）不能依赖 `Ok`：数据改放共享 `Cache`，或本地 cache 设短 TTL；必须执行一次的副作用用 `#[on(E, durable)]`，见 [SPEC 第 7.9 节](SPEC.md#79-event) |
| `PushError::Unconfirmed` | `push_unconfirmed`，504 | `Indeterminate` | `push` 在收敛期等候选进程确认时超时或断连，帧可能已经送达 | 不原样重发，否则用户可能收到两次 |
| `push` 离线用户返回 `PushError::Rejected(Busy)` | `busy`，503（带 `Retry-After: 1`） | `NotExecuted` | 同一 uid 1 秒内第 5 次起的收敛期推送被抑制，且之前的扇出没有得到全部候选的 `NoRoute` 确认；N=1 没有候选，离线 uid 每次都确定返回 `Ok(false)`，不出现 | 帧没有送出，退避重发；用户离线时窗口内的确认记录让后续推送直接得到 `Ok(false)`，见 [SPEC 第 8 节](SPEC.md#8-presencepush-和-broadcast) |
| `broadcast` 的 `Ok` 不覆盖每个成员 | 不是错误，`broadcast` 返回 `Ok` | 不适用 | 与 `emit` 同一口径：本机或某个远程进程已接纳即 `Ok`，其余路径被拒（连接队列满、远程 session 队列满或断连）计入 `kxed_topic_partial_busy_total` 并限频写 warn。N=1 时本机连接队列满同样出现 | 不用 `CallRetry`，也不让客户端重发整个请求，否则已收到的连接会再收一次；必须送达的通知改用 `push` 或持久记录 |
| `disconnect_user` 的返回值与 `Busy` | 返回值是本进程关闭的条数；`Busy` 为 `busy`，503 | `Busy` 为 `NotExecuted` | 关闭通知扇出到每个活进程，返回值不含其他进程关掉的连接；有存活进程没有收下这一帧时返回 `Busy`，本进程的连接已经关闭。N=1 时返回值就是全部关闭条数，`Busy` 不出现 | 不用返回值判断用户是否在线，`0` 只说明本进程没有这个用户的连接；`Busy` 原样重试，关闭是幂等的，见 [WebSocket 的断开用户](guide/03-websocket.md#断开用户) |
| Livecell `publish` 的计数不含其他进程 | 不是错误 | 不适用 | `LivecellRuntime::publish` 的返回值只数本进程收到消息的页面，消息经集群扇出到其余进程各自处理，尽力投递、跨进程不保证顺序。N=1 时计数就是全部 | 不用计数判断有没有人在看；必须送达的消息改用 `push` 或持久记录，处理方式同 `broadcast` 的 `Ok` |
| Livecell `broadcast` 与 `broadcast_all` 的计数不含其他进程 | 不是错误，`ctx.livecell()?.broadcast(topic, ..)` 与 `broadcast_all(..)` 返回 `Ok` | 不适用 | 返回值只数本进程投递到的页面，效果经集群扇出到其余进程各自投递，尽力投递、不补发，其它节点不计入。N=1 时计数就是全部 | 不用计数判断有没有人在看；必须送达的消息改用 `push` 或持久记录，处理方式同 `publish` |
| Livecell 会话通知的计数不含其他进程 | 不是错误，`ctx.livecell()?.notify(..)` 返回 `Ok` | 不适用 | 返回值只数本进程写入的会话，通知经集群扇出到其余进程各自写入，尽力投递、不补发；对端失联、tell 被拒或编码后超过单帧上限时这一份按对端计入 `kxed_livecell_relay_total{target="notify",outcome="rejected"}`，调用照常返回。N=1 时计数就是全部 | 不用计数判断用户是否在线；必须送达的通知改用 notify plugin 的站内信，见 [LIVECELL 的事件之外通知用户](LIVECELL.md#事件之外通知用户) |
| Livecell 通知动作 `RuntimeError::OutcomeUnknown` | `runtime_error_of` 转成的 `AppErr` 带 `livecell_outcome_unknown`，409，不带 `Retry-After` | `Indeterminate` | `notification_action` 的会话在另一个进程，转交的 ask 超时或中断，或动作已提交而回复编码失败、超过单帧上限，持有进程可能已经改动。N=1 会话总在本机，不出现 | 不原样重发，先按页面状态核对；见 [LIVECELL 的通知动作转交](LIVECELL.md#通知动作的转交) |
| Livecell 通知动作 `RuntimeError::Addressing` | `runtime_error_of` 转成的 `AppErr` 带 `livecell_unavailable`，503（带 `Retry-After`） | `NotExecuted` | 同上的转交确知没有执行：没有路由、对端失联、本机发送繁忙，或持有进程回 Busy、Draining。N=1 不出现 | 退避重发 |
| Livecell 通知动作 `RuntimeError::SessionNotFound` | `runtime_error_of` 转成的 `AppErr` 带 `livecell_session_not_found`，404 | `Settled` | 会话已过期，或持有进程判为不存在（Gone）、归属还没收敛（Unsettled），确知没有执行；N=1 只在会话过期时出现 | 不重发，页面按会话失效处理 |
| 空房间 `broadcast` 返回 `BroadcastError::Rejected` | 同内层 `Reject`，常见为 `busy` 503、`peer_dead` 503 | `busy` 与 `peer_dead` 为 `NotExecuted`，其余同内层 `Reject` | `broadcast` 不看对端有没有成员，向每个活远程进程各发一帧；本机没有连接而对端全部拒收时返回 `Rejected`。N=1 本机没有连接时没有投递对象，返回 `Ok` | `Rejected` 不表示房间里有人，判断成员用 `topic_members` 或 `is_online`；handler 里 `?` 转成 503 即可 |
| dispatch `Interrupted` | `dispatch_interrupted`，502 | `Indeterminate` | 请求已交给远端，应答到达前 session 断开 | 只在函数幂等时重发 |
| dispatch 信封与执行进程的注册不符 | `dispatch_unavailable`，503 | `NotExecuted` | 滚动升级期新旧 binary 并存，执行进程不认识这个名字，或外层信封解不开；在 handler 之前拒绝，计入 `kxed_dispatch_schema_mismatch_total{reason}`。N=1 只有一个 binary，不出现 | 退避重发；旧进程换成新版本后恢复。`reason="name"` 持续出现时对比两个版本预检报告的 `name:` 段 |
| dispatch 参数解不开 | `dispatch_decode_failed`，500 | `Settled` | 信封完好、执行进程认识这个名字，但 CBOR 参数解不开，例如新版本给参数加了没有 `#[serde(default)]` 的字段而旧进程还在执行；在 handler 之前拒绝，不计入 `kxed_dispatch_schema_mismatch_total` | 框架不自动重发；同版本进程上重发结果不变，滚动升级期间重发可能落到新版本进程而成功，是否重发由调用方决定；新加的参数字段写 `#[serde(default)]`，改字段类型时先让全部进程升级到能解两种形状的版本，见 [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容) |
| Resident `Interrupted` | `resident_interrupted`，502 | `Indeterminate` | 跨进程调用期间 session 断开；N=1 只在 owner 停用时出现 | 按业务幂等性决定 |
| Resident `Unavailable` | `resident_unavailable`，503 | `NotExecuted` | 同意本机视图的成员数低于 quorum，或进程数超过 32 | 框架在调用期限内已自动重试，仍失败时退避重发，并按 `/readyz` 的 `placement degraded` 排查 |
| Resident `NotRegistered` | `resident_not_registered`，503（带 `Retry-After: 1`） | `NotExecuted` | 滚动升级期新进程调用旧 owner 托管的 Resident，发送旧 binary 不认识的 Resident 名或消息名；框架不自动重试 | 退避重发或交给 `CallRetry`；旧 owner 换成新版本或 drain 后归属迁移即恢复 |
| Task 远端执行结果未知 | 无 HTTP 映射，Task 结算为 `TaskFailure::Indeterminate`，计入 `kxed_task_attempt_total{outcome="indeterminate"}` | `Indeterminate` | Task 交给另一个进程执行后传输超时、应答解不开或接收端回 `Aborted`；持久任务被接收端停机打断（`Interrupted`）时先交还给其他进程，同一 attempt 交还 8 次仍未执行完也归入这里。N=1 本机执行时不出现 | 声明缺省的 `RetryPolicy::none()` 与普通档（`fixed`、`exponential`）都不重试结果未知的 attempt；handler 幂等后用 `RetryPolicy` 的 `.idempotent()` 档或声明 `retry = "at_least_once"`，判定见 [失败分类](GLOSSARY.md#失败分类)，结局表见 [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) 的远端执行结局表 |
| Task 亲和目标拒绝 | 无 HTTP 映射，Task 结算为 `TaskFailure::NotExecuted`，计入 `kxed_task_remote_execute_total{outcome="affinity_unavailable"}` | `NotExecuted` | 提交时写了 `.affinity(..)` 的 Task 按 HRW 放到另一个进程，目标在 handler 运行前以并发槽满、声明或 runner 不符拒绝；不回落本机。传输重试耗尽时持久任务交还其他进程，不经 `RetryPolicy`，显式内存模式同样结算为 `NotExecuted`。N=1 亲和目标总是本机，不出现 | 声明缺省 `RetryPolicy::none()` 不重试，这次提交直接结算为失败。要自动重试就在声明写 `retry = "at_least_once"` 或在提交点写 `.retry(RetryPolicy::fixed(..))`，`fixed` 与 `exponential` 都重试 `NotExecuted`，见 [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| Task `NoExecutor` | `task_no_executor`，503；已接纳的 Task 结算为 `TaskFailure::NoExecutor` | `NotExecuted` | 关闭了本机执行的进程（split 拓扑的 public 进程，`tasks.execution.enabled = false`）提交或领取 Task 时，没有能执行它的进程 | 确认执行进程在线后重新提交 |
| dispatch `NoExecutor` | `dispatch_no_executor`，503 | `NotExecuted` | split 拓扑里执行进程尚未加入、全部离开或都在 drain，或改投候选用尽 | 退避重发；执行进程加入后恢复 |
| `topic_members` 的 `unreachable > 0` | 不是错误，`Ok(TopicMembers)` 的字段，`is_complete()` 为 false | 不适用 | 某个 live 进程在期限（缺省 2 秒）内没有给出有效应答，它名下的成员不在 `uids` 里；N=1 没有对端，不出现 | 按部分结果处理，不当作「成员已离开」；需要完整列表时退避后再查。成员数超过 `limit` 时的 `truncated` 与进程数无关，N=1 同样出现 |
| `TopicMembersError::Busy` | `presence_topic_members_busy`，503 | `NotExecuted` | 查询要问对端，而本进程发往对端的成员查询 ask 名额（合计 64）剩余少于 min(对端数, 8)；查询没有发出。没有对端的单进程查询只读本机，不会出现 | 退避重查 |
| presence channel 与 `join_with` 的成员跟踪：加入、离开与 `topic_presence` | 不是错误；出站预算 120s 仍腾不出全量的连接按慢读关闭 | 不适用 | 远端的加入与离开经增量广播到达，副本最终一致，漏投在约 1 秒到数秒内由快照修复；进程崩溃或被移出 membership 后，它名下的成员在判死时间（`fabric.detector.phi_threshold` 与 `fabric.detector.gossip_interval` 决定，缺省数秒）加 250ms 内一次离开，同一 topic 的离开合成一个 `presence_diff`。收不下这个 diff 的连接，以及 diff 合计超过 256KiB 时该 topic 的全部订阅者，改收一帧 `presence_state` 全量，连接不关闭。N=1 没有远端副本，也没有进程离开的批量离开，不出现 | 客户端收到 `presence_state` 时整体替换成员表；被关闭的连接按退避重连，重新订阅后同样由 `presence_state` 纠正；`ctx.topic_presence(..)` 读到的远端成员可能短暂滞后。全量至多列 1024 个成员（按 uid 字节序取前 1024 个，`truncated` 为 true），整体替换后其余成员要等各自再有变化才回到客户端成员表，N=1 同样如此；可能超过 1024 人的房间不把帧里的成员表或 `here` 当作完整名单，完整名单与人数由业务在共享存储里维护，或按业务拆成多个不超过 1024 人的 topic。大房间的全量重发要在 N>1 下验证，不用 N=1 的测试结论推断，见 [kxed-presence 的成员跟踪](../capabilities/presence/README.md#成员跟踪) 与 [channels 的 presence channel](../crates/kxed/src/protocol/ws/channels/README.md#presence-channel) |
| Task `OwnerUnavailable`（显式内存模式） | `task_owner_unavailable`，503 | `NotExecuted` | 查询、读结果或取消要问的 owner 进程无法确认 | 退避重试；需要跨进程可查时换持久模式 |
| 持久 Task 记录的信封格式读不懂 | 无 HTTP 映射，记录保持未结束，计入 `kxed_task_unexplained_records_total{outcome="foreign_format"}` | 不适用 | 记录由更新的 binary，或比本 binary 读得懂的最旧格式更旧的 binary 写入；本 binary 领到后不执行、不结算，租约到期再交给其他进程，前一个格式的记录照常执行。整批替换期间新旧进程互相交给对方；N=1 时没有进程会接手，记录一直不结束，告警 `KxedTaskForeignFormatReleased` 成立 | `task list --foreign-format` 列出，读得懂这种格式的进程都退出后用 `task cancel --foreign-format --force` 取消，仍需要的工作重新提交，见 [SPEC 第 7.7 节](SPEC.md#77-n1n1fabric-adapter-和-durability) |
| 显式内存 Cron 的放置 `Unavailable` | 无 HTTP 映射 | 不适用 | quorum 不成立时不创建 occurrence | 放置恢复后自动继续 |
| `CronControlError::Unavailable` | `task_owner_unavailable`，503（带 `Retry-After`） | `NotExecuted` | 取消时有成员没回话：本进程已停止触发、集群未确认 | 取消幂等，原样重试；后台每 30 秒也会重跑 |

dispatch 与 Resident 的 `ReplyUndeliverable`（`dispatch_reply_undeliverable`、`resident_reply_undeliverable`，502，`Indeterminate`）不在上表：本机调用与远端执行检查同一个应答字节上限，应答超限时 N=1 同样得到它，函数已经执行，只在幂等时重发，见 [SPEC 第 7.8 节](SPEC.md#78-result-dispatch) 与 [第 9 节](SPEC.md#9-resident有状态长期实体)。

每种结局的完整条件见 [SPEC 第 12 节](SPEC.md#12-有界接纳和错误语义)，HTTP 映射与重发工具见 [SPEC 第 12.1 节](SPEC.md#121-跨能力调用一览)。

## 进程内数据的判定

下表各项落到进程内实现时，每个进程各存一份。框架不会悄悄把它们变成分布式状态，而是要求部署方二选一：换成共享存储，或在 `fabric.allow_process_local` 里显式承认按进程分裂。「名字」列就是 `fabric.allow_process_local` 接受的全部取值，启动报错里的名字在这里能找到对应行。

| 名字 | 进程内实现 | 按进程分裂的后果 | 共享做法 |
|---|---|---|---|
| `session` | `SessionPlugin::new()` 的 Moka store | 用户落到另一个进程就读不到会话，等于掉线 | 编入 `session-redis`（或 `cluster-backends`）、注册 `RedisPlugin` 并设 `redis.url`，`session.backend = "redis"`，或 `session.backend = "database"`（feature `session` 加任一 `seaorm-*`，注册 `SeaOrmPlugin` 与 `SessionPlugin::new()`，存进 `SeaOrmPlugin` 连接的共享库；Fly 应用用 `FlyAccountPlugin::seaorm(base, home)` 同时覆盖账户、认证记录与 session） |
| `cache` | `CachePlugin::new()` 的 Moka cache | 命中率按进程数摊薄，一个进程上的失效到不了其他进程 | 编入 `cache-redis`（或 `cluster-backends`）、注册 `RedisPlugin` 并设 `redis.url`，`cache.backend = "redis"` |
| `rate_limit` | SecurityPlugin 的进程内令牌桶；没注册 SecurityPlugin 而缺省 guard 有认证存储时，`AuthPlugin` 在进程内记四类认证失败计数：账户表登录（`ctx.accounts()`，`SOURCE_QUOTA` 按来源 60 秒 20 次、`LOGIN_QUOTA` 按用户名加来源每分钟 5 次、`ACCOUNT_LOGIN_QUOTA` 按账户 300 秒 50 次）、JSON 两步登录第二步（`ctx.two_factor_login()`，`TWO_FACTOR_QUOTA` 每账户 300 秒 5 次）、TOTP 启用确认（`TotpSetup::confirm`，与第二步共用 `TWO_FACTOR_QUOTA`）与确认密码（`ctx.recent_auth()`，`PASSWORD_CONFIRMATION_QUOTA` 每账户 300 秒 5 次） | 一个客户端分散到 N 个进程时拿到 N 倍额度；同一用户名的密码尝试与同一账户的两步验证码、确认密码尝试每个窗口都能猜 N 倍次数 | 编入 `security-redis`（或 `cluster-backends`）、注册 `RedisPlugin` 并设 `redis.url`，`security.rate_limit.backend = "redis"`；这四类认证计数要注册 `SecurityPlugin` 才随之进 Redis |
| `task_storage` | 内存或相对路径 SQLite | 任务、结果与 Cron 状态对其他进程不可见，并随本进程丢失 | `tasks.storage.url` 指向共享数据库，或不写它而让 `database.url` 指向共享的 SQL 业务库 |
| `search` | `MemoryEngine` | 每个进程一份索引，写入只在本进程可见 | `search.engine = "database"` 或外部引擎 |
| `auth` | `MemoryAuthStore`，或连到内存 SQLite 的 `SqlAuthStore` | 一个进程签发的 token 到其他进程认不出来，撤销只在本进程生效 | 编入 `auth` 加 `seaorm-postgres`（它同时打开 PostgreSQL 认证存储，MySQL 与 TiDB 换成 `seaorm-mysql`），注册连共享 PostgreSQL、MySQL 或 TiDB 的 `SeaOrmPlugin`，用 `AuthPlugin::new().with_database(accounts)`（Fly 应用用 `FlyAccountPlugin::seaorm(base, home)` 同时覆盖账户、认证记录与 session）；自管连接时把 `SqlAuthStore` 交给 `with_store` |
| `object_store` | `ObjectStorePlugin::memory()` 的进程内存存储，或 `object_store.local.root` 的本机目录 | 对象只在写入它的进程（本机目录是这台机器）可读，内存存储随进程退出消失，`signed_url` 返回 `ObjectStoreError::Unsigned` | `ObjectStorePlugin::new()` 加 `object_store.s3.*` 指向 S3 兼容存储，见 [对象存储](../plugins/object-store/README.md) |

判定时机：

| 时机 | 未承认时的行为 |
|---|---|
| 启动时已配置 `fabric.seeds` | 启动失败，错误指向对应的共享做法与 `fabric.allow_process_local` |
| 启动时没有 seeds，运行期被其他进程加入集群 | 继续运行，readiness 不变；写一次 warn，对应 gauge（`kxed_session_store_degraded`、`kxed_cache_degraded`、`kxed_task_storage_degraded` 等）置 1，触发 `deploy/observability` 里的 ProcessLocal 告警；`search`、`auth` 与 `object_store` 只写 warn，没有 gauge |

启动时没有 seeds、要被其他进程当作 seed 加入的进程，必须显式配置 `fabric.cluster.bind`（需要时再配 `fabric.gossip.bind`）。没有 seeds 时缺省端口由内核分配，其他进程无法把它写进 `fabric.seeds`。

承认之后照常启动，运行期加入集群也不写 warn、不置 gauge。限流例外：`kxed_security_rate_limit_process_local_clustered` 在承认之后仍为 1，因为 N 倍额度是持续存在的后果。

## Cache 后端对照

| 方面 | 进程内 Moka（`memory`） | Redis（`redis`） |
|---|---|---|
| 选中条件 | `cache.backend = "memory"`（缺省） | `cache.backend = "redis"`，`RedisPlugin` 须提供连接池，否则预检与启动失败 |
| 数据可见范围 | 本进程 | 全集群 |
| 容量上限 | `cache.max_capacity_bytes` 与 `cache.max_entries` 两维有界 | Redis 的 `maxmemory` 与淘汰策略；单值上限 `cache.redis.max_value_bytes` |
| 过期 | `time_to_live`、`time_to_idle` 可以都不设 | 至少设一项，否则 start 失败；写入带 `PX` |
| `insert_if_absent`、`increment` | 只在本进程内互斥与累加，每个进程各有一份占位与计数 | 全集群互斥与累加：`SET NX PX` 只让一个调用方写入成功，计数在同一个 `MULTI` 里建键并 `INCRBY`；命令发出后超时或断连返回 `Indeterminate`（504），不能原样重发 |
| `try_lock`、`run_exclusive`（Laravel `Cache::lock`） | 只在本进程内互斥，每个进程各有一张至多 65536 把锁的表（[LIMITS](LIMITS.md)），容量淘汰、`time_to_idle` 与 `invalidate_all` 都不影响锁；启动档命令进程里第一次取锁时写一条 warn | 全集群互斥：锁 key 不带 generation，`SET NX PX` 只取锁的 `ttl`；锁与缓存共用的 Redis 要求 `maxmemory-policy` 为 `noeviction`，理由见 [cache README 的 Redis 后端](../plugins/cache/README.md#redis-后端) |
| `invalidate_all` | 立即清空本进程 | 对 generation key 执行 `INCR`，其他进程最迟 `cache.redis.generation_refresh_interval` 后生效 |
| 读取开销 | 只增加引用计数，不复制 payload | 一次 Redis 往返，按上限截取 |
| 错误 | `ValueTooLarge`、`KeyTooLarge`、`NotACounter`；锁表已满时新 key 的取锁返回 `Unavailable`（503） | 另有 `Unavailable`（确定未执行，503）与 `Indeterminate`（`increment`、`insert_if_absent` 发出后超时或断连，504），按进程每 10 秒至多一条 warn |
| shutdown | 清空并释放内存 | 不删 Redis 数据，共享 key 属于整个集群 |
| `CacheScope::locality()` | `ProcessLocal` | `Shared` |

业务代码拿到的都是同一个 `Cache` 句柄，换后端不改调用。键与配置细节见 [Cache](../plugins/cache/README.md)。

## 32 个活进程上限

放置面最多 32 个活进程。32 来自全网状 Fabric session 与放置探针的 O(N²) 代价：每个进程最多 31 条远端 session，N=64 时每个 tick 要发 4032 条探针。

| 情况 | 行为 |
|---|---|
| 活进程不超过 32 | 全部协议面正常 |
| 超过 32 | 放置面 fail-closed：Resident 与显式内存 Cron 拒绝新的激活与接管，返回 `Unavailable`；HTTP、WebSocket、业务 TCP、业务 UDP、本机 Task 与持久 Cron 照常服务，`/readyz` 不因此返回 503 |
| 超过 32 时新 peer 建 session | 按 31 条远端上限拒绝，新进程连不上，已在线的进程不受影响 |

超限时 `kxed_fabric_over_capacity` 为 1，进入该状态时写一条 error，`deploy/observability` 的 `KxedFabricOverCapacity` 告警成立。滚动发布时集群进程数与 `maxSurge` 之和也不能超过 32。N>32 没有验证证据，记 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md)。机制见 [SPEC 第 10.2 节](SPEC.md#102-n1)。

## 扩容步骤

1. 给每个进程配置 Fabric 地址、seeds、`fabric.psk` 与 `fabric.placement.expected_nodes`。
2. 把 Task 存储换成共享数据源，构建时打开对应的 `task-postgres`、`task-mysql` 或 `task-redis` feature，前两者还要照 README 的 [依赖补丁](../README.md#依赖补丁) 在应用的根 `Cargo.toml` 写 `[patch.crates-io]`；业务库已是共享的 PostgreSQL 或 MySQL 且没写 `tasks.storage.url` 时，Task 存储已经沿用它，`seaorm-postgres`、`seaorm-mysql` 也已打开同名 Task 存储。共享 MySQL 时全部进程固定连同一台主库：`database.url` 经代理按连接分发到多台 MySQL（Galera、PXC、组复制多主）时，`.within(&txn)` 与账户表的 `delete_user_within` 按事务落到的节点随机返回 500 `task_transaction_database_mismatch` 或 `account_transaction_database_mismatch`，见 [库身份](GLOSSARY.md#db-identity)。
3. 注册 `RedisPlugin` 并设 `redis.url`，再把 `session.backend`、`cache.backend`、`security.rate_limit.backend` 写成 `redis`（facade feature `cluster-backends` 编入 `redis` 与 `task-redis`，已选入 `session`、`cache`、`security` 时一并打开它们的 Redis 后端），或按上表逐项换成共享做法；确实要按进程分裂的项写进 `fabric.allow_process_local`。
4. Livecell 应用另按 [Livecell 多进程](../deploy/README.md#livecell-多进程) 核对上传与资产。
5. 按 [代码要核对的两处](#代码要核对的两处) 检查每个 `every_process` 订阅者的副作用，以及调用方对跨进程结局的处理。
6. 对每个进程用部署注入后的同一份环境跑 `config check` 预检，报告的 `cluster_consistent:` 行是要求全集群一致的键与取值指纹，键清单与指纹不覆盖的项见 [集群一致键](CONFIGURATION.md#集群一致键)。把各进程的这些行存成文件逐个 `diff`，有输出即有漂移：

   ```bash
   # 按 full-backend 书写；自己的应用把 app 换成自己的 binary 名与 Pod label，只有 Kubernetes 一段用到它
   app=kxed-example-full-backend
   # EC2：包装脚本带上 unit 的环境文件、运行用户与工作目录，自己的应用用复制并改好的那一份
   for host in app-1 app-2 app-3; do
     ssh "$host" sudo /opt/kxed/bin/kxed-command.sh config check | grep '^cluster_consistent:' > "fingerprint-$host.txt"
   done
   # Kubernetes：在运行中的 Pod 里用它自己的环境跑预检
   for pod in $(kubectl -n kxed get pods -l "app.kubernetes.io/name=$app" -o name); do
     kubectl -n kxed exec "$pod" -- "/usr/local/bin/$app" config check | grep '^cluster_consistent:' > "fingerprint-${pod#pod/}.txt"
   done
   for file in fingerprint-*.txt; do diff -u "$(ls fingerprint-*.txt | head -n 1)" "$file"; done
   ```

   full-backend 镜像的 `ENTRYPOINT` 每次启动先跑同一预检，它的 Compose 与 Kubernetes 部署也可以直接比对各容器启动日志里的这些行；按 [打包自有应用](../deploy/README.md#打包自有应用) 的模板构建的镜像只在构建期预检，要像上面一样用 `kubectl exec` 或 `docker run <image> config check` 单独跑。带 `fabric.seeds` 的进程里，进程内数据面（`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`）未经 `fabric.allow_process_local` 承认时预检同样失败，结论见 [配置预检](CONFIGURATION.md#配置预检)。`App::plugins_with` 闭包里构造的 plugin 在预检时没有实例，依赖实例的判定不在预检范围，例如 `SqlSessionStore` 与 `SqlAuthStore` 要连上库才知道是不是内存 SQLite，见 [不在预检范围的项](CONFIGURATION.md#不在预检范围的项)。
7. 先启动一个带 `fabric.seeds` 的进程，它启动成功才说明只声明的 plugin 也通过了进程内数据面判定。启动后核对 `/metrics`：`kxed_fabric_live_nodes` 等于进程数，`kxed_placement_primed` 为 1，各 `*_degraded` gauge 为 0。命令行上 `./app stat --remote <a> --remote <b>` 每节点一行并给出 TOTAL，各节点的 `fabric_live_nodes` 应等于进程数，不一致时标 `!`；只能连到一个节点时用 `./app stat --remote <a> --cluster`，由它经 Fabric 收集全部成员。两者都读 management 上的 `/stat`，没配 `server.management.bind` 的进程没有这个端点。

## 扩容收益

增加进程增加的是接入与执行能力，不会把一个 handler 内部的串行计算拆开，需要并行的数据由业务用 Map 或 MapReduce 分片。收益受共享数据库、网络与硬件资源限制：同一台 macOS 主机的回环网络上增加进程只能得到很小的收益，扩容数字要在 Linux 容器或独立主机上测。性能阈值与测量方法见 [BENCH](BENCH.md)，各 revision 的实测见 [验收记录](verification/README.md)，资源上限见 [LIMITS](LIMITS.md)。
