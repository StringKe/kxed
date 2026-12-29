# 同步业务表与搜索索引

[官方插件](README.md) · [文章检索示例](../../../examples/search/README.md)

外部索引允许短暂延迟时，用 `Search::record_change` 在业务事务内记录变更。后台工作进程合并同一主键的变更并投递。投递可能重复，各引擎处理旧版本的方式见[版本与乱序](#版本与乱序)。

```mermaid
flowchart TD
    subgraph tx["1. 业务事务同提交 Outbox"]
        write["修改业务表记录（持有行锁）"] --> outbox["调用 Search::record_change 写入 kxed_search_outbox，分配版本号"]
        outbox --> commit["同一数据库事务原子提交"]
    end
    subgraph relay_flow["2. SyncRelay 租约合批投递"]
        commit --> claim["条件 UPDATE 抢占租约并按 (index, key) 合并取最大 seq"]
        claim --> hydrate["批量回读当前业务行（已删或不可见自动转为删除操作）"]
        hydrate --> batch["带版本号 seq 调用 upsert_batch 写入主索引"]
        batch -->|"重建处于 running / switching"| dual["同一批次双写新物理索引"]
    end
    subgraph rebuild["3. 零停机别名切换重建（reindex）"]
        prep["创建新物理索引 index__ts 并全量分页导入（记录 started_seq 栅栏）"] --> dual
        dual --> catchup["分配 horizon 等待此前积压追平"]
        catchup --> swap["调用 IndexWriter::swap_alias 原子切换别名并标记 done"]
        swap --> drop_old["按 keep_previous 决定是否保留被切换的索引"]
    end
```

## 存储表与事务写入

### 三张同步状态表

在 [SearchPlugin](SEARCH.md#异步-outbox-同步与运维命令) 上调用 `with_sync(registry)` 注册实体，并开启 `search.sync.enabled = true`。缺少注册表时启动预检失败。插件启动时调用所选存储的 `migrate()`，默认 SQL 实现管理以下三张表。

| 表名 | 核心字段 | 用途 |
|---|---|---|
| `kxed_search_outbox` | `id`、`index_name`、`item_key`、`lease_owner`、`lease_until`、`attempts`、`last_error` | 待投递的业务主键，`id` 作为文档版本号 `seq` |
| `kxed_search_dead_letter` | `id`、`index_name`、`item_key`、`seq`、`reason`、`attempts`、`failed_at` | 超出最大重试次数或文档序列化失败的死信记录 |
| `kxed_search_import_progress` | `target_index`、`index_name`、`last_key`、`started_seq`、`rows_done`、`state`、`previous_index` | 全量导入与在线重建的断点及原别名指向 |

同一索引同一主键的多次变更可以合并。投递端再把多个主键合成一批，减少发往外部引擎的请求。

**换存储或改表名。** `with_sync_store` 把自定义 `SearchSyncStore` 交给插件，`with_table_prefix` 和 `with_sync_tables` 调整默认 SQL 存储的表名。插件提供的 `Search` 句柄和 `SyncRelay` 使用同一个存储，[`record`、`record_change` 和 `record_changes`](../src/search/sync/handle.rs) 写入它的 SQL 表。自定义存储没有 SQL 表时，这三个方法返回 `SearchError::Unsupported`，业务事务改用该存储的 `record_changes_in_tx`。

自己组装投递器时要注意，`SyncRelay::new` 固定使用默认表名。用了自定义存储或表名时改用 `SyncRelay::with_store`，传入写入端使用的同一个存储。

### 业务事务内写入规则

1. 先在事务中更新或删除业务行。使用 SQL 存储时，随后调用 `Search::record::<Entity>(&txn, &model)`，或直接传入索引和主键调用 `record_change(&txn, index, key)`。批量登记用 `record_changes`。
2. 写入失败时回滚业务事务。业务修改和变更记录一起提交后，投递器才能看见新状态。
3. Outbox 只记录 1 到 255 字节的单列主键字符串。投递器回读业务表，行不存在或 `Searchable::document()` 返回 `None` 时向引擎发送删除指令。

[SQL 入队实现](../src/search/sync/outbox.rs)调用 `next_id_i64()` 生成雪花 ID，[建表语句](../src/search/sync/schema.rs)使用普通主键。不要依赖数据库自增序列推算跨节点的事务提交顺序。

## relay

注册 `SearchPlugin::new().with_sync(registry)` 且 `search.sync.enabled = true` 时，在 `worker` / `all` 角色下托管运行 `SyncRelay::run` 并接入 `BackgroundDrain` 排空（注册 `RedisPlugin` 且启用 `redis` 特性时自动接入 [Outbox 唤醒通道](OUTBOX.md#运行唤醒和停机)实现跨进程实时唤醒；测试与 CLI 命令也可调用 `run_once` 或 `drain_for`）：

### 单轮 7 步流水线

1. **条件租约领取**：扫描最多 `batch_size` 条 `lease_until <= now` 且同主键无在途租约的记录，通过原子条件 `UPDATE` 写入持有者令牌与到期时间（不依赖 `SKIP LOCKED`，兼容 TiDB，取舍同 [notify 投递](NOTIFY.md#投递)）。
2. **读取重建栅栏**：读取各索引当前的导入栅栏 `started_seq` 与活跃重建目标。
3. **同键合并**：同一轮内对同一 `(index, key)` 的多次变更只保留最大 `seq` 合并为一次操作。
4. **旧序号换发**：若 `seq <= started_seq`，说明该变更可能早于全量导入快照，自动重插新序号并删旧行延后处理。
5. **按需建表与批量回读**：首次处理某索引时确保索引存在，随后回业务库批量查询最新数据行。
6. **按引擎上限切批写入**：按 `max_batch_docs` 与 `max_batch_bytes` 切块调用 `upsert_batch`；若当前索引正处于在线重建，同一批次同步双写新物理索引。
7. **条件结算与节流统计**：仅删除仍归本令牌持有的已完成行，并每至多 5 秒刷新一次队列积压指标。

### 状态机与故障隔离

```mermaid
flowchart TD
    pending["待处理 (pending)"] -->|"原子条件 UPDATE 领取"| leased["持有租约 (leased)"]
    leased -->|"Applied 或 Ignored"| deleted["完成并删除 Outbox 行"]
    leased -->|"引擎 Unavailable / 凭据 401·403 / 索引未登记 / 数据库临时故障"| free_backoff["免罚退避（不扣 attempts）"]
    leased -->|"单条 Retryable 且未达 max_attempts"| retry_backoff["计次指数退避"]
    leased -->|"Retryable 耗尽次数 / Failed / 序列化失败或 panic"| dead["移入死信表 (dead letter)"]
    leased -->|"进程停机宽限结束或本轮数据库抖动"| release["主动交还租约（退回本次 attempts）"]
    free_backoff -->|"退避到期"| pending
    retry_backoff -->|"退避到期"| pending
    release --> pending
    dead -->|"search dead retry 重新入队"| pending
```

| 异常 | Relay 的处理 |
| --- | --- |
| 引擎超时、过载、认证失败或旧副本不认识新索引 | 退避重试，不增加 `attempts`。认证失败时先修正配置 |
| Elasticsearch 索引被误删且未开启自动建索引 | 重新调用 `ensure_index` |
| 停机或取消 | 交还未发送的租约并退回 `attempts`。Meilisearch 和 Typesense 已发出的批次保留租约至到期 |
| `Searchable::document` 序列化失败或 panic | 只将出错记录移入死信队列，继续处理其他记录 |

## 版本与乱序

投递器以 Outbox 的 `id` 作为文档版本号，每轮投递的截止时间为租约时长的 3/4。

| 引擎 | 同一主键的多个版本如何处理 |
| --- | --- |
| Elasticsearch、OpenSearch、`MemoryEngine` | 只接受更高版本，重复和旧版本返回 `Ignored` |
| ClickHouse | 写前检查最高版本。并发写入时由 `ReplacingMergeTree` 按 `_version` 去重，查询用 `FINAL` |
| Meilisearch、Typesense | 单实例串行提交，跳过同键有效租约。长时间网络停顿仍可能导致旧值覆盖新值 |

## 全量导入与零停机重建

`Search::import::<M>` 记录起始序号 `started_seq`，按业务主键分页写入，每页提交一次断点。中断后再次调用即可续传。Meilisearch 和 Typesense 每页写完后重读数据，将并发修改的行补入 Outbox。

`SyncRelay::reindex::<M>` 按下列顺序重建索引。

1. 新建 `{index}__{timestamp}`，向新旧索引双写，同时全量导入。
2. 分配 `horizon`，等待此前的积压记录处理完毕。默认等待 60 秒，可调 `ReindexOptions::catch_up_timeout`。**等待超时仍会切换**，剩余变更随后由投递器继续写入。
3. 调用 `swap_alias` 切换线上索引，检查 `ReindexReport` 的 `failed`、`caught_up` 和 `previous`。要保留旧索引供回退时，提前设 `keep_previous = true`。默认尝试清理已替换且不再使用的物理索引。

中断后进度仍是 `running` 或 `switching` 时，重新调用 `reindex` 续传。新索引持续报错时检查是否已标记 `failed`。手动调用 `abandon_rebuild` 会停止双写，并可能清理未切换的物理索引。先检查[重建实现](../src/search/sync/reindex.rs)和当前别名指向。

## 启动建索引

`SearchPlugin` 启动时对 `SyncRegistry` 登记的每个实体执行一次 `ensure_index`：

- **外部引擎暂不可达不阻断启动**：若启动时引擎返回 `Unavailable`（如容器尚在拉起），仅记录 `warn` 并正常通过 `/readyz`，首次检索或写入该索引时自动补建，并发请求共用同一次建索引。
- **Schema 冲突立即拒启**：若线上已有索引的字段类型与代码声明冲突，启动直接失败报错。

## 改字段类型

当需要修改 Elasticsearch 或 OpenSearch 已有字段的数据类型时，按以下四步在线迁移：

1. **升级索引名并发布**：在代码中修改字段类型的同时将 `Searchable::INDEX` 改为新名字（如 `articles_v2`）并滚动发布，新进程启动自动创建新索引并开始同步新变更。
2. **首次全量导入**：调用 `Search::import::<M>(ImportOptions::default())` 导入存量数据。
3. **旧副本全部下线后补导一次**：待滚动发布旧进程全部退出后，再次执行 `Search::import::<M>` 覆盖过渡期写入。
4. **清理废弃队列与旧索引**：执行 `./app search outbox list` 确认旧索引显示未登记，再执行 `./app search outbox purge <旧索引名>` 清空残留队列，最后在引擎中删除旧物理索引。

## 死信重放与可观测指标

用 `search dead list <index>` 确认失败范围。修好映射或数据后，用 `search dead retry <index> <id>...` 重新入队。变更命令 `search dead retry`、`search relay run` 和 `search outbox purge` 支持 `--dry-run` 只读预览，见[命令测试](../src/search/commands/dry_run.rs)。

调用 `Search::dead_letters` 时，用上一页末条 ID 作为下一页的 `after`。`replay_dead_letters` 会以新序号重新入队，投递时读取当前业务行。逐页检查返回的 `error` 和 `next`，中途失败前已经入队的记录仍然有效。只重放指定记录时用 `replay_dead_letters_by_id`，不存在或属于其他索引的 ID 会被跳过。

同步运行期导出以下 Prometheus 指标（配套 `KxedSearchSyncLagHigh`、`KxedSearchSyncRelayStalled` 等预置告警）：

| 指标 | 类型 | 含义 |
|---|---|---|
| `kxed_search_sync_lag_seconds{index}` | gauge | 最旧未处理 Outbox 记录的等待秒数（无积压为 0，每 5s 刷新） |
| `kxed_search_sync_pending_rows{index}` | gauge | 当前待处理 Outbox 总行数 |
| `kxed_search_sync_operations_total{index,outcome}` | counter | 按结局统计的操作数（`applied`/`ignored`/`retryable`/`failed`/`unavailable`/`reissued`/`abandoned`） |
| `kxed_search_sync_batches_total` | counter | 向外部引擎提交的批量请求数 |
| `kxed_search_sync_relay_round_failure_total` | counter | Relay 轮次异常失败计数 |
| `kxed_search_sync_relay_last_success_timestamp_seconds` | gauge | 最近一次成功完成同步轮次的 Unix 秒级时间戳 |
| `kxed_search_sync_status_failure_total` | counter | 积压统计查询失败或超时次数 |
| `kxed_search_sync_status_last_success_timestamp_seconds` | gauge | 最近一次成功刷新积压指标的 Unix 秒级时间戳 |
| `kxed_search_sync_rebuild_abandon_total{index}` | counter | 因目标索引写入报错而自动放弃的重建次数 |
| `kxed_search_dead_letters_total{index}` | counter | 累计转入死信队列的记录数 |
| `kxed_search_import_rows_total{index}` | counter | 全量导入累计已提交扫描的业务行数 |

## 配置

| key | default | contract |
|---|---:|---|
| `search.sync.enabled` | `false` | 是否启动托管 `SyncRelay`（开启时必须使用 `SearchPlugin::new().with_sync(registry)` 注册） |
| `search.sync.batch_size` | `500` | 单轮领取的 Outbox 最大行数，范围 `1..=5000` |
| `search.sync.lease_duration` | `30s` | 单轮领取租约时长，范围 `1s..=1h`（必须大于 `poll_interval`，且它的 3/4 必须大于所选引擎单次写入总超时） |
| `search.sync.poll_interval` | `500ms` | 空闲轮询间隔与失败退避起点，范围 `10ms..=1m` |
| `search.sync.max_backoff` | `1m` | 指数退避上限，范围 `poll_interval..=1h` |
| `search.sync.max_attempts` | `10` | 单条变更转入死信前的最大计次重试数，范围 `1..=1000` |
| `search.sync.import_page_size` | `500` | 全量导入每页扫描行数，范围 `1..=10000` |
