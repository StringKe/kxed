# 搜索同步

`kxed_plugin_search::sync` 把 SeaORM 业务库的变更同步到实现 `IndexWriter` 的引擎。链路由三部分组成：业务事务内写入的 outbox，后台租约 relay，以及全量导入与零停机重建。同步是至少一次投递、最终一致；乱序由版本号拦截。

## 表

`sync::migrate(&db)` 建立三张表，可重复执行。PostgreSQL 用 advisory lock 串行化多进程同时迁移。`search.sync.enabled = true` 时 `SearchPlugin` 在 start 中自动执行迁移。

| 表 | 列 | 用途 |
|---|---|---|
| `kxed_search_outbox` | `id` 自增、`index_name`、`item_key`、`created_at`、`lease_owner`、`lease_until`、`attempts`、`last_error` | 待同步的变更；`id` 即序号 `seq` |
| `kxed_search_dead_letter` | `id`、`index_name`、`item_key`、`seq`、`reason`、`attempts`、`failed_at` | 放弃自动重试的变更 |
| `kxed_search_import_progress` | `target_index` 主键、`index_name`、`last_key`、`started_seq`、`rows_done`、`state`、`updated_at`、`previous_index` | 导入与重建的断点，重建切换前的别名指向 |

时间列都是应用时钟的 Unix 毫秒。各方言的时间类型与 `now()` 写法不同，租约比较只要求进程间时钟偏差远小于租约时长。TiDB 的 outbox 表带 `AUTO_ID_CACHE=1`：默认的按实例缓存自增区间会让不同 TiDB 实例分配的 id 与分配顺序无关，而 id 是版本号。

## 写入

业务代码在自己的事务里调用 `Search::record_change(&txn, index, key)`、`record_changes` 或类型化的 `record::<M>(&txn, &model)`。outbox 行与业务行同一事务提交或回滚，回滚不留下 outbox 行。

outbox 只记录 key，不记录内容与操作类型。relay 处理时回读当前业务行：行不存在、主键格式不符或 `Searchable::document()` 返回 `None` 都同步为删除。

`record_change` 必须写在业务行之后。业务行的行锁让同一 key 的两次变更按提交顺序分配序号；先写 outbox 再改业务行时，后提交的事务可能拿到更小的序号。

`index` 为 1 到 128 字节，`key` 为 1 到 255 字节，超出返回 `SearchError::InvalidRequest`。`key` 必须等于 `Searchable::key`，即主键的字符串形式；relay 与导入据此把它解析回主键。只支持单列主键。

## relay

`SyncRelay::new(search, registry)` 创建 relay，`SyncRegistry::new().register::<M>()` 把索引名映射到实体。`search.sync.enabled = true` 时 `SearchPlugin` 在 start 中创建 relay、发布为 `SyncRelay` state，并以托管 service task 运行 `SyncRelay::run`，drain 时按「停止」收尾。`run_once` 与 `drain` 供测试和运维手动推进。

每一轮：

1. 租约领取：选出 `lease_until <= now` 的行作为候选，排除同一 key 已有有效租约的行；再执行 `UPDATE ... SET lease_owner = token, lease_until = now + lease, attempts = attempts + 1 WHERE lease_until <= now AND id IN (...)`；最后按令牌读回。条件 UPDATE 在四种方言都逐行原子，不依赖 `SKIP LOCKED` 或 `NOWAIT`，两个 relay 抢同一行时只有一个的 UPDATE 生效。
2. 读取导入进度，得到每个索引的导入版本 `fence` 与进行中的重建目标。进度在领取之后读：领到的行都已提交，这一轮读不到的导入必然在这些行提交之后才开始扫描，读到的是它们的新状态。
3. 按 `(index, key)` 合并，版本取该 key 本轮领到的最大序号，按索引分组。
4. 序号不超过 `fence` 的 key 换发新序号：追加新行后删除旧行，本轮不写入。原因见「导入」。
5. 首次遇到的索引调用 `ensure_index`，再按 key 批量回读业务行生成 `IndexOp`。
6. 按 `EngineCaps::max_batch_docs` 与 `max_batch_bytes` 切批调用 `upsert_batch`，版本号为序号。有进行中的重建时，同一批再写入重建目标，两边结果取更差的一个。
7. 结算后刷新积压指标。

提交每一批之前检查本地截止时间：租约开始后经过四分之三租约就不再提交，剩余 key 保持租约，到期后被任意 relay 重领。

### 停止

托管循环收到 stop 时不丢弃进行中的一轮。`SearchPlugin` 在 drain 中调用 `SyncRelay::stop_by(deadline)` 设定宽限：取退出窗口的四分之一（至少 500ms），并为交还租约预留十分之一（至少 250ms）。自行驱动 `run` 且未调用 `stop_by` 时，宽限以本轮截止时间为界。

