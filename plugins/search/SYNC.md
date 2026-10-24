# 搜索同步

`kxed_plugin_search::sync` 把 SeaORM 业务库的变更同步到实现 `IndexWriter` 的引擎。链路由三部分组成：业务事务内写入的 outbox，后台租约 relay，以及全量导入与零停机重建。同步是至少一次投递、最终一致；乱序由版本号拦截。

## 表

`sync::migrate(&db)` 建立三张表，可重复执行。`search.sync.enabled = true` 时 `SearchPlugin` 在 start 中自动执行迁移。

迁移先只读目录：三张表的全部列与四个二级索引都存在时直接返回，不执行任何 DDL。PostgreSQL 的 `CREATE INDEX IF NOT EXISTS` 与 `ADD COLUMN IF NOT EXISTS` 即使无事可做也要先拿表锁，每次启动都执行会在业务长事务后面排队，并让此后全部 outbox 写入排在它后面。结构不完整时才执行 DDL：PostgreSQL 在一个事务里先设 `SET LOCAL lock_timeout = '5s'`，再用 advisory lock 串行化多进程同时迁移；等锁超时迁移失败，plugin start fail-closed，锁释放后重启即可补齐。MySQL 与 TiDB 的 DDL 自带元数据锁。

| 表 | 列 | 用途 |
|---|---|---|
| `kxed_search_outbox` | `id` 自增、`index_name`、`item_key`、`created_at`、`lease_owner`、`lease_until`、`attempts`、`last_error` | 待同步的变更；`id` 即序号 `seq` |
| `kxed_search_dead_letter` | `id`、`index_name`、`item_key`、`seq`、`reason`、`attempts`、`failed_at` | 放弃自动重试的变更 |
| `kxed_search_import_progress` | `target_index` 主键、`index_name`、`last_key`、`started_seq`、`rows_done`、`state`、`updated_at`、`previous_index` | 导入与重建的断点，重建切换前的别名指向 |

时间列都是应用时钟的 Unix 毫秒。各方言的时间类型与 `now()` 写法不同，租约比较只要求进程间时钟偏差远小于租约时长。TiDB 的 outbox 表带 `AUTO_ID_CACHE=1`：默认的按实例缓存自增区间会让不同 TiDB 实例分配的 id 与分配顺序无关，而 id 是版本号。

## 写入

业务代码在自己的事务里调用 `Search::record_change(&txn, index, key)`、`record_changes` 或类型化的 `record::<M>(&txn, &model)`。三者的连接参数收 `&impl AsConnection`，`ctx.transaction` 交给闭包的 `Arc<DatabaseTransaction>` 与 `ctx.db()?` 的 `Arc` 直接传引用。outbox 行与业务行同一事务提交或回滚，回滚不留下 outbox 行。

outbox 只记录 key，不记录内容与操作类型。relay 处理时回读当前业务行：行不存在、主键格式不符或 `Searchable::document()` 返回 `None` 都同步为删除。

`record_change` 必须写在业务行之后。业务行的行锁让同一 key 的两次变更按提交顺序分配序号；先写 outbox 再改业务行时，后提交的事务可能拿到更小的序号。

`index` 为 1 到 128 字节，`key` 为 1 到 255 字节，超出返回 `SearchError::InvalidRequest`。`key` 必须等于 `Searchable::key`，即主键的字符串形式；relay 与导入据此把它解析回主键。只支持单列主键。

## relay

`SyncRelay::new(search, registry)` 创建 relay，`SyncRegistry::new().register::<M>()` 把索引名映射到实体。`search.sync.enabled = true` 时 `SearchPlugin` 在 start 中创建 relay、发布为 `SyncRelay` state，并以托管 service task 运行 `SyncRelay::run`，drain 时按「停止」收尾。`run_once` 与 `drain_for(timeout)` 供测试和运维手动推进。

每一轮：

