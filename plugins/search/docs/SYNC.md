# 搜索同步机制

`kxed_plugin_search::sync` 将 SeaORM 业务数据库的增删改异步同步到外部检索引擎（Elasticsearch、OpenSearch、ClickHouse、Meilisearch、Typesense）。整条链路采用「业务同事务写 Outbox + 后台租约 Relay 合批回读投递 + 别名切换零停机重建」，提供至少一次投递与基于单调序号的最终一致性。

```mermaid
flowchart TD
    subgraph tx["1. 业务事务同提交 Outbox"]
        write["修改业务表记录（持有行锁）"] --> outbox["调用 Search::record_change 写入 kxed_search_outbox（分配单调 seq）"]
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
        swap --> drop_old["自动清理旧物理索引（全程读写不中断）"]
    end
```

## 存储表与事务写入

### 三张同步状态表

开启 `search.sync.enabled = true` 后，`SearchPlugin` 启动期自动调用幂等的 `sync::migrate(&db)` 建表（表与索引齐全时只读目录不拿表锁；缺表时 PostgreSQL 在 5s `lock_timeout` + advisory lock 下串行建表）：

| 表名 | 核心字段 | 用途 |
|---|---|---|
| `kxed_search_outbox` | 自增 `id`（即单调版本号 `seq`）、`index_name`、`item_key`、`lease_owner`、`lease_until`、`attempts`、`last_error` | 待投递变更队列（TiDB 自动设 `AUTO_ID_CACHE=1` 保跨节点单调性） |
| `kxed_search_dead_letter` | `id`、`index_name`、`item_key`、`seq`、`reason`、`attempts`、`failed_at` | 超出最大重试次数或文档序列化失败的死信记录 |
| `kxed_search_import_progress` | `target_index`、`index_name`、`last_key`、`started_seq`、`rows_done`、`state`、`previous_index` | 全量导入与在线重建的断点及原别名指向 |

为什么独立建表而不复用 `kxed-task`：Outbox 记录需要按 `(index, key)` 合并去重并利用外部引擎的 Bulk API 成批写入（单批数千条），若逐条拆成独立持久 Task 会导致双份存储开销并丧失批量吞吐优势。

### 业务事务内写入规则

在业务修改事务中调用 `Search::record::<Entity>(&txn, &model)`（或 `record_change(&txn, index, key)`）：

- **先改业务行、后写 Outbox**：必须在更新或删除业务行之后再调用 `record_change`，借助业务行排他锁保证同一主键并发事务拿到的 Outbox 自增序号严格符合提交先后顺序。
- **只存主键、回读定终态**：Outbox 只记录单列主键字符串（`1..=255` 字节），不冗余存大段 JSON；Relay 投递时回读主表最新状态，行不存在或 `Searchable::document()` 返回 `None` 时自动向引擎发送删除指令。

## relay

注册 `SearchPlugin::with_sync(registry)` 且 `search.sync.enabled = true` 时，后台托管运行 `SyncRelay::run`（测试与 CLI 命令也可调用 `run_once` 或 `drain_for`）：

### 单轮 7 步流水线