- 宽限内本轮结束：按正常结算落库。
- 宽限到期：放弃这一轮，已结算的索引保持结算结果，其余仍由本轮令牌持有的行被交还，`run` 以 `warn` 记录后返回。

交还执行 `UPDATE ... SET lease_owner = NULL, lease_until = now, attempts = attempts - 1 WHERE lease_owner = token`：这些行立即可被任何 relay 领取，本次领取不计入 attempts，`last_error` 保持原值。本 relay 近一个租约内因租约将尽或数据库错误而留下租约的轮次，在停止时一并交还。被放弃时已发给引擎的请求仍可能生效，接手者会再写一次同一 key，与至少一次投递一致。交还失败只记 `warn`，这些行在租约到期后被重领。

### 状态机

```text
pending --claim--> leased
leased --Applied / Ignored--> 删除（只删仍由本令牌持有的行）
leased --Retryable、回读失败、单批错误--> backoff：lease_owner 清空，lease_until = now + backoff(attempts)
leased --Retryable 且 attempts >= max_attempts--> dead letter
leased --Failed、文档无法序列化、单文档超过字节上限--> dead letter
leased --引擎整批 Unavailable--> backoff，本次领取不计入 attempts
leased --seq <= fence--> 以新序号重新入队
leased --进程崩溃、SIGSTOP、租约将尽--> 租约到期后回到 pending
leased --stop 宽限到期，或停止时仍留有租约--> 交还：立即回到 pending，本次领取不计入 attempts
backoff --lease_until 到期--> pending
dead letter --replay_dead_letters--> pending（新序号）
```

`backoff(n)` 从 `poll_interval` 起按 2 的幂增长，封顶 `max_backoff`。引擎整批 `Unavailable` 的退避按本 relay 连续不可达次数计算，任一批成功后归零；长时间故障不会把正常变更推进 dead letter。未注册的索引按可重试处理，滚动发布期间旧进程领到新索引的行不会立即进 dead letter。

HTTP 引擎（Elasticsearch、OpenSearch、Meilisearch、Typesense、Lake）把 `401`、`403` 归为整批 `Unavailable`，并以 `error` 级日志记录引擎名、操作和状态码，不含凭据与回包原文。凭据错误或授权缺失只有改配置后才恢复，按 `Unavailable` 退避、不计 attempts，变更留在 outbox，不会因错误凭据在 `max_attempts` 后进 dead letter；日志和 `unavailable` 计数是发现它的途径。Elasticsearch 与 OpenSearch 的 bulk 单条 `401`、`403` 同样整批按 `Unavailable` 处理。`404` 表示索引不存在，`write_batch` 逐条返回 `Failed`（提示先 `ensure_index`）；bulk 中删除不存在的文档返回 `404 not_found`，按 `Applied` 处理。

Meilisearch 的一个 task 只能整体成功或整体失败，引擎据此把失败还原成逐条结果：`internal` 与 `system` 类错误整批返回 `Unavailable`；输入类错误把这一段对半拆开重投，直到坏文档落到单条并返回 `Failed`，同批其他文档照常写入；索引不存在或主键无法推断这类索引级错误不拆分，整段返回 `Failed`。

删除与释放都带 `lease_owner = token` 条件：租约过期后被他人接手的行，由接手者决定去向。

## 版本与乱序

序号即 outbox `id`。relay 写入的内容是处理时读到的当前业务行，它不早于该序号对应的提交。因此写入版本 `v` 的内容不旧于第 `v` 次变更，最大序号的写入最终带着最新状态。

`external_versions = true` 的引擎按版本拒绝旧写入（返回 `Ignored`），两个 relay 同时处理同一 key 也不会回退。`external_versions = false` 的引擎没有这层保护，relay 用以下方式缩小乱序窗口：

- 进程内只有一个 relay 循环，同一索引的批次串行提交。
- 领取时排除同一 key 已有有效租约的行。两个 relay 的候选查询与 UPDATE 之间仍有竞态窗口，可能同时领到同一 key 的不同行。
- 租约将尽时停止提交，缩小进程暂停后恢复、与接手者并发写入的窗口。暂停发生在提交请求已发出之后时，这个窗口无法用租约关闭。

在这些窗口里，旧读取可能覆盖新读取。后续任一变更会再次写入当前状态；对不能容忍短暂旧值的数据，应选择支持外部版本的引擎，或让写入量低到同一 key 几乎不并发。