1. 租约领取：选出 `lease_until <= now` 的行作为候选，排除同一 key 已有有效租约的行；再执行 `UPDATE ... SET lease_owner = token, lease_until = now + lease, attempts = attempts + 1 WHERE lease_until <= now AND id IN (...)`；最后按令牌读回。条件 UPDATE 在四种方言都逐行原子，不依赖 `SKIP LOCKED` 或 `NOWAIT`，两个 relay 抢同一行时只有一个的 UPDATE 生效。候选按 id 序沿 claim 索引 `(id, lease_until)` 扫描，跳过未到期与被排除的项，取满 `search.sync.batch_size` 条即停，每轮扫描第 `batch_size` 条候选之前的索引项，其中包括 id 靠前、仍在重试退避中的行。两种列序的取舍与 notify 相同，见 [notify 的投递](../notify/README.md#投递)。
2. 读取导入进度，得到每个索引的导入版本 `fence` 与进行中的重建目标。进度在领取之后读：领到的行都已提交，这一轮读不到的导入必然在这些行提交之后才开始扫描，读到的是它们的新状态。
3. 按 `(index, key)` 合并，版本取该 key 本轮领到的最大序号，按索引分组。
4. 序号不超过 `fence` 的 key 换发新序号：追加新行后删除旧行，本轮不写入。原因见「导入」。
5. 首次遇到的索引调用 `ensure_index`，再按 key 批量回读业务行生成 `IndexOperation`。主索引写入整批 `Unavailable` 时（引擎把写入缺失索引也归为这一类，见下文）丢掉该索引已 ensure 的记录，下一轮重新调用，索引被外部删除或端点换了实例后由此自愈。该索引有双写中（进度为 `running` 或 `switching`）的重建时不调用 `ensure_index`，原因见「重建」。
6. 按 `EngineCapabilities::max_batch_docs` 与 `max_batch_bytes` 切批调用 `upsert_batch`，版本号为序号。主索引某一批整批 `Unavailable` 后，同一索引本轮余下的批次不再发送，直接按不可达退避、不计 attempts。有进行中的重建时，主索引写入成功或整批 `Unavailable` 后同一批再写入重建目标，规则见「重建」。
7. 结算后刷新积压指标。统计要扫描整个 outbox，无论是否领取满一批，每个 relay 至多每 5 秒刷新一次（`SyncRelay::with_status_interval` 可调整，`Duration::ZERO` 表示每个成功轮次都刷新），积压清零后 gauge 最多滞后一个间隔。统计有独立期限（2 秒，且不超过四分之一租约），不占用本轮剩余租约；失败或超时同样计入节流，只记 `warn` 与计数，不改变已结算的本轮结果。慢盘大积压下统计持续超时也不会让每个成功轮次都重跑全表扫描，代价是积压 gauge 停在旧值，由 `kxed_search_sync_status_last_success_timestamp_seconds` 发现。

本地截止时间是租约开始后四分之三租约。提交每一批之前检查它，过了就不再提交；每次引擎写入也以它为期限，超时的请求被放弃。两种情况下剩余 key 都保持租约，计入 `RelayReport::abandoned` 与 `kxed_search_sync_operations_total{outcome="abandoned"}`，并记一条限频的 `warn`（`search sync relay abandoned keys at the round deadline`），到期后被任意 relay 重领；领取时已加的 attempts 不退还。

本轮截止约束 relay 对引擎写入的期限，也是停止宽限的上限（见「停止」），不约束数据库语句：引擎自身的 `timeout` 短于四分之三租约（见「配置」），通常先触发，这时请求的超时与断连按整批 `Unavailable` 退避，行从 `poll_interval` 起的退避后即可被重领，不保持租约。服务端仍可能在客户端放弃后执行这次请求：`external_versions = true` 的引擎按版本拒绝晚到的旧写入，`external_versions = false` 的引擎依赖服务端按请求到达顺序执行。

本轮因数据库错误、停止或调用方丢弃而提前交还令牌时（见「停止」），未提交的行立即交还；请求已发出但超时的 chunk 的行排除在交还之外，仍等租约到期，在途的旧写入不会与提前接手者的新写入并发。`external_versions = false` 的引擎（Meilisearch、Typesense）上，一轮在写入请求返回之前被停止或丢弃时，这个仍在途的 chunk 的行同样排除在交还之外：引擎不按版本拒绝旧写入，晚到的旧写入会覆盖接手者的新写入。

数据库语句没有客户端期限，整轮（领取、读进度、回读与结算）以租约到期为上限，超时的一轮按数据库错误返回 `Unavailable` 并交还本轮令牌，被锁住或挂起的数据库不会让 relay 无限期停在一轮里。客户端放弃后服务端的语句仍可能在锁释放后执行，例如领取的 `UPDATE` 把行租给已放弃的令牌并计一次 attempts，这些行在租约到期后被重领。

### 停止

托管循环在一轮返回错误后按 `backoff(连续失败轮数)` 等待再领取，任一轮成功后回到 `poll_interval`。一轮没有任何批写成功（`RelayReport::written` 为 0）且出现不可达或放弃（`RelayReport::unavailable` 或 `RelayReport::abandoned` 大于 0）时同样计为失败轮，即使领满一批也不立即继续：引擎整体不可达期间领取与写入按退避减速，不随积压线性增长。`reindex` 的追平阶段按同一规则退避。轮次失败、积压统计失败与交还失败的 `warn` 日志每个调用点每 10 秒至多一条，带上被省略的次数，次数本身由指标计数。

托管循环收到 stop 时不丢弃进行中的一轮。`SearchPlugin` 在 drain 中调用 `SyncRelay::stop_by(round, release)` 设定两段期限：进行中的一轮取退出窗口的四分之一（至少 500ms），且不晚于本轮截止时间，交还租约再取十分之一（至少 250ms），两者之和不超过剩余退出窗口。已过本轮截止仍在结算的一轮收到 stop 即被放弃，按宽限到期处理：交还令牌、退还 attempts，已发给引擎的写入按至少一次投递由接手者重写。自行驱动 `run` 且未调用 `stop_by` 时，一轮以本轮截止时间为界，交还以四分之一租约为界。stop 可能早于 drain 调用 `stop_by` 到达空闲的循环，交还因此先按四分之一租约开始，期间 `stop_by` 发布后改以 `release` 为界。

- 宽限内本轮结束：按正常结算落库。
- 宽限到期：放弃这一轮，已结算的索引保持结算结果，其余仍由本轮令牌持有的行被交还，`run` 以 `warn` 记录后返回。`external_versions = false` 的引擎上写入请求仍在途的 chunk 不交还，租约到期后再被重领。

手动推进的 `run_once`、`drain` 与 `reindex` 的追平阶段由调用方驱动，调用方可能在一轮中途丢弃 future，例如 HTTP 连接在退出窗口到期时被取消，或 Task 在 drain 到期时被取消。被丢弃的一轮在后台以四分之一租约为期限交还本轮令牌，与宽限到期相同，包括不交还 `external_versions = false` 的引擎上仍在途的 chunk。`stop_by` 之后这三个入口返回 `SearchError::Unavailable`，不再领取：托管循环已经交还租约，此时新领取的行会在进程退出后停滞一个租约。

交还执行一条 `UPDATE ... SET lease_owner = NULL, lease_until = now, attempts = attempts - 1 WHERE lease_owner IN (tokens)`：这些行立即可被任何 relay 领取，本次领取不计入 attempts，`last_error` 保持原值。`tokens` 是本轮令牌，加上本 relay 近一个租约内因租约将尽、写入超时或数据库错误而留下租约的轮次。一轮因数据库错误（领取后按令牌读回 outbox、导入进度、重新入队或结算失败）返回错误时，relay 不等停机，立即以四分之一租约为期限交还本轮令牌；数据库抖动不是这些变更的失败，反复抖动不会消耗 attempts，也不会把正常变更推向 dead letter。这次交还同样失败时，这些行在租约到期后回到 pending，本次领取计入 attempts。被放弃时已发给引擎的请求仍可能生效，接手者会再写一次同一 key，与至少一次投递一致。交还以 `release` 为期限，失败或超时只记 `warn`，`run` 照常返回，这些行在租约到期后被重领；慢库不会把退出拖到托管任务超时。

### 状态机

```text
pending --claim--> leased
leased --Applied / Ignored--> 删除（只删仍由本令牌持有的行）
leased --Retryable、回读业务行的语句错误（逐行重读后只落在出错的 key 上）、单批错误--> backoff：lease_owner 清空，lease_until = now + backoff(attempts)
leased --Retryable 且 attempts >= max_attempts--> dead letter
leased --Failed、文档无法序列化、Searchable::key 或 document panic、单文档超过字节上限--> dead letter
leased --引擎整批或该条 Unavailable、同索引前一批整批 Unavailable、索引未在本 relay 登记，或回读业务行遇到连接层、暂时性数据库错误--> backoff，不计 attempts
leased --seq <= fence--> 以新序号重新入队
leased --进程崩溃、SIGSTOP、租约将尽、引擎写入超过本轮截止时间、无外部版本的引擎写入在途时被停止或丢弃--> 租约到期后回到 pending
leased --stop 宽限到期，或停止时仍留有租约--> 交还：立即回到 pending，本次领取不计入 attempts
leased --手动推进的一轮被调用方丢弃--> 后台交还：立即回到 pending，本次领取不计入 attempts；交还失败或进程随即退出时租约到期后回到 pending，计入 attempts
leased --本轮数据库错误或整轮超过租约--> 交还：立即回到 pending，本次领取不计入 attempts；交还失败时租约到期后回到 pending，计入 attempts
backoff --lease_until 到期--> pending
dead letter --replay_dead_letters--> pending（新序号）
```

`backoff(n)` 从 `poll_interval` 起按 2 的幂增长，封顶 `max_backoff`。不可达（整批或条目 `Unavailable`）的退避按本 relay 对该索引的连续不可达次数计算，该索引任一批全部条目都不是 `Unavailable` 时归零；其他索引的成功不影响它，单个索引缺失或过载时它的退避照常增长。长时间故障不会把正常变更推进 dead letter。

领到的行属于本 relay 没有登记的索引时按不可达处理：按本 relay 对该索引的连续不可达次数退避、不计 attempts，计入 `unavailable`，`last_error` 写 `search index is not registered with the relay that claimed it`，并记一条限频的 `warn`（每 10 秒至多一条，带索引名与被省略的次数）。滚动发布期间旧进程领到新索引的行因此不进 dead letter，由登记了它的进程写入；旧进程的退避同样推迟新进程领取这些行，至多一个 `max_backoff`。没有任何进程登记的索引名，它的行一直留在 outbox，积压指标与 `KxedSearchSyncLagHigh` 会报出来，清理方式见「改字段类型」。

回读业务行的数据库错误按 `kxed_plugin_seaorm::ErrorCause` 分类：`connection`（取不到连接、执行中断连、服务端关停等）与 `transient`（语句超时、锁等待超时、死锁、序列化冲突、磁盘与内存等资源耗尽、SQLite BUSY/LOCKED）都归为 `Unavailable`，与引擎整批 `Unavailable` 走同一退避，不计 attempts；其余语句错误消耗 attempts，达到 `max_attempts` 进 dead letter。整批回读语句出现这类错误时（例如某一行在非空字段上是 NULL、解码失败），relay 对本批 key 逐个重读，只有重读仍报错的 key 消耗 attempts，同批其他 key 照常写入；逐个重读遇到连接层或暂时性错误时整批按 `Unavailable` 退避。

第一条单行重读回与整批语句相同的服务端错误码时，错误与具体行无关（缺表、权限不足、未列入暂时性的资源类错误），整批同样按 `Unavailable` 退避、不计 attempts，不再逐行重读；与凭据错误一样，这类错误要改配置或恢复资源后才消失，由 `unavailable` 计数与 `KxedSearchSyncLagHigh` 告警发现。解码失败没有服务端错误码，仍按单行处理。

暂时性错误不计 attempts 的代价是确定性的超时：某一行的回读语句总是超过 `statement_timeout`（或 MySQL `max_execution_time`）时，这些行会一直退避重试，不进 dead letter，由 `KxedSearchSyncLagHigh` 告警发现，处理方式是给回读查询补索引或放宽语句超时。

应用实现的 `Searchable::key` 与 `Searchable::document` panic 时，relay 捕获 panic，以 `error` 日志记录索引名、key 与 panic 消息，把该 key 直接移入 dead letter（原因含 `panicked`），本轮照常结算，不让托管 relay 任务退出。`key()` panic 时无法从这一行得到 key，relay 逐个重读本批 key 定位到它。workspace 的 profile 若改为 `panic = "abort"`，这层隔离不再生效。

凭据错误或授权缺失只有改配置后才恢复，因此按 `Unavailable` 退避、不计 attempts，变更留在 outbox，不会因错误凭据在 `max_attempts` 后进 dead letter；日志和 `unavailable` 计数是发现它的途径。各引擎的判定：

| 引擎 | 判定 | 处理与日志 |
|---|---|---|
| HTTP 引擎（Elasticsearch、OpenSearch、Meilisearch、Typesense） | `401`、`403`；Elasticsearch 与 OpenSearch 的 bulk 单条 `401`、`403` 同样算 | 整批 `Unavailable`，以 `error` 级日志记录引擎名、操作和状态码，不含凭据与回包原文。Typesense 的导入端点不按 JSON 解析回包，同样经这条路径记录 |
| ClickHouse | 按异常码：`192`-`195` 未知用户、密码错误或缺失、来源地址不允许，`291` `DATABASE_ACCESS_DENIED`，`497` `ACCESS_DENIED`，`516` `AUTHENTICATION_FAILED`，以及用户 profile 只读或副本不活跃时写入与版本预查收到的 `164` `READONLY`；没有异常码时按 `401`、`403`。原生 SQL 以 `readonly=1` 执行，它的 `164` 是语句本身要写，仍按请求错误返回 | 版本预查与 INSERT 都整批返回 `Unavailable`，记同样的 `error` 日志 |

索引、collection 或表缺失时：

| 条件 | 行为 |
|---|---|
| Elasticsearch 与 OpenSearch 写入本进程尚未确认存在的索引 | 先探测，从未确认过的索引不存在则 `write_batch` 逐条返回 `Failed`（提示先 `ensure_index`）。`drop_index` 删除的索引之后按从未确认处理 |
| Elasticsearch 与 OpenSearch 的 bulk 中删除不存在的文档 | 返回 `404 not_found`，按 `Applied` 处理 |
| 已确认的索引被外部删除，集群的 `action.auto_create_index` 排除了 `index_prefix`（见 README「Elasticsearch 与 OpenSearch」） | bulk 条目回 `404` `index_not_found_exception`，引擎把该索引记为已删除并整批返回 `Unavailable`；此后写入它时重新探测，探测到仍不存在同样整批返回 `Unavailable`，直到 `ensure_index` 重新建出它 |
| 已确认的索引被外部删除，`action.auto_create_index` 未排除 `index_prefix` | 集群按动态 mapping 自动重建索引，写入照常成功，同步发现不了 |
| Typesense 写入缺失的 collection（导入与按 id 删除回 `404`） | 整批返回 `Unavailable` |
| ClickHouse 写入缺失的表（`UNKNOWN_TABLE`） | 整批返回 `Unavailable`，同时丢掉列缓存 |

上表整批返回 `Unavailable` 的缺失情形不计 attempts：缺失多发生在 Typesense 重建切换的缺口期或索引被外部删除之后，relay 重新 ensure 或等别名建好即可恢复。relay 区分不出真不可达与缺失索引，任一批不可达之后都会在下一轮重新 `ensure_index`，Meilisearch 每次恢复因此多两个 task（建索引与 settings）。

引擎整体过载同样按整批 `Unavailable` 处理。过载与资源耗尽不是文档的问题，不应在约三分钟的退避序列后把正常变更推进 dead letter。

| 引擎 | 条件 | 行为 |
|---|---|---|
| Elasticsearch、OpenSearch | bulk 回包里每一条都是 `429` 或 `5xx` | 整批返回 `Unavailable` |
| Elasticsearch、OpenSearch | 只有部分条目为 `429`、`503` 或错误类型为 `es_rejected_execution_exception` | 这些条目逐条返回 `OperationOutcome::Unavailable`，relay 按不可达退避、不计 attempts，导入按整批不可达重试；其余 `5xx` 条目逐条 `Retryable` |
| ClickHouse | 写入是一条 INSERT，遇到可重试的异常码：过载，含 CPU 过载 `745` `SERVER_OVERLOADED`、配额超限 `201`、超时、副本暂不可用，以及磁盘空间不足 `243` 与写盘 IO 失败 `75`、`204`、`275`、`294` | 整批返回 `Unavailable`，写入前的版本预查遇到这些码时同样如此 |
| Typesense | 磁盘或内存越过阈值后以 `422` 和 `running out of resource type` 拒绝写入 | 导入、按 id 删除、建 collection 与 `PUT /aliases` 同样返回 `Unavailable` |

导入与重建也一样：一页整批不可达或条目 `Unavailable` 用尽 `max_attempts` 时导入返回错误、不写 dead letter，重建不切换别名、不删除旧索引，进度保持 `running`，资源恢复后再次调用从断点续传。

Elasticsearch 与 OpenSearch 的已确认索引在导入中途被外部删除时，前半段同样如此：这一页重投时探测到索引缺失，按整批不可达用尽 `max_attempts` 后导入返回 `Unavailable`，不写 dead letter，断点停在上一页。但这种情形不能续传：

- relay 下一轮重新 `ensure_index` 建出的是空索引，断点之前已写的页不在里面。
- 再次调用 `import` 时断点有值，不会调用 `ensure_index`，索引未被重建前一直返回 `Unavailable`；被 relay 或其他进程重建后续传能成功，但只补断点之后的行。
- 须放弃这次进度从头导入，做法是调用 `reindex`：它从头导入一个新的物理索引，再切换别名。

Meilisearch 的一个 task 只能整体成功或整体失败，引擎据此把失败还原成逐条结果：`internal` 与 `system` 类错误整批返回 `Unavailable`；输入类错误把这一段对半拆开重投，直到坏文档落到单条并返回 `Failed`，同批其他文档照常写入；索引不存在或主键无法推断这类索引级错误不拆分，整段返回 `Failed`。`ensure_index`、`drop_index` 与 `swap_alias` 的 task 失败同样按类型区分：`internal`、`system` 与被取消的 task 返回 `Unavailable`，其余返回 `Engine`。等待 task 超过 `meilisearch.task_timeout` 时先尽力 `POST /tasks/cancel?uids=<uid>` 再返回 `Unavailable`，这个取消请求途中被丢弃时在后台补发；轮询 task 失败，或等待被调用方丢弃（relay 的本轮截止、停止宽限、整次写入期限）时，同样在后台尽力取消这个未完成的 task。取消失败只记 `warn`；relay 或导入重投整批时队列里不会叠加同一批的旧 task。逐条 `Failed` 与 `Engine` 的消息只带 Meilisearch 错误码，不带回包里的 `message`，后者可能含文档字段值；Typesense 导入失败的条目同样只返回固定文本。

删除与释放都带 `lease_owner = token` 条件：租约过期后被他人接手的行，由接手者决定去向。移入 dead letter 时先在事务里用一条带 `lease_owner = token` 的语句删除这一批的全部行，删除行数等于行数时整批写入 dead letter；不相等说明有行已被接手，回滚后逐个 key 删除，只为删除到行的 key 写入 dead letter。结算晚于租约到期、行已被接手时不会多出一条 dead letter；没有行被接手的常见情况下，整批 dead letter 只用一条删除语句，慢库上满批结算不会拖过租约。

## 版本与乱序

序号即 outbox `id`。relay 写入的内容是处理时读到的当前业务行，它不早于该序号对应的提交。因此写入版本 `v` 的内容不旧于第 `v` 次变更，最大序号的写入最终带着最新状态。

`external_versions = true` 的引擎按版本拒绝旧写入（返回 `Ignored`），两个 relay 同时处理同一 key 也不会回退。`external_versions = false` 的引擎没有这层保护，relay 用以下方式缩小乱序窗口：

- 进程内只有一个 relay 循环，同一索引的批次串行提交。
- 领取时排除同一 key 已有有效租约的行。两个 relay 的候选查询与 UPDATE 之间仍有竞态窗口，可能同时领到同一 key 的不同行。
- 租约将尽时停止提交，缩小进程暂停后恢复、与接手者并发写入的窗口。暂停发生在提交请求已发出之后时，这个窗口无法用租约关闭。

在这些窗口里，旧读取可能覆盖新读取。导入写入不在这些窗口里：导入读到的快照晚于 relay 写入的新状态落地时，导入按「导入」一节的写后重读把该 key 重新交给 relay，最终写入的是当前状态。后续任一变更会再次写入当前状态；对不能容忍短暂旧值的数据，应选择支持外部版本的引擎，或让写入量低到同一 key 几乎不并发。

MySQL 5.7 在重启后把自增值重置为 `MAX(id) + 1`；outbox 清空后重启会复用已发放的序号，已写入引擎的更高版本会压住之后的变更。MySQL 8、TiDB、PostgreSQL 与 SQLite `AUTOINCREMENT` 不复用序号。

## 导入

`Search::import::<M>(ImportOptions)` 按主键 keyset 分页扫描 `M::find()`，每页转成文档后批量写入。页大小默认 `search.sync.import_page_size`。

导入版本 `started_seq` 通过插入再删除一行 outbox 占位取得，高于此前分配的全部序号；用 `MAX(id)` 不行，已处理的行被删除后最大值会回退。序号与进度行在同一事务写入。

导入开始前已分配序号的事务，可能在导入读过这一页之后才提交；它的变更若按原序号写入，会被更高的导入版本压住而丢失。relay 因此把序号不超过该索引导入版本的变更换发新序号再处理，新序号高于导入版本，写入的是业务库的最新状态。

`external_versions = false` 的引擎（Meilisearch、Typesense）不按版本拒绝导入写入。导入一页从读取业务行到写入完成之间，relay 可能已把导入开始后的新变更写进去，导入随后写入的旧快照会覆盖它，重试退避把这个窗口拉长到分钟级。这类引擎上导入做两件事：页内整批不可达或条目 `Retryable`、`Unavailable` 时，每次重试前按待写的 key 重读业务行再生成写入；每页写入成功后、提交断点之前，再按本页写入成功的 key 重读业务行，与写入的文档不同、行已删除或文档无法序列化的 key 以新序号写入 outbox，与断点同一事务提交。一页因不可达用尽次数而返回错误时，已写入的 chunk 同样重读，变化的 key 单独提交进 outbox，断点不推进。

每页的写入、写后重读与断点提交在独立 task 里完成，调用方中途丢弃 future（HTTP 取消、Task drain 到期）时这一段照常做完：断点提交后本页的扫描行数计入 `kxed_search_import_rows_total`，这一段返回错误时记一条限频的 `warn`（`search import page failed`，每 10 秒至多一条，带上被省略的次数）。进程在这期间退出等同崩溃：独立 task 随进程结束，断点停在上一页，续传重做这一页。新序号高于导入版本，relay 在导入写入之后按当前业务行再写一次；重建期间这次写入同样经双写进入重建目标。`external_versions = true` 的引擎由版本拒绝晚到的旧快照，不做这两次重读。

每页写入成功后在同一事务里写入本页的 dead letter 并记录 `last_key` 与累计行数。同一页可能被提交两次：调用方断连后旧页仍在独立 task 里跑完，期间续传从同一断点重做了这一页；或者同一索引的两次并发 `reindex` 共用一个物理索引（见「重建」），各自从同一断点导入。

断点更新因此带条件：进度行的 `started_seq` 仍是本次导入，且累计行数仍是本页开始时的值，两次调用的页大小不同时同样成立。不满足时（0 行）这一方不写本页的 dead letter，dead letter 只由先提交的一方写一份，断点不会退回旧页；`external_versions = false` 的引擎上它写后重读发现变化的 key 在断点判定之前写入 outbox、与判定同一事务提交，因为它的旧快照已经写进引擎；随后按进度行的断点继续扫描。这一个事务本身提交失败时（数据库不可用、连接中断、进程退出），先提交的一方已把断点推过本页，续传不重做这一页，这些 key 的旧快照留在引擎里，直到该行下次变更或重建；先提交的一方事务失败时断点不推进，续传重做这一页，不留旧快照。

进度行已被新导入重建（`started_seq` 不同）时返回错误。中断或 `max_pages` 达到后返回 `completed = false`，下一次调用从断点继续同一个 `started_seq`；已完成的导入再次调用会从头开始新的导入。页内的 `Retryable` 在 `max_attempts` 内退避重试，超出与 `Failed` 进 dead letter；整批不可达或条目 `Unavailable` 用尽次数时返回错误、不写 dead letter，断点停在上一页。

导入只写扫描到的行，不删除引擎里业务表已没有的文档。需要清理时用重建。

## 重建

`SyncRelay::reindex::<M>(ReindexOptions)` 零停机重建：

1. 新物理索引名为 `{index}__{毫秒时间戳}`；已有进行中的重建时复用它，从断点继续。复用时导入只续传读到的那一次导入（以进度行的 `started_seq` 识别），不重新登记进度：导入开始前重读进度，已不是 `preparing`、`running` 或 `switching`（被 `abandon_rebuild` 或 relay 放弃），或 `started_seq` 已变（另一次调用重新登记了同一目标）时返回 `SearchError::Engine`，表示这次重建已放弃，不切换别名，也不重建已被删除的目标；再次调用 `reindex` 按届时的进度复用或新建物理索引；已由同一次导入切换为 `done` 时按下文的并发完成返回成功。只有新物理索引名才登记新的进度行。
2. 导入新物理索引。进度先以 `preparing` 登记（对外报告为 `Running`），`ensure_index` 成功后用条件 UPDATE 改为 `running`，之后才扫描第一页。relay 只在进度为 `running` 与 `switching` 期间对它双写，导入期间的新变更不会丢失；`preparing` 期间目标还不存在，relay 只写主索引，不会因写到缺失的索引而放弃重建。这段时间结算的变更不会漏写目标：relay 领取之后才读进度，读到 `preparing` 时领到的行都提交在进度改为 `running` 之前，导入随后扫描到的已是它们的结果。
3. 再分配一个序号 `horizon`，等待序号不超过它的 outbox 行全部处理完，本 relay 同时参与处理；超过 `catch_up_timeout` 仍会切换，未追平的变更由 relay 继续写入新索引。积压计数以剩余的 `catch_up_timeout` 为期限，计数超时、计数或本 relay 的一轮返回 `Unavailable`（慢盘、数据库忙、引擎不可达）时按连续失败次数退避后继续，不让重建失败；其他错误照常返回。切换前用一条条件 UPDATE 把进度从 `running` 改为 `switching`（对外仍报告为 `Running`，relay 照常双写）：进度已被放弃（`failed`）时返回错误，不切换到被放弃的索引；进度已是 `switching`（上次调用在切换中途失败或崩溃，或并发的另一次调用正在切换）时接着切换。
4. 改指向的引擎先用 `IndexWriter::alias_target(index)` 读出别名当前指向，写入进度行的 `previous_index`（没有指向时写空串）；已有记录时沿用，不再读取。
5. `IndexWriter::swap_alias(index, physical)` 原子切换别名，再用条件 UPDATE 把进度从 `switching` 改为 `done`，双写停止。切换失败时进度保持 `switching`，再次调用 `reindex` 完成它。写 `done` 的语句报错时重读进度：已是 `done` 说明更新已提交、只是回执丢失，按本调用完成切换继续第 6 步并返回成功；重读不是 `done` 或重读失败时返回原错误。
6. 默认删除旧物理索引，`keep_previous = true` 时保留。改指向的引擎以第 4 步的记录为旧索引，互换内容的引擎以 `swap_alias` 的返回值为旧索引；别名此后服务的名字（改指向时是 `physical`，互换时是别名本身）永远不删除。第 5 步的 `swap_alias`、写 `done`、报错时的进度重读、`flush` 与删除在同一个独立 task 里完成，调用方在这期间丢弃 future（HTTP 取消、Task drain 到期），包括 `swap_alias` 尚未返回、写 `done` 已提交而回执未到时，进度照常改为 `done` 并删除旧索引；进程在这期间退出等同崩溃，`done` 未写入时再次调用 `reindex` 从 `switching` 继续，已写入时旧索引留待人工清理；`flush` 失败只记 `warn`，照常删除旧索引并返回成功，删除失败记 `warn`，旧索引留待人工清理。重建失败或被放弃时删除未切换的目标同样在独立 task 里完成。

同一索引可以并发调用 `reindex`：后发起的调用复用进行中的物理索引，各自导入与追平，同一时刻只有一个物理索引在重建。先完成切换的调用写 `done` 并删除旧索引；其余调用发现进度已由同一物理索引切换为 `done` 时直接返回成功，报告同一个 `physical`，`previous` 取进度行记录的切换前指向（互换内容的引擎没有记录，为 `None`），不再切换或删除。两个调用同时处在 `switching` 时都会调用 `swap_alias`，与切换回包丢失后的重试一样按已完成的切换处理，只有把进度改为 `done` 的那一个删除旧索引。

`swap_alias` 返回 `Unsupported` 的引擎不能重建：进度改为 `failed`，删除新物理索引后返回这个 `Unsupported`。改进度的语句报错时记一条 `warn` 并重读进度：已是 `failed` 照常删除新物理索引；否则不删除，进度停在 `switching`，留给再次调用 `reindex`。两种情况都返回原来的 `Unsupported`，不换成写进度的错误。`DatabaseEngine` 的索引就是业务表，不需要重建。

双写的结果只影响重建本身，主索引的结算只看主索引的结果。主索引写入整批 `Unavailable` 时目标照样写入，主索引缺失的缺口期里目标是唯一跟上变更的索引；这一批仍按不可达退避、不计 attempts。重建进行中 relay 不对主索引调用 `ensure_index`：Typesense 解析名字时同名 collection 优先于别名，缺口期建出的空 collection 会遮蔽之后建好的别名。

- 目标整批 `Unavailable` 或任一条目为 `Unavailable`：这一批按不可达退避、不计 attempts，保证目标不漏写。
- 目标写入超过本轮截止时间：这一批按租约将尽处理。
- 目标返回其他错误，或任一条目为 `Retryable`、`Failed`：放弃该重建，进度改为 `failed`，本 relay 与此后各轮不再双写，以 `error` 日志与 `kxed_search_sync_rebuild_abandon_total{index}` 记录。日志与计数只由把进度改为 `failed` 的 relay 记一次：改进度的语句报错时重读进度，已是 `failed` 即按本 relay 完成放弃记录，否则这一轮返回错误；进度已被其他 relay 放弃时只停止双写。主索引照常结算，不因目标被删除或映射不兼容而把变更推进 dead letter。漏写的目标不会被切换：进行中的 `reindex` 在切换前发现进度已是 `failed`，在独立 task 里删除该目标后返回错误，再次调用 `reindex` 从新的物理索引开始。
- 目标已进入 `switching` 时拒绝写入：它即将服务别名，不能放弃，这一批按不可达退避、不计 attempts；切换完成后重领的变更经别名写入，得到的结果按主索引的规则结算。进程在 `switching` 中崩溃时这些变更一直退避，直到再次调用 `reindex` 完成切换。

`SyncRelay::abandon_rebuild(index)` 供运维放弃进行中的重建，例如调用方在重建中途崩溃、进度一直停在 `running` 而 relay 持续双写：进度改为 `failed`，删除未切换的物理索引，返回它的名字；没有进行中的重建时返回 `None`。进度为 `switching`、改指向的引擎上别名已经服务该索引、或别名与同名索引都不存在（目标是唯一的副本）时拒绝放弃，再次调用 `reindex` 即可完成它。放弃只接受 `running` 与 `preparing` 的进度（relay 的放弃只接受 `running`），切换只从 `running` 或 `switching` 出发，两者由同一行的条件 UPDATE 互斥：放弃成功后切换不会发生，切换开始后放弃不会生效。放弃 `preparing` 的重建时导入可能仍在建索引，它建完后发现进度已是 `failed`，删除刚建的目标并返回错误；建索引、改进度与这次删除在独立 task 里完成，调用方中途丢弃 future 时目标同样被删除。`Search::sync_status(index).import.updated_at` 显示重建最近一次推进的时间。

各引擎的切换方式：

| 引擎 | 切换 | 首次重建时与别名同名的原索引 | 返回的旧索引 |
|---|---|---|---|
| `MemoryEngine` | 进程内别名表 | 切换时移除 | 原别名指向 |
| Elasticsearch、OpenSearch | 一次 `_aliases` 请求内 remove 与 add | 同一请求内 `remove_index` | 原别名指向 |
| ClickHouse | `EXCHANGE TABLES` 互换表名，需要 Atomic 数据库引擎 | 互换到新物理索引名下 | 新物理索引名，此时它持有旧数据 |
| Meilisearch | `/swap-indexes` 互换两个索引的内容；别名不存在时先建空索引 | 互换到新物理索引名下 | 新物理索引名，此时它持有旧数据 |
| Typesense | `PUT /aliases/{alias}` 原生别名 | 切换前删除 | 原别名指向 |

返回值等于别名本身时旧索引已被移除，不再删除。改指向的引擎在别名已指向 `physical` 时返回 `None`。切换生效而回包丢失、或切换后写 `done` 失败时，重试的 `swap_alias` 已看不到旧指向，所以旧索引名必须在首次切换前持久化；已有进度表缺少 `previous_index` 列时由 `migrate` 补上。互换内容的引擎要识别已完成的互换，否则重复调用会把旧数据换回别名：ClickHouse 建表时把表名写入表注释，注释随数据互换，别名表已带新物理索引的注释即说明互换已完成；Meilisearch 在 task 历史里查找同一对索引未失败的 `indexSwap`，找到时等待它结束，不再提交新的互换。

导入先以 `preparing` 写入进度行再调用 `ensure_index`，建索引前后中断都留有进度行，relay 在此期间不会放弃它，有写入流量时物理索引同样总能续传或由 `abandon_rebuild` 放弃。续传时进度为 `preparing` 就重新调用 `ensure_index`（首次建索引可能没有完成），成功后改为 `running`；进度为 `running` 且断点为空时同样重新调用；写过页或进入 `switching` 之后不再调用。ClickHouse 与 Meilisearch 在互换完成、进度改为 `done` 之前崩溃时，新物理索引名下已是旧数据，续传只把断点之后的少量行写进它，随后的切换识别为已完成，并删除这份旧数据。Meilisearch 超过 100 万条 task 后会自动清理最早的记录，识别依赖该互换仍在最近的 1000 条 `indexSwap` 记录中。

Typesense 首次重建时先删除与别名同名的 collection 再建别名。两步之间是缺口期：检索返回索引不存在，主索引写入按 `Unavailable` 退避、不计 attempts，变更照常写入重建目标，不进 dead letter。`swap_alias` 在删除之后对不可达的 `PUT /aliases` 退避重试至多 30 秒；仍失败时返回错误，进度保持 `switching`，缺口持续到别名建好。切换与随后写 `done` 在同一个独立 task 里执行，调用方中途丢弃 future 不会停在缺口期，进度也不会停在 `switching`；进程在两步之间退出时缺口同样留到再次调用 `reindex`。恢复步骤：确认 Typesense 可达后再次调用 `reindex`，它沿用同一个物理索引与第 4 步的记录，导入续传后直接建别名；不要调用 `abandon_rebuild`，它在缺口期拒绝放弃，否则会删除唯一的副本。`ensure_index` 遇到同名别名时直接返回，不再建出遮蔽别名的 collection。

## 启动建索引

`SearchPlugin` 启动时对 registry 登记的每个实体调用一次 `ensure_index`，不论是否开启同步。引擎返回 `Unavailable` 时只写 warn，启动与 readiness 不受影响，`Search` 记下这些索引，在首次 `keys`、`search`、`sync`、`remove` 或 `flush` 该索引前补建；补建仍不可达时这次调用返回 `Unavailable`，不读写，下一次调用再补建。同一索引同一时刻只有一次补建在途：并发的首次调用排队等它，成功后一起继续，失败时排队的调用拿到同一个错误，不各自重发；已建成的索引读写不加锁，不受其他仍在补建的索引影响。`prepare` 与 relay 建好索引后撤下这条记录。其他错误（例如已有索引的 mapping 与 schema 冲突）让启动失败，不带着与 schema 不符的索引运行。

## 改字段类型

Elasticsearch 与 OpenSearch 不能就地改已有字段的类型（例如 `keyword` 改成 `text`）。只改 `Searchable::schema` 的新版本启动时 `ensure_index` 对现有索引追加 mapping 冲突，启动失败；`reindex` 需要已启动的新版本才能调用，所以不能先部署再重建。升级步骤：

1. 新版本同时改字段类型和 `Searchable::INDEX`（例如 `articles` 改成 `articles_v2`）。新名字下没有旧索引，启动时按新 schema 建好，relay 从此把变更写进新索引。
2. 部署后调用一次 `Search::import::<M>(ImportOptions::default())`，从业务表全量写入新索引，中断后再次调用从断点续传。导入完成前检索只返回已导入的行。
3. 滚动发布期间两个版本同时运行：旧版本的 relay 领到新名字下的变更时退避、不计 attempts，由新版本写入；旧版本按旧名字写进 outbox 的变更，新版本的 relay 不认得这个名字，同样只退避，不进 dead letter。导入越过某行之后旧版本再改这一行，新索引就停在这一行的旧状态，所以旧版本全部下线后再调用一次 `Search::import::<M>(ImportOptions::default())`，上一次导入已完成时它从头完整导入一遍。
4. 这次导入写入了这些行的最新状态。旧名字下的 outbox 行此后没有进程处理，一直计入旧名字的积压：`./app search outbox list` 把旧名字列为 `registered` 为 `false`，`./app search outbox purge <旧名字>` 删除它下面的 outbox 行与死信，服务进程的 relay 在下一次积压统计时把旧名字的 `kxed_search_sync_pending_rows` 与 `kxed_search_sync_lag_seconds` 置零，积压告警随之消失。最后手工删除旧索引。

## dead letter

`Search::dead_letters(index, after, limit)` 按 id 升序列出放弃重试的变更与原因：`after` 为 `None` 时从头读，下一页把上一页最后一条的 `id` 传回 `after`。修复原因后调用 `Search::replay_dead_letters(index, after, limit)`：按新序号放回 outbox 并删除 dead letter，一次调用至多 `limit` 条（上限 `MAX_REPLAY_ROWS`，10000），每 500 条一个事务。它只处理调用开始时已有的 dead letter：重放后再次失败的行 id 更大，不会被同一次调用再读到。返回 `DeadLetterReplay { replayed, next, interrupted }`：`replayed` 是重新入队的 key 数；`next` 非空表示因上界停下、后面还有，传回 `after` 继续；`interrupted` 是中途的存储错误，此前各批已经提交并从 dead letter 表删除，`replayed` 仍然有效，`next` 为空，同样的参数再调用一次即续接。relay 会回读当前业务行，重放的是最新状态，不是失败时的快照。`Search::replay_dead_letters_by_id(index, &ids)` 只重放给出的 id，不存在或属于别的索引的 id 跳过，`next` 总是空。

## 观测

| 指标 | 类型 | 含义 |
|---|---|---|
| `kxed_search_sync_lag_seconds{index}` | gauge | 最旧未处理 outbox 行的年龄，无积压为 0；成功的一轮结束时刷新，每个 relay 至多每 5 秒刷新一次 |
| `kxed_search_sync_pending_rows{index}` | gauge | 未处理 outbox 行数，含退避与租用中的行，刷新时机同上 |
| `kxed_search_sync_operations_total{index,outcome}` | counter | `outcome` 为 `applied`、`ignored`、`retryable`、`failed`、`unavailable`、`reissued`、`abandoned`（本轮截止时放弃、保持租约等待重领的 key） |
| `kxed_search_sync_batches_total` | counter | 提交给引擎的批次数 |
| `kxed_search_sync_relay_round_failure_total` | counter | 返回错误的 relay 轮次，多为数据库不可用 |
| `kxed_search_sync_relay_last_success_timestamp_seconds` | gauge | 最近一次成功轮次结束的 Unix 秒 |
| `kxed_search_sync_status_failure_total` | counter | 积压统计查询失败或超时的次数 |
| `kxed_search_sync_status_last_success_timestamp_seconds` | gauge | 最近一次积压统计成功的 Unix 秒，只在成功时更新 |
| `kxed_search_sync_rebuild_abandon_total{index}` | counter | 因目标拒绝写入而放弃的重建 |
| `kxed_search_dead_letters_total{index}` | counter | 进入 dead letter 的 key 数 |
| `kxed_search_import_rows_total{index}` | counter | 导入扫描的业务行数，按提交了断点的页计 |

轮次失败时积压 gauge 停在最近一次成功刷新的值，数据库故障期间 lag 不会上涨。告警应同时看 `kxed_search_sync_relay_round_failure_total` 的增量与 `time() - kxed_search_sync_relay_last_success_timestamp_seconds`，`deploy/observability/prometheus-overload.yaml` 的 `KxedSearchSyncRelayStalled` 按此判定。relay 轮次成功而积压统计持续失败时 gauge 同样冻结，`KxedSearchSyncStatusStalled` 按 `time() - kxed_search_sync_status_last_success_timestamp_seconds` 与 `kxed_search_sync_status_failure_total` 的增量判定。

`Search::sync_status(index)` 返回积压行数、最旧积压年龄、dead letter 数与最近一次导入进度。

## 配置

| key | default | contract |
|---|---:|---|
| `search.sync.enabled` | `false` | 为 true 时 plugin 必须由 `SearchPlugin::with_sync(registry)` 构造，否则 start 失败 |
| `search.sync.batch_size` | `500` | `1..=5000`，每轮领取的 outbox 行数 |
| `search.sync.lease_duration` | `30s` | `1s`..=`1h`，须大于 `poll_interval` |
| `search.sync.poll_interval` | `500ms` | `10ms`..=`1m`，空闲轮询间隔与退避起点 |
| `search.sync.max_backoff` | `1m` | `poll_interval`..=`1h` |
| `search.sync.max_attempts` | `10` | `1..=1000` |
| `search.sync.import_page_size` | `500` | `1..=10000` |

时长取 humantime 文本；整数或带 `_ms` 后缀的旧键在启动前报错。

租约应远大于一轮领取、回读与引擎写入的耗时；否则 relay 会频繁放弃提交，行在租约到期后被重复处理。启用同步时，选中引擎的单次写入期限（Meilisearch 为 `meilisearch.timeout + meilisearch.task_timeout`，Elasticsearch、OpenSearch、ClickHouse、Typesense 为各自的 `timeout`）必须短于 `lease` 的四分之三，否则配置加载失败；默认值为 20 秒与 10 秒，低于默认租约的 22.5 秒。Meilisearch 的一次写入可能提交新增与删除两个 task，输入类失败还会拆批重投更多 task：这些 task 的等待共用一个 `task_timeout`，整次写入（含读取主键与提交请求）以 `timeout + task_timeout` 为界，到期返回 `Unavailable` 并取消未完成的 task，期限不随 task 个数叠加。ClickHouse 的一次写入依次发出列信息、版本预查与 INSERT 请求，Typesense 依次发出导入与删除请求，Elasticsearch、OpenSearch 首次写入某个索引时依次发出索引探测与 bulk 请求，整次写入同样以 `timeout` 为界，到期返回 `Unavailable`。

## 为什么不经过 kxed-task

outbox 行本身就是持久队列：租约提供互斥与崩溃接管，`attempts` 与 `lease_until` 提供重试与退避，dead letter 提供终止状态。再为每个 key 提交持久 Task 会让同一变更在 outbox 与 Task 表各存一份，并把按引擎 bulk API 合批的写入拆成逐 key 执行。因此本 crate 不依赖 `kxed-task`，也不要求应用注册 `TaskPlugin`。

## 测试

`cargo test --locked -p kxed-plugin-search --test integration sync::` 在 SQLite 上运行全部场景。

- 变更与重试：事务回滚、同 key 合并、删除、退避重试、dead letter 与重放、批次切分、回读时应用实现 panic 与单行解码失败只让该 key 失败。
- 引擎不可达：引擎不可达、条目过载不计 attempts、整批不可达后同索引余下的批次不发送、不可达退避按索引计数、未登记索引的行退避不计 attempts 并由登记它的 relay 写入、引擎不可达时托管循环减速、索引被删除后重新 ensure。
- 租约与停止：两个 relay 并发、租约过期接管、停止时交还租约与交还期限、手动推进被取消时交还与停止后拒绝领取、引擎写入超时放弃且停止时不交还超时的行、无外部版本的引擎写入在途时停止或被丢弃不交还这批行、数据库被锁住时一轮以租约为界、租约被接手后结算不写 dead letter（含一批中部分 key 被接手）。
- 导入：导入条目过载不写 dead letter、导入断点续传、同一页被提交两次时只留一份 dead letter 且断点不倒退、导入与旧变更、无外部版本的引擎上导入重试与写入后不覆盖 relay 的新状态、调用方丢弃导入后后台提交的页仍计入扫描行数。
- 重建与迁移：重建缺口期不建别名名下的索引且继续双写、迁移不阻塞写入、重建期间写入与别名切换、重建导入整批不可达时不切换、重建目标拒绝写入与放弃重建、切换中拒绝放弃且不漏写、并发重建共用一个物理索引、切换后 flush 失败仍删除旧索引、建索引前后中断续传同一目标、建重建目标期间的变更不放弃重建。
- 指标与托管：积压指标节流与统计失败节流、轮次失败指标、连续失败轮退避与 plugin 托管，后面的 plugin 在 start 里失败或被取消时托管 relay 走同一条退出路径、交还租约，同一个库上重启后排空（`sync::plugin_lifecycle`）。

启动建索引的两条失败路径（引擎不可达时照常启动并在首次写入前补建，并发的首次写入只补建一次；mapping 冲突时启动失败）用本地 Elasticsearch stub 验证：`cargo test --locked -p kxed-plugin-search --features elasticsearch --test integration startup_index::`。

下列场景只在一种数据库上执行：

| 场景 | 数据库 | 构造方式 |
|---|---|---|
| 迁移等锁 fail-closed | PostgreSQL | - |
| 导入 dead letter 与断点同一事务提交 | SQLite | 用触发器让断点更新失败 |
| 无外部版本的引擎上后到的页不写 dead letter、变化的 key 与断点判定同一事务进 outbox | SQLite | 用触发器让 dead letter 写入失败 |
| 写 `done` 与放弃重建的回执丢失 | SQLite | 用触发器让已生效的进度更新报错 |
| 回表遇到 `SQLITE_BUSY` 不计 attempts、追平阶段数据库忙时退避后仍切换 | SQLite | 另一连接持锁，relay 连接限定等锁时长 |

PostgreSQL、MySQL 与 TiDB 需要把 `KXED_TEST_SEARCH_DATABASE_URL` 指向隔离测试库（本机测试库与变量见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)），再运行 `cargo test --locked -p kxed-plugin-search --test integration sync::shared_database_sync -- --ignored`；每个场景会重建同步表与 `kxed_search_sync_items`。