1. **条件租约领取**：扫描最多 `batch_size` 条 `lease_until <= now` 且同主键无在途租约的记录，通过原子条件 `UPDATE` 写入持有者令牌与到期时间（不依赖 `SKIP LOCKED`，兼容 TiDB，取舍同 [notify 投递](../../notify/README.md#投递)）。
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

关键容错保障：

- **外部故障绝不误入死信**：外部引擎网络超时、过载（429/503）、认证配置错误（401/403）、索引被误删（关闭 ES 自动建索引时自动重调 `ensure_index` 恢复）以及滚动发布期间旧副本领到新版本才认识的索引名，一律走免罚退避（不增加 `attempts`），待故障排除或新副本接手后无损恢复。
- **本轮截止栅栏与在途保护**：单轮操作硬截止设为租约的 `3/4`；优雅停机（`stop_by`）或手动取消时自动交还尚未发出的租约并退回 `attempts`，但在无外部版本引擎（Meilisearch、Typesense）上已发出的在途批次保留租约至自然到期，防止并发旧写覆盖新写。
- **单行坏数据隔离**：`Searchable::document` 序列化报错甚至发生 panic 时，Relay 捕获异常并将该单条记录精准移入死信队列，后台同步协程绝不崩溃退出。

## 版本与乱序

Outbox 自增主键 `id` 即文档版本号：

- **原生支持外部版本的引擎（Elasticsearch、OpenSearch、ClickHouse、`MemoryEngine`）**：引擎直接拒绝版本号不高于当前已存版本的乱序写入（返回 `Ignored`），即使两个节点并发投递同一主键也绝不会让旧数据覆盖新数据。
- **无外部版本的引擎（Meilisearch、Typesense）**：通过「单进程串行提交 + 领取排除同键活跃租约 + 3/4 租约截止禁发 + 全量导入写后重读复核」将并发乱序窗口压缩到极窄范围；对极端网络停顿下零乱序有硬性要求的场景，请选用 Elasticsearch、OpenSearch 或 ClickHouse。

## 全量导入与零停机重建

- **断点续传全量导入（`Search::import::<M>`）**：记录起始栅栏 `started_seq` 后按主键分页扫描业务表写入索引，每页独立事务推进断点，中断后重调自动续传（在 Meilisearch/Typesense 上每页写完后自动重读比对，扫描期间并发修改的行自动补入 Outbox）。
- **零停机重建（`SyncRelay::reindex::<M>`）**：新建 `{index}__{timestamp}` 物理索引 -> 开启 Relay 双写并全量导入 -> 分配 `horizon` 追平积压 -> 调用 `swap_alias` 原子切换线上别名（ES/OS `_aliases`、ClickHouse `EXCHANGE TABLES`、Meilisearch `/swap-indexes`、Typesense `PUT /aliases`） -> 自动删除旧物理索引。全程线上检索与写入不中断；若新索引在导入期持续报错，Relay 自动将重建置为 `failed` 止损（也可手动调 `abandon_rebuild`）。

## 启动建索引

`SearchPlugin` 启动时对 `SyncRegistry` 登记的每个实体执行一次 `ensure_index`：

- **外部引擎暂不可达不阻断启动**：若启动时引擎返回 `Unavailable`（如容器尚在拉起），仅记录 `warn` 并正常通过 `/readyz`，待首次检索或写入该索引时单飞自动补建。
- **Schema 冲突立即拒启**：若线上已有索引的字段类型与代码声明冲突，启动直接失败报错，杜绝带病运行。

## 改字段类型

当需要修改 Elasticsearch 或 OpenSearch 已有字段的数据类型时，按以下四步平滑在线迁移：

1. **升级索引名并发布**：在代码中修改字段类型的同时将 `Searchable::INDEX` 改为新名字（如 `articles_v2`）并滚动发布，新进程启动自动创建新索引并开始同步新变更。
2. **首次全量导入**：调用 `Search::import::<M>(ImportOptions::default())` 导入存量数据。
3. **旧副本全部下线后补导一次**：待滚动发布旧进程全部退出后，再次执行 `Search::import::<M>` 覆盖过渡期写入。
4. **清理废弃队列与旧索引**：执行 `./app search outbox list` 确认旧索引显示未登记，再执行 `./app search outbox purge <旧索引名>` 清空残留队列，最后在引擎中删除旧物理索引。

## 死信重放与可观测指标

除了 CLI 命令 `search dead list` / `search dead retry` 外，代码中也可调用 `Search::dead_letters` 分页查询死信，或调用 `Search::replay_dead_letters` / `replay_dead_letters_by_id` 将死信按新序号放回 Outbox（重放时自动回读业务表最新数据）。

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
| `search.sync.enabled` | `false` | 是否启动托管 `SyncRelay`（开启时必须使用 `SearchPlugin::with_sync(registry)` 注册） |
| `search.sync.batch_size` | `500` | 单轮领取的 Outbox 最大行数，范围 `1..=5000` |
| `search.sync.lease_duration` | `30s` | 单轮领取租约时长，范围 `1s..=1h`（必须大于 `poll_interval`，且它的 3/4 必须大于所选引擎单次写入总超时） |
| `search.sync.poll_interval` | `500ms` | 空闲轮询间隔与失败退避起点，范围 `10ms..=1m` |
| `search.sync.max_backoff` | `1m` | 指数退避上限，范围 `poll_interval..=1h` |
| `search.sync.max_attempts` | `10` | 单条变更转入死信前的最大计次重试数，范围 `1..=1000` |
| `search.sync.import_page_size` | `500` | 全量导入每页扫描行数，范围 `1..=10000` |