MySQL 5.7 在重启后把自增值重置为 `MAX(id) + 1`；outbox 清空后重启会复用已发放的序号，已写入引擎的更高版本会压住之后的变更。MySQL 8、TiDB、PostgreSQL 与 SQLite `AUTOINCREMENT` 不复用序号。

## 导入

`Search::import::<M>(ImportOptions)` 按主键 keyset 分页扫描 `M::find()`，每页转成文档后批量写入。页大小默认 `search.sync.import_page_size`。

导入版本 `started_seq` 通过插入再删除一行 outbox 占位取得，高于此前分配的全部序号；用 `MAX(id)` 不行，已处理的行被删除后最大值会回退。序号与进度行在同一事务写入。

导入开始前已分配序号的事务，可能在导入读过这一页之后才提交；它的变更若按原序号写入，会被更高的导入版本压住而丢失。relay 因此把序号不超过该索引导入版本的变更换发新序号再处理，新序号高于导入版本，写入的是业务库的最新状态。

每页写入成功后记录 `last_key` 与累计行数。中断或 `max_pages` 达到后返回 `completed = false`，下一次调用从断点继续同一个 `started_seq`；已完成的导入再次调用会从头开始新的导入。页内的 `Retryable` 在 `max_attempts` 内退避重试，超出与 `Failed` 进 dead letter；整批不可达用尽次数时返回错误，断点停在上一页。

导入只写扫描到的行，不删除引擎里业务表已没有的文档。需要清理时用重建。

## 重建

`SyncRelay::reindex::<M>(ReindexOptions)` 零停机重建：

1. 新物理索引名为 `{index}__{毫秒时间戳}`；已有进行中的重建时复用它，从断点继续。
2. 导入新物理索引，进度保持 `running`。relay 在进度为 `running` 期间对它双写，导入期间的新变更不会丢失。
3. 再分配一个序号 `horizon`，等待序号不超过它的 outbox 行全部处理完，本 relay 同时参与处理；超过 `catch_up_timeout` 仍会切换，未追平的变更由 relay 继续写入新索引。
4. 改指向的引擎先用 `IndexWriter::alias_target(index)` 读出别名当前指向，写入进度行的 `previous_index`（没有指向时写空串）；已有记录时沿用，不再读取。
5. `IndexWriter::swap_alias(index, physical)` 原子切换别名，进度改为 `done`，双写停止。
6. 默认删除旧物理索引，`keep_previous = true` 时保留。改指向的引擎以第 4 步的记录为旧索引，互换内容的引擎以 `swap_alias` 的返回值为旧索引；别名此后服务的名字（改指向时是 `physical`，互换时是别名本身）永远不删除。

`swap_alias` 返回 `Unsupported` 的引擎不能重建：进度改为 `failed`，删除新物理索引后返回错误。`DatabaseEngine` 的索引就是业务表，不需要重建。

各引擎的切换方式：

| 引擎 | 切换 | 首次重建时与别名同名的原索引 | 返回的旧索引 |
|---|---|---|---|
| `MemoryEngine` | 进程内别名表 | 切换时移除 | 原别名指向 |
| Elasticsearch、OpenSearch | 一次 `_aliases` 请求内 remove 与 add | 同一请求内 `remove_index` | 原别名指向 |
| ClickHouse | `EXCHANGE TABLES` 互换表名，需要 Atomic 数据库引擎 | 互换到新物理索引名下 | 新物理索引名，此时它持有旧数据 |
| Meilisearch | `/swap-indexes` 互换两个索引的内容；别名不存在时先建空索引 | 互换到新物理索引名下 | 新物理索引名，此时它持有旧数据 |
| Typesense | `PUT /aliases/{alias}` 原生别名 | 切换前删除 | 原别名指向 |

返回值等于别名本身时旧索引已被移除，不再删除。改指向的引擎在别名已指向 `physical` 时返回 `None`。切换生效而回包丢失、或切换后写 `done` 失败时，重试的 `swap_alias` 已看不到旧指向，所以旧索引名必须在首次切换前持久化；已有进度表缺少 `previous_index` 列时由 `migrate` 补上。互换内容的引擎要识别已完成的互换，否则重复调用会把旧数据换回别名：ClickHouse 建表时把表名写入表注释，注释随数据互换，别名表已带新物理索引的注释即说明互换已完成；Meilisearch 在 task 历史里查找同一对索引未失败的 `indexSwap`，找到时等待它结束，不再提交新的互换。

续传不再调用 `ensure_index`：索引在首次运行时已建好。ClickHouse 与 Meilisearch 在互换完成、进度改为 `done` 之前崩溃时，新物理索引名下已是旧数据，续传只把断点之后的少量行写进它，随后的切换识别为已完成，并删除这份旧数据。Meilisearch 超过 100 万条 task 后会自动清理最早的记录，识别依赖该互换仍在最近的 1000 条 `indexSwap` 记录中。