`tests/integration/reindex_engines.rs` 在 Elasticsearch、OpenSearch、ClickHouse、Meilisearch 与 Typesense 的真实服务上各跑一遍完整链路：outbox 投递、并发写入与隐藏行下的第一次重建、从别名状态出发的第二次重建，结束时索引与业务表逐行一致且没有 dead letter。环境变量与各引擎测试相同，见 README「测试」。

`--features elasticsearch --test integration sync_processes:: -- --ignored --skip sync_processes::relay_entry` 用真实进程验证故障下的接管与恢复。relay 是同一测试二进制以 `sync_processes::relay_entry` 重新执行的子进程，以托管循环运行，引擎写入期限 1 秒（短于四分之三租约），每 100ms 把自己的指标写到父进程指定的文件。父进程持续提交变更，三个场景结束时都要求排空、没有 dead letter、索引文档数等于可见行数，且每个可见行按 (id, rev) 精确命中当前版本：

| 场景 | 故障 | 另外断言 |
|---|---|---|
| `kill_stop::relays_survive_kill_and_stop` | 三个 relay 中 SIGKILL 一个，SIGSTOP 另一个超过三倍租约再恢复 | - |
| `partition::relays_survive_partitions_from_the_database_and_the_engine` | 三个 relay 中的一个先与业务库分区四个租约以上，恢复后再与 Elasticsearch 分区三个租约以上，其余 relay 与父进程不受影响 | 分区期间其余 relay 排空积压；与业务库分区时被隔离者没有新的成功写入、`kxed_search_sync_relay_round_failure_total` 增长，恢复后不重启即再次完成成功轮次；与引擎分区时被隔离者的 `kxed_search_sync_operations_total{outcome="unavailable"}` 或 `abandoned` 增长 |
| `outage::relays_recover_from_a_stopped_and_a_paused_database` | 两个 relay 共用一个专用数据库容器，在积压未排空时先 `docker stop`、再 `docker pause`，各保持三个租约以上 | 每次中断期间每个 relay 的轮次失败计数增长，恢复后每个 relay 不重启即再次完成成功轮次，积压排空 |

