# Redis/Valkey Task 存储

`RedisTaskStore` 实现完整的 `TaskStore`、`CronStore` 和 `GraphStore`，使用与 SQL 相同的 Task、Cron、MapReduce API。所有执行进程连接同一个主端点和 namespace。存储选择由应用配置决定，与进程数量无关。

## 接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["task-redis"] }
```

kxed 还没有发布到 crates.io，写法与[仓库 README 快速开始](../../README.md#快速开始)一致；`fred` 补丁是下面断线保证的前提，见[依赖补丁](../../README.md#依赖补丁)。

```toml
# config/tasks.toml
[storage]
url = "valkey://127.0.0.1:6379/0"
namespace = "backend"
max_connections = 4
startup_timeout = "10s"
connect_timeout = "5s"
lease_duration = "30s"
poll_interval = "100ms"
```

URL 支持 `redis://`、`valkey://`。TLS 使用 `rediss://`、`valkeys://`，并启用 `task-redis-tls`；没有启用时配置校验返回 `TaskStoreError::FeatureDisabled`，错误文本写出需要的 feature。独立 `kxed-task` 对应 feature 为 `storage-redis`、`storage-redis-tls`，通过 `TaskPlugin::with_redis_storage(RedisTaskStoreConfig)` 接入。应用管理连接时使用 `RedisTaskStore::connect` 和 `with_storage`，并在 Task drain 完成后调用 `RedisTaskStore::close`。