Typesense 首次重建时先删除与别名同名的 collection 再建别名，两步之间的检索返回索引不存在。

## dead letter

`Search::dead_letters(index, limit)` 列出放弃重试的变更与原因。修复原因后调用 `Search::replay_dead_letters(index)`：按新序号放回 outbox 并删除 dead letter，返回重新入队的 key 数。relay 会回读当前业务行，重放的是最新状态，不是失败时的快照。

## 观测

| 指标 | 类型 | 含义 |
|---|---|---|
| `kxed_search_sync_lag_seconds{index}` | gauge | 最旧未处理 outbox 行的年龄，每轮 relay 结束刷新，无积压为 0 |
| `kxed_search_sync_pending{index}` | gauge | 未处理 outbox 行数，含退避与租用中的行 |
| `kxed_search_sync_ops_total{index,outcome}` | counter | `outcome` 为 `applied`、`ignored`、`retryable`、`failed`、`unavailable`、`reissued` |
| `kxed_search_sync_batches_total` | counter | 提交给引擎的批次数 |
| `kxed_search_dead_letters_total{index}` | counter | 进入 dead letter 的 key 数 |
| `kxed_search_import_rows_total{index}` | counter | 导入扫描的业务行数 |

`Search::sync_status(index)` 返回积压行数、最旧积压年龄、dead letter 数与最近一次导入进度。

## 配置

| key | default | contract |
|---|---:|---|
| `search.sync.enabled` | `false` | 为 true 时 plugin 必须由 `SearchPlugin::with_sync(registry)` 构造，否则 start 失败 |
| `search.sync.batch_size` | `500` | `1..=5000`，每轮领取的 outbox 行数 |
| `search.sync.lease_ms` | `30000` | `1000..=3600000`，须大于 `poll_interval_ms` |
| `search.sync.poll_interval_ms` | `500` | `10..=60000`，空闲轮询间隔与退避起点 |
| `search.sync.max_backoff_ms` | `60000` | `poll_interval_ms..=3600000` |
| `search.sync.max_attempts` | `10` | `1..=1000` |
| `search.sync.import_page_size` | `500` | `1..=10000` |

租约应远大于一轮领取、回读与引擎写入的耗时；否则 relay 会频繁放弃提交，行在租约到期后被重复处理。

## 为什么不经过 kxed-task

outbox 行本身就是持久队列：租约提供互斥与崩溃接管，`attempts` 与 `lease_until` 提供重试与退避，dead letter 提供终止状态。再为每个 key 提交持久 Task 会让同一变更在 outbox 与 Task 表各存一份，并把按引擎 bulk API 合批的写入拆成逐 key 执行。因此本 crate 不依赖 `kxed-task`，也不要求应用注册 `TaskPlugin`。

## 测试

`cargo test --locked -p kxed-plugin-search --test sync` 在 SQLite 上运行全部场景：事务回滚、同 key 合并、删除、退避重试、dead letter 与重放、引擎不可达、批次切分、两个 relay 并发、租约过期接管、停止时交还租约、导入断点续传、导入与旧变更、重建期间写入与别名切换、积压指标与 plugin 托管。PostgreSQL、MySQL 与 TiDB 需要把 `KXED_TEST_SEARCH_DATABASE_URL` 指向隔离测试库，再运行 `cargo test --locked -p kxed-plugin-search --test sync -- --ignored`；每个场景会重建同步表与 `kxed_search_sync_items`。

`tests/reindex_engines.rs` 在 Elasticsearch、OpenSearch、ClickHouse、Meilisearch 与 Typesense 的真实服务上各跑一遍完整链路：outbox 投递、并发写入与隐藏行下的第一次重建、从别名状态出发的第二次重建，结束时索引与业务表逐行一致且没有 dead letter。环境变量与各引擎测试相同，见 README「测试」。

`--features elasticsearch --test sync_processes -- --ignored` 用真实进程验证租约接管：三个 relay 子进程共享业务库与 Elasticsearch，父进程持续提交变更，期间 SIGKILL 一个子进程、SIGSTOP 另一个超过三倍租约再恢复。排空后没有 dead letter，索引文档数等于可见行数，每个可见行按 (id, rev) 精确命中当前版本。需要同时设置 `KXED_TEST_SEARCH_DATABASE_URL` 与 `KXED_TEST_SEARCH_ELASTICSEARCH_URL`。网络分区下的行为未验证，记为 UNKNOWN。