分区由测试进程内的 TCP 转发注入，被隔离的 relay 经它连接业务库与引擎：切断期间新连接被本地接受但不连上游，已有连接两个方向都不再搬运字节，也不传递关闭，两端看到的是链路无响应而不是拒绝或断开；恢复后积压的字节按原顺序送达，等同分区短于 TCP 重传上限的链路。宿主机上的 relay 进程对容器而言是同一个源地址，容器内的 iptables 无法只隔离其中一个，所以不用 netfilter 镜像。

用户态转发与真实分区有一处不同：真实分区丢弃 SYN，切断期间新建的连接卡在 TCP 握手上，由客户端的建连期限封顶；这里新连接在本地立即完成 TCP 握手，挂起发生在其后的数据库或 HTTP 协议握手与读写上。两者都由客户端的连接期限封顶，但「TCP 握手阶段挂起」这条路径不在本场景覆盖范围内。

业务库中断场景按 `KXED_TEST_TASK_DATABASE_CONTAINER` 所指轮次库容器的镜像另起一个容器，固定发布到本机的一个空闲端口，`docker start` 后地址不变；轮次共享的库容器不受影响，结束时连同数据卷删除。父进程在中断期间不访问数据库，冻结的库上没有客户端期限的语句会一直等待。

需要设置 `KXED_TEST_SEARCH_DATABASE_URL` 与 `KXED_TEST_SEARCH_ELASTICSEARCH_URL`，业务库中断场景另需 `KXED_TEST_TASK_DATABASE_CONTAINER` 与本机 docker；本机服务由根 `compose.yaml` 的默认服务与 `search` profile 提供，变量由 `cargo xtask services env` 生成，`search-engines` 轮次在 PostgreSQL、MySQL 与 TiDB 业务库上各运行这三个场景（`--sql pg|mysql|tidb`）。前两个场景分别在 `kxed_search_proc` 与 `kxed_search_part` schema（PostgreSQL）或同名库（MySQL、TiDB）里建 outbox、dead letter、进度表与业务表，开始时删除重建，结束时删除；它们因此不与在测试库默认 schema 上删表重建的 `shared_database_sync` 场景冲突，可在同一 `--test integration -- --ignored` 进程内并发运行。测试账户需要建 schema 或库的权限，根 `compose.yaml` 的 PostgreSQL `kxed` 与 MySQL `root` 账户满足。