适配器连接单个 Redis/Valkey 主端点，不实现 Cluster 分片、Sentinel 发现或副本读取。服务端必须使用 `maxmemory-policy noeviction`，否则启动和健康检查返回 `BackendMisconfigured("maxmemory-policy must be noeviction")`。逐出框架记录会破坏租约、图关联和结果保留，不能把 Task namespace 放入可逐出的缓存实例。noeviction 实例写满时的行为见[服务器繁忙与写满](#服务器繁忙与写满)。连接账户需要 `INFO`、`TIME`、`EXISTS`、`SCRIPT LOAD`、`EVALSHA` 及脚本使用的字符串、Hash、ZSET 读写权限；namespace 缺少格式标记时启动还需要 `EVAL` 与 `SCAN`。namespace 不是权限隔离，应用仍需配置账户和网络访问控制。

TaskPlugin 持有全部连接驱动。启动失败关闭已创建连接；drain 停止任务，shutdown 再关闭并 join 连接。错误不输出连接串、凭据、业务 payload 或底层服务器错误。

## 原子操作与恢复

每次操作通过 Lua 在主端点原子检查并修改记录，租约和到期时间来自服务端 `TIME`。服务器墙钟前跳（包括宿主机休眠后虚拟机校时）会让租约与结果保留期按跳变量提前到期：跳变超过 `result_ttl` 时，刚结算的结果按 id 读取返回 `Expired`（HTTP 410），宽限期内不被物理删除；跳变超过 2×`result_ttl` 才会被回收，之后读取返回不存在。持久 runtime 周期采样 `TIME`，跳变计入 `kxed_task_storage_clock_jump_total{direction}`，偏差见 `kxed_task_storage_clock_offset_seconds`，见 [STORAGE.md](STORAGE.md#taskservice-接入)。已领到租约却无法解释的记录在元数据里累计 `unexplained`，累计 5 次后结算为 `Failed`，规则与 SQL 相同，见 STORAGE.md 的同名说明。generation 和字节预算以十进制字符串保存，避免 Lua 浮点数改变整数 fencing 值。输入、检查点和结果作为独立二进制 Hash 字段保存，不对每次读取编码整个 namespace。

每个脚本的回复包成 `[nonce, reply]`。客户端每次调用生成一个 nonce 写进请求，回复的 nonce 不符说明连接把别的调用的回复交给了这次调用：读操作返回 `Unavailable`，写操作按 `CommitUnknown` 交给持久协议按 id 恢复，同时写 error 日志 `Redis reply does not belong to this call`（带 `operation` 与 `expected_nonce`）。错位因此不会被当成「记录不存在」或「租约已失」。上游 Fred 会把首元素是 `message`、`subscribe` 等 pubsub 前缀的数组回复当成 pubsub 帧吞掉，使这条连接此后的回复错后一位；封套首元素是 nonce，不会命中这个判定，补丁后的 Fred 也只在发过订阅命令的连接上做这个判定，见 `third_party/README.md`。`get` 与 `inspect` 的回复带 `found`、`expired`、`absent` 标签，过期时刻取记录生效的 `expires`：图已关闭的未结束 child 取图的 `expires`。

按（任务声明, 优先级码）维护 ready ZSET `:ready:<声明摘要>:<码>`，码取 -1（High）、0（Normal）、1（Low），缺 `priority` 字段的旧记录按 0；分数仍是可领取时间。领取先扫完全部声明的 High 集合，再扫 Normal 与 Low；同一优先级内在声明间轮转，在声明内部按可领取时间和 TaskId 排序。候选的优先级与所在集合不符时移回它自己的集合。未知声明不会占用领取名额。

死信记录同时进入 `:dead`（全部死信）与 `:dead:<name>`（按声明名，记录字段 `name`），分数是进入死信的服务端时刻；列表按（分数, TaskId）翻页并跳过已过保留期的记录，重投、清理与回收在同一脚本里移出这两个集合。`dead_census` 按名次分页读 `:dead`，每次脚本至多 512 条，逐条读记录并跳过已过保留期的，按声明汇总。

互斥键的占用记在 `:exclusive` Hash，field 是键，值是 `{id, lease_until}`。领取脚本判定候选时读它：键被别的记录占用且未到期时，`Queue` 候选留在 ready 集合里，`Skip` 候选照常写租约并在回复里单独列出；领到租约的记录在同一次脚本里写入占用。续租把占用延长到新的租期，结算（含取消）与释放在同一次脚本里删除自己持有的占用，崩溃的持有者的占用在它的租约到期后视为空闲。`:exclusive:until` ZSET 以占用到期时刻为分数索引每个键，读取控制行的脚本每次至多删除 128 个已到期的占用，持有者崩溃后再没人领取的键也不会一直留在 `:exclusive` 里。

唯一键记在 `:unique` Hash，field 是唯一键摘要的十六进制，值是最近接纳的持有者 TaskId；记录的 `unique` 与 `unique_started` 字段保存摘要与策略。`admit` 脚本在幂等键判定之后读持有者记录，它仍可见且状态码不大于 1（`unique_started`）或 5 时返回它的 id 不写入，否则写入新记录并改指它；`delete_task` 删除仍指向被回收记录的条目。批量接纳 `admit_all` 在一次脚本里对每一条做同样的判定，先全部只读核对、再逐条写入，脚本出错时一个键都没写。

记录的 `input_format` 字段是输入首字节，即执行信封格式号，接纳与检查点在写入输入的同一次脚本里记下。`foreign_formats` 每次脚本至多读 512 条记录，只解码 `m` 取这个字段，不读输入，一页的耗时与输入大小无关。不写这个字段的旧 binary 接纳的记录没有它，脚本退回 `HGET` 整个输入取首字节；这类记录在新 binary 下一次检查点后补上字段。

全局并发名额记在 `:slots:<group>` ZSET，成员是持有者 TaskId，分数是它的租约到期时刻；限速窗口记在 `:rate:<group>` Hash 的 `until` 与 `count`，键随窗口结束过期。`<group>` 是声明主名键的 16 位十六进制，领取请求的 `limits` 按声明摘要给出它与上限。领取脚本扫一个声明前先删掉到期名额、按余量判定，余量为 0 时跳过这个声明；领到的记录写 `slots` 字段并登记名额与计数。续租更新名额分数，结算（含取消）与释放删除名额。

图的 `:graph:<id>` Hash 另有 `succeeded` 与 `failed` 两个计数，子任务结算时累加，`batch` 操作按 root id 读出批次进度，取消数由已结束总数推出。

`finish_with` 的后继（`.then`、`.catch` 与 `failed` 钩子记录）随结算请求传进同一次 `finish` 脚本：脚本先按租约判定，租约失效时在任何写入前返回；赢下时写完终态再逐条按立即任务插入后继，后继的输入作为脚本参数随结果一起传入。

队列暂停、并发覆盖与维护状态的控制行记在 `:control` Hash，field 是 `<kind>:<name>`，值是行的 JSON，`state` 与到期时刻按十进制文本存；带期限的行另以到期时刻为分数记进 `:control:until`。读取控制行的脚本先删除已到期的行再返回其余各行，到期按 Redis 服务端 `TIME` 判断。

单次 Lua 至多检查 128 个候选或队列，客户端分批继续扫描，一次领取至多 8 批。已领到记录且累计耗时达到 250ms 时不再续领，直接返回已领到的记录，剩余积压留给下一次领取。每批各自生效，后续批次失败时返回已领取的记录，不丢弃已写入的租约。

脚本在写入任何租约前只读判定每个候选，判定中的任何错误都归于该候选。隔离不改动记录 hash，框架不再领取它，修复与重新入队由运维人工处理。

| 条件 | 行为 | 日志 |
| --- | --- | --- |
| 候选损坏：记录缺失、`m` 或 `a` 无法解码、声明不符、字段缺失或类型不符、generation 超出 int64、所属图或 root 不一致 | 移出 ready 索引，以 `task:<id>` 记入 `:quarantine` ZSET（分数为隔离时刻）；同批其余候选照常领取 | 错误日志带 `task_id` |
| 已写入租约却无法按本版本解码 | 同样移入 `:quarantine`，其余记录照常返回 | 错误日志带 `task_id` |
| parked child 的 `m` 无法解码或字段类型不符 | 移出 `:parked` 并记入 `:quarantine`；结算、释放与取消本身照常返回已提交的结果 | 错误日志带 `task_id` |

图子任务领取同时检查全局有效租约数和最早未完成 ordinal，所有进程共用图并发和重排窗口。

| 条件 | 行为 |
| --- | --- |
| 到期 child 被并发上限或重排窗口挡住 | 移出 ready ZSET，按 ordinal 放进图的 `:parked` ZSET |
| 同图 child 结算或释放租约 | 按空出的名额与新的窗口把最小 ordinal 的 parked child 放回 ready |
| child 租约过期而未结算 | 留在 ready 里按原时间重新领取，不唤醒其他 parked child |

领取因此不会每轮重新检查被挡住的 child，扫描成本不随图积压增长。

Cron 的游标、occurrence 和 Task 在同一次脚本内写入。脚本在第一次写入前校验代次、预期游标、任务冲突及容量。每个声明有两个 ZSET：就绪集合 `:cron-ready:<声明摘要>` 以下一次触发时刻为分数，供扫描取到期计划；字典序索引 `:cron-index:<声明摘要>` 分数全为 0，供 `list_cron` 按 id 用 `ZRANGEBYLEX` 分页。两者的成员都是 Active 计划的 id，注册、替换、推进与取消在同一次脚本里同步增删。

namespace 另有一个跨声明的字典序索引 `:cron-catalog`，分数全为 0，成员是全部 Active 计划的 id，与上面两个 ZSET 在同一次脚本里增删；声明删除后计划仍在其中，`cron_catalog`（`cron list`）靠它按 id 分页列出含遗留计划在内的全部计划。按名字筛选时脚本逐个读计划记录比对声明名字段 `name`，一次至多看 512 个成员，没凑满一页就返回看到的位置，Rust 侧从那里重发，读到已不是 Active 的成员时移出索引。早于这个索引写入的计划不回填：仍有声明的计划在进程启动重复声明时补进索引，声明已删除的旧计划要重建 Cron 计划数据才会列出。

升级前的 namespace 只有就绪集合，`list_cron` 发现索引成员较少时从就绪集合补齐：每次脚本至多 `ZADD` 512 个成员，进度按就绪集合的名次记在 `:cron-backfill:<声明摘要>`，脚本返回未完成后 Rust 侧重发，补齐后删掉进度键。M 个待补成员的总代价是 ⌈M / 512⌉ 次脚本，每次阻塞 Redis 的时间与 512 次 `ZADD` 相当，其他命令可以在两次脚本之间执行；回填期间就绪集合变化导致名次错位时，扫到末尾仍不齐就从头再扫一遍，`ZADD` 幂等，见 [STORAGE.md](STORAGE.md)。

跳过积压的 `advance` 只改写计划记录与两个 ZSET，不写 Task 与 occurrence；`latest` 对 `:occurrences:<id>:<incarnation>` 做一次 `ZREVRANGEBYLEX ... LIMIT 0 1`。补齐只比较成员数：新旧 binary 混跑时，旧 binary 取消一条计划只移出就绪集合，在索引里留下失效成员，随后旧 binary 新注册的计划只进就绪集合，两边数量相等就不会补齐，这条新计划不出现在 `list_cron` 与启动对账里。新 binary 推进这条计划时把它写进索引；`list_cron` 读到失效成员时把它移出索引，数量出现差额后的下一次 `list_cron` 也会补齐。

Lua 执行具有原子性，但错误不会回滚已经执行的写命令；损坏类型、人工改键和未经测试的代理行为不属于可恢复的业务拒绝。不要直接修改框架键。

图状态按 root TaskId 和 incarnation 隔离。取消 root 时原子关闭图，子任务读取立即得到取消状态，旧租约不能继续写入。物理清理分批完成，不在一次取消里遍历整个图。子结果保留至 root 不再需要它；每次 prune 最多处理 64 个逻辑记录或关联。终态记录、已关闭图与已结束的 Cron 计划以 `expires` 为分数进入 `:expires`，prune 只取分数不晚于「当前时刻减 grace」的条目，所以宽限期内的记录不被访问，传入的 grace 变小时也立即按新值回收。`:expires` 中无法解释的到期条目（种类未知、记录缺失或损坏）移入 `:quarantine` 并写 error 日志，不再挡住其后条目的清理。仍被未结束图保留的子结果索引按 1s 间隔再次检查，不影响公开保留期和结果可见性。

命令超时（`connect_timeout`）只让本次调用返回存储错误，不断开连接。黑洞主端点的判死机制与 [kxed-plugin-redis](../../plugins/redis/README.md) 相同（Fred unresponsive 检查、TCP keepalive、Linux 上的 `TCP_USER_TIMEOUT`），期限一律取 `connect_timeout`。

每次脚本调用都优先选已连接的池客户端，只在全部断开时才进入某个客户端的重连队列。调用方的 `admission_timeout` 或 `control_timeout` 到期后会丢弃请求 future。打过补丁的 Fred（见 `third_party/README.md`）把这条命令标记为已放弃，重连后不再写出。因此断线期间提交、已经按失败返回的接纳、取消或检查点，不会在恢复后迟到落地。补丁副本改名为 `kxed-fred`，是根 `[workspace.dependencies]` 里的 path 依赖，随 kxed 一起生效，下游应用不需要任何配置，见 [STORAGE.md 的依赖补丁](STORAGE.md#依赖补丁)。命令超时仍取 `connect_timeout`，没有降到调用方期限：后台领取在独立 task 中最多等一个租期，用来释放迟到提交的租约，更短的命令超时会截断这条路径。已经写进 socket 的命令不受补丁影响，所以检查点脚本在同一租约内拒绝 attempt 或写序号倒退的写入，同一 attempt 的 begin 与 interrupt 按写序号定先后，见 [STORAGE.md](STORAGE.md)。

Fred 禁止命令隐式重试。提交响应丢失时返回 `CommitUnknown` 或 `CronCommitUnknown`，由现有持久执行协议按 id 和幂等键恢复。`NOSCRIPT` 明确表示脚本尚未运行，适配器可以重新加载脚本并执行。客户端退出和重新连接不重置 namespace 格式或运行状态。`:format` 标记只在 namespace 没有任何键时由 `connect` 写入；已有键却缺标记说明标记或数据被删改，`connect` 返回 `CorruptRecord` 且不补写标记。空库判定逐页 `SCAN`，只在标记缺失时执行。

## 服务器繁忙与写满

服务器拒绝命令时，错误前缀说明脚本有没有写入。`BUSY` 表示另一个脚本占住服务器超过 `busy-reply-threshold`，不执行这条命令。`OOM` 表示 noeviction 实例已经写满：没有声明 flag 的脚本只在第一条写命令处被拒，之前没有写入。这两种错误都返回确定未写入的 `TaskStoreError::Overloaded`（503 `task_storage_busy`），调用方可以原样重试。后台的领取、续租、结算与清理按 `storage_retry_backoff` 退避。

`LOADING` 表示服务器还在加载数据集，却不能说明这条命令没有执行：Fred 的 `reconnect_errors` 缺省包含 `LOADING`，收到它时断开连接，并把同一个错误交给这条连接上全部在途的命令，其中排在后面、服务器加载完才执行的脚本可能已经写入。所以 `LOADING` 与断线一样按结论未知处理：接纳返回 `CommitUnknown`（504），读取返回 `Unavailable`，调用方按 TaskId 查询或用同一个幂等键重提。

| 服务器状态 | 带期限的接纳（`admit_by`）的结果 | 是否写入 | 调用方处理 |
| --- | --- | --- | --- |
| 长脚本超过 `busy-reply-threshold`（`BUSY`）、noeviction 写满（`OOM`） | 服务器一回复就返回 `Overloaded`，不等到期限 | 确定未写入 | 原样重试 |
| 加载数据集（`LOADING`） | 服务器一回复就返回 `CommitUnknown` | 未知：同一连接上在途的其他命令可能已经执行 | 按 TaskId 查询，或用同一个幂等键重提 |
| `CLIENT PAUSE`、进程被冻结、长脚本还没超过 `busy-reply-threshold` | 期限到时返回 `CommitUnknown` | 未知：命令已经发出，服务器恢复后会执行 | 按 TaskId 查询，或用同一个幂等键重提 |

用同一个幂等键重提时，两种结局都只落一条记录：命令后来被执行了，就返回那一条的 id；没有执行，就写入重提的这一条。写满期间健康检查仍然通过，因为它只读 `INFO` 与 `TIME`。删除其他键或调大 `maxmemory` 腾出内存后，同一个 store 不需要重连，提交、领取与结算就会恢复。

## 审计字段

Redis 记录保存与 SQL 审计列等价的操作者和时刻。操作者写成 `["<规范 id 或空串>", "<actor_type>"]`，时刻写成 Redis `TIME` 拼出的十进制微秒字符串。两者都用字符串，因为 Lua cjson 编码数字只保留 14 位有效数字，bigint id 和微秒时刻会失真。

| 位置 | 字段 | 含义 |
| --- | --- | --- |
| task hash `m` | `cb` | 提交者，取自这条 task 自己的 `TaskAdmission.actor`，读回为 `StoredTask.admission.actor` |
| task hash `a` | `ca`、`ua`、`ub` | 创建时刻、最后更新时刻与更新者，只写不读 |
| graph hash `a` | `ca`、`cb`、`ua`、`ub` | `cb` 取 root 的 `m.cb`，只写不读 |
| cron hash `a` | `ca`、`cb`、`ua`、`ub`、`da`、`db` | `cb` 是注册者，读回为 `StoredCronSchedule.admission.actor`；`da`、`db` 只在取消后存在 |

task 与 cron hash 的写入规则：

- admit、cron advance 与 graph append 新建 task 时，`m.cb` 取这条 task 自己的 `TaskAdmission.actor`，`ca`、`ua` 为当前时刻，`ub` 等于 `m.cb`。graph append 不把子任务的操作者改写成 root 的操作者；持久运行时在构造子任务 admission 时传入 root 的操作者，子任务由此继承 root。
- claim 与 release 写 `ub = scheduler`，由 Rust 以 `Actor::scheduler()` 传入。
- checkpoint 与 finish 写 `ub = m.cb`，即这条 task 自己的提交者。
- cancel 写 `ub = 调用者`。
- renew 与 prune 不写审计字段，prune 解除子任务关联时也不改 `a`。
- cron register 新建时 `cb`、`ub` 为注册者；advance 写 `ub = cron`；`replace_cron` 保留 `ca`、`cb`，写 `ua`、`ub` 为认领者；`cancel_cron` 是软删除，写 `ua`、`ub`、`da`、`db`。
- 重新注册已取消的计划按恢复处理：保留 `ca`、`cb`，写 `ua`、`ub` 为新注册者，删除 `da`、`db`。

graph 操作按下表更新 root task hash 与 graph hash 的 `a`。除 cancel 写调用者外，两个 hash 的 `ub` 都是 root 的 `m.cb`。

| 操作 | root task hash | graph hash |
| --- | --- | --- |
| `open_graph` 新建图 | 更新 | 创建，`ca`、`ua` 为当前时刻，`cb`、`ub` 为 root 的 `m.cb` |
| `open_graph` 图已存在 | 更新 | 不变 |
| `append_graph_child`、`append_graph_children` 插入子任务 | 不变 | 更新 |
| `seal_graph` | 不变 | 更新 |
| `checkpoint_graph_map` 从 Mapping 进入 Waiting | 更新 | 更新 |
| `begin_graph_reduce` | 更新 | 更新 |
| root finish 关闭图 | 更新 | 更新 |
| root cancel 关闭图 | 更新，`ub` 为调用者 | 更新，`ub` 为调用者 |

append 全部命中已有子任务，以及 Mapping 之后重复的 `checkpoint_graph_map`，都是重放，不写任何 hash。关闭图时 Redis 不逐个改写子任务 hash，子任务的关闭由 graph hash 的 `closed` 表示，关闭者只记在 graph hash 的 `ub`；SQL 存储则逐行改写被关闭子任务的 `updated_*`。

写入前按 `RedisTaskStoreConfig.actor_id` 调用 `Actor::stamp` 校验操作者，id 写 `ActorIdValue::subject()` 的规范文本：bigint 是不带前导零的十进制，uuid 是小写 hyphenated，varchar 是原文，零值写空串。subject 不是该类型的规范写法时返回 `InvalidRecord`，不写入任何键，例如 uuid 类型下的大写或无连字符写法、varchar 类型下超过长度上限的 subject。`TaskPlugin` 在连接前用 `[audit]` 的 actor id 类型覆盖该字段；应用自行调用 `RedisTaskStore::connect` 时需要设置同一类型，默认为 bigint，写法是 `RedisTaskStoreConfig::default().with_url(..).with_actor_id(kind)`。

脚本在一次操作的第一次写入前解码要更新的每个 `a`，同时更新 root 与 graph hash 的操作先解码两边。`a` 不是合法 JSON，或解码为字符串、数字等标量时返回 `CorruptRecord`，这次操作涉及的 hash 都保持原样。cron hash 的注册者从 `a.cb` 读回，因此 `a` 损坏时 `get_cron` 和对未取消计划的重复注册也返回 `CorruptRecord`；`scan_cron` 把这样的到期计划、以及 `m` 可解码但与 ready 索引或状态不一致的计划按 `(id, incarnation)` 放进 `CronDue::corrupt`，只有 `m` 无法解码或读不出 `incarnation` 时整次扫描返回 `CorruptRecord`。

`:format` 与各记录的 `format` 仍为 1，旧数据无需迁移。缺 `cb` 或 `a` 的旧记录照常领取、完成和取消，操作者读回为 `Actor::system()`。旧记录此后写入的 `a` 没有 `ca`，按 `m.cb` 复制的 `ub` 也保持缺省。

## 持久化边界

应用负责配置 Redis/Valkey 的磁盘持久化、备份和故障切换。框架不会修改服务端配置。需要进程重启后恢复时使用 AOF，并选择符合业务要求的 fsync 策略；本仓库验收使用 `appendonly yes`、`appendfsync always`、`maxmemory-policy noeviction`。仅启用 RDB 或使用 `appendfsync everysec` 会产生不同的数据丢失窗口，关闭持久化则不提供服务器重启恢复。

Lua 原子操作和租约不能消除异步复制故障切换造成的已确认写入丢失。旧主与新主并存、恢复旧快照或提升落后副本可能回退 Task 状态和 fencing 值。适配器不承诺跨这种故障的线性一致性，也不把 `WAIT` 当成共识协议。生产部署需根据可接受的 RPO/RTO 选择数据源和切换策略；业务副作用仍使用稳定业务键保证幂等。

## 业务结果落库

Map/MapReduce 子任务可以只计算和提交 Redis 中的执行结果。reducer 聚合完成后，直接提交负责业务数据库写入的持久 Task，并等待接纳确认。使用稳定业务幂等键，使 reducer 重试或恢复不会重复创建业务操作；落库 handler 通过幂等写入处理至少一次执行。

Event 用于可丢失通知。需要最终落库的流程不能依赖 Event listener 收到通知后才创建 Task，否则 Event 丢失时不会产生可靠重试。框架运行状态的持久写入与业务数据库写入是两个不同的成本维度，MapReduce 不要求每个 child 都写业务 SQL。

## 验证与依据

真实后端验证使用独立测试实例，设置 `KXED_TEST_TASK_REDIS_URL` 与 `KXED_TEST_TASK_REDIS_CONTAINER`。容器名必须以 `kxed-task-` 开头；测试会 SIGKILL 并重启该容器以验证 AOF，必须串行运行。本机由仓库根 `compose.yaml` 的 `task` profile 提供 `kxed-task-test-redis` 与 `kxed-task-test-valkey`，每轮先 `docker compose --profile task up --detach --wait --force-recreate --renew-anon-volumes task-redis task-valkey` 重建，变量由 `cargo xtask services env --kv <redis|valkey>` 生成，见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)。

黑洞用例还需要 `KXED_TEST_NETFILTER_IMAGE`（提供 `iptables` 的本地镜像，用 `docker compose --profile tools build netfilter` 构建 `kxed-test-netfilter:local`）。墙钟前跳用例按 `KXED_TEST_TASK_REDIS_URL` 的 scheme 起同种服务器的 faketime 镜像：`valkey://` 用 `KXED_TEST_VALKEY_FAKETIME_IMAGE`（`valkey-faketime` 服务构建的 `kxed-test-valkey-faketime:local`），其余用 `KXED_TEST_REDIS_FAKETIME_IMAGE`（`redis-faketime` 服务构建的 `kxed-test-redis-faketime:local`）。变量缺失时用例失败，不打印 UNKNOWN 后通过；`cargo xtask services rounds --kv <redis|valkey>` 开跑前核对本轮所需的两个镜像都已构建。

内存策略用例（`memory`）用 `KXED_TEST_TASK_REDIS_CONTAINER` 的镜像另起一次性容器，分别设 `allkeys-lru` 与 `--maxmemory 16mb` 加 noeviction，用完删除，不改轮次的专用实例。繁忙用例（`overload`）把专用实例的 `busy-reply-threshold` 临时调到 50ms，用 `SCRIPT KILL` 结束只读忙循环后还原；`CLIENT PAUSE` 一步暂停 3s。drain 用例（`drain`）对照 SQL 的 `tests/storage_sql/faults/drain.rs` 与 `tests/storage_sql/faults/shutdown.rs` 中不需要注入存储故障的场景。`task-kv` 轮次在这个套件之后还运行 kxed-smoke 的两进程队列控制用例（`control::redis_`）：两个服务进程与命令进程共用专用实例上的一个 namespace，`down`、`up`、`task queue pause` 与 `resume` 由一处写下，两个进程都跟上。

黑洞用例让辅助容器共享该容器的网络命名空间、丢弃 6379 入站包，断言故障中的调用在 `connect_timeout` 加 2s 内失败、规则撤销后同一个 store 在 30s 内恢复。规则依赖 Linux netfilter，Docker Desktop 与 OrbStack 的容器同样适用；经 macOS 宿主端口代理连接时，客户端内核看到的是代理而不是丢包，`TCP_USER_TIMEOUT` 路径只在 Linux 宿主直连容器时被覆盖。

```bash
cargo test --locked -p kxed-task --features storage-redis --test storage_redis -- --include-ignored --test-threads=1 --skip process::worker_entry
```

`process::worker_entry` 是进程用例拉起的子进程入口，缺父进程设置的变量时失败，直接运行套件时跳过它。`task-kv` 轮次把这条命令拆成两批运行：第一批跳过、第二批只选暂停、杀掉、重启或黑洞专用容器的模块，模块清单是 `tools/xtask/src/services/commands.rs` 的 `TASK_KV_CONTAINER_FAULTS`。

审计字段测试覆盖各写入路径的 `cb`、`ub` 与读回的操作者，graph 各操作写入哪个 hash，BigInt、UUID、VARCHAR 三种 id 类型的规范文本与拒绝写入，TaskPlugin 按 `[audit]` 覆盖 `actor_id`，缺 `cb`、`a` 的旧记录，以及 task、graph、cron hash 的 `a` 损坏时各写操作返回 `CorruptRecord`、领取把该记录移入隔离集合，且 `m`、`a` 不变。

共享后端性能由 `KXED_BENCH_TASK_DATABASE_URL` 选择，运行 `benchmark/` 中的 `kxed-task-orchestrator`，覆盖 N=1/2/4/8/10 的 Normal 与 MapReduce 完成吞吐、延迟、CPU、RSS 和参与进程。配置见 [benchmark README](../../benchmark/README.md)，实测数字见 [验收记录](../../docs/verification/README.md)。

实现依据 [Redis Lua 原子性](https://redis.io/docs/latest/develop/programmability/eval-intro/)、[Redis 事务不回滚](https://redis.io/docs/latest/develop/using-commands/transactions/)、[Valkey 持久化](https://valkey.io/topics/persistence/)和[Valkey 异步复制](https://valkey.io/topics/replication/)。INFO 的服务端字段依据 [Redis INFO](https://redis.io/docs/latest/commands/info/)，并在真实 Redis 与 Valkey 实例上核对。
