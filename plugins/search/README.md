# kxed-plugin-search

`kxed-plugin-search` 是 SeaORM 业务数据的检索与分析层。检索由引擎返回有序 key，再按主键回业务表取行；分析直接返回聚合结果行。引擎按能力 trait 实现，业务代码只依赖 `Search` 句柄，换引擎只改配置。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-seaorm = { git = "https://github.com/StringKe/kxed.git", features = ["postgres"] }
kxed-plugin-search = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用在 `SeaOrmPlugin` 之后注册 `SearchPlugin`，也可以启用 `kxed` 的 `search` feature 后使用 `kxed::plugins::search`。plugin start 发布 `Search` state，handler 从 `AppState` 取得 `Arc<Search>`。

## 能力

| 能力 | trait | 入口 | 约束 |
|---|---|---|---|
| 检索 | `SearchEngine` | `Search::keys`、`Search::search` | 返回有序 key；`search` 回表时叠加 `Searchable::visible()` 与 scope 条件 |
| 分析 | `AnalyticsEngine` | `Search::analyze`、`Search::raw` | 分组、指标、UTC 时间分桶、having、排序与截断；`raw` 只在 `capabilities().raw_sql` 为 true 时开放 |
| 写入同步 | `IndexWriter` | `Search::prepare`、`Search::sync`、`Search::remove`、`Search::flush`、`upsert_batch` | 调用方给出单调 `version`，不高于已存版本的写入返回 `OperationOutcome::Ignored` |

写入 API 由 trait bound 限定：只实现 `SearchEngine` 或 `AnalyticsEngine` 的只读引擎没有 `sync`，调用在编译期失败。`EngineCapabilities` 声明相关度、全文、外部版本、原生 SQL 与单批文档数和字节数上限，同步方据此切分批次或提示降级。

## 引擎

| 引擎 | 检索 | 分析 | 原生只读 SQL | 写入同步 |
|---|---|---|---|---|
| `MemoryEngine` | 分词匹配全部词，按出现次数排相关度；中文按单字切分 | 进程内聚合 | 不开放 | 版本化写入，删除保留墓碑 |
| `DatabaseEngine` + PostgreSQL | `to_tsvector` 与 `plainto_tsquery`，`ts_rank` 排相关度 | `GROUP BY` | 只读事务 | no-op，索引就是业务表 |
| `DatabaseEngine` + MySQL | `MATCH ... AGAINST` 自然语言模式 | `GROUP BY` | 只读事务 | 同上 |
| `DatabaseEngine` + TiDB | 可搜索列都有全文索引时用 `fts_match_word` 并排相关度，否则 `LIKE` 子串匹配，不区分大小写，无相关度 | `GROUP BY` | 语句白名单 | 同上 |
| `DatabaseEngine` + SQLite | `LIKE` 子串匹配，不区分大小写，无相关度 | `GROUP BY` | 语句白名单 | 同上 |
| `ElasticsearchEngine`、`OpenSearchEngine` | 全文进 `must` 参与打分，scope 与过滤进 `filter`；analyzer 可配置 | `composite` 分组（`terms`、`date_histogram`）与指标聚合，`cardinality` 计数为近似值 | ES `_sql`、OpenSearch SQL plugin，先过词法只读检查 | 外部版本，旧版本返回 `Ignored`；`_aliases` 原子切换 |
| `ClickHouseEngine` | `lowerUTF8(col) LIKE` 配 n-gram 跳数索引，无相关度 | `GROUP BY` | `readonly=1` 会话，先过词法只读检查 | `_version` 版本化写入与删除墓碑；`EXCHANGE TABLES` 切换 |
| `MeilisearchEngine` | Meilisearch 相关度与分词，中文可按词匹配 | 单字段分组 `Count` | 不开放 | 无外部版本；`/swap-indexes` 切换 |
| `TypesenseEngine` | Typesense 相关度；中文需要 `locale = "zh"` | 单字段分组 `Count`，或不分组的 `Count`、`Sum`、`Avg`、`Min`、`Max` | 不开放 | 无外部版本；原生别名切换 |
| `LakeEngine`（只读） | `text_match = "inverted_index"` 用 `MATCH` 并按 `SCORE()` 排相关度，`substring` 为子串匹配 | `GROUP BY` | 词法只读检查，连接应使用只读角色 | 无，数据由用户自己的管道导入 |

MySQL 的 `MATCH` 列清单必须与一个 FULLTEXT 索引的列完全一致，中文内容需要该索引使用 `WITH PARSER ngram`。PostgreSQL 的文本搜索配置名由 `search.postgres_text_search_config` 设置。TiDB 的全文索引只在部分云部署可用，引擎按索引探测并缓存结果，`capabilities()` 如实声明是否有相关度。探测语句被拒绝时按不支持缓存，10 分钟后重新探测；探测遇到连接类或暂时性错误（分类同「错误」一节）时这次检索返回 `SearchError::Unavailable`，不写缓存。

外部引擎各自由 crate feature 选入：`elasticsearch`、`opensearch`、`clickhouse`、`meilisearch`、`typesense`、`lake`；facade 对应 `search-elasticsearch`、`search-opensearch`、`search-clickhouse`、`search-meilisearch`、`search-typesense`、`search-lake`。`search.engine` 只接受已编译的引擎名，其余值启动失败。

没有外部版本的引擎（Meilisearch、Typesense）在并发 relay 下可能短暂写入旧值，乱序窗口与缓解方式见 SYNC.md「版本与乱序」。

### Elasticsearch 与 OpenSearch

两者共用一套 REST 实现，只有原生 SQL 的端点与回包不同。支持 Elasticsearch 8.x、9.x 与 OpenSearch 2.x、3.x。物理索引名为 `index_prefix + index`。`standard` analyzer 把中文按单字切分；`ik_smart`、`ik_max_word` 需要集群安装 IK 插件，`smartcn` 需要 analysis-smartcn 插件。索引不存在返回 `InvalidRequest`，不以空结果掩盖漏建索引。检索与聚合请求带 `allow_partial_search_results=false`（两者默认都是 `true`），有分片失败时集群返回错误、按 `Unavailable` 处理；回包仍是 200 而 `_shards.failed` 大于 0 时同样返回 `Unavailable`，缺分片的总数、hits 与分组不当作完整结果。

集群设置 `action.auto_create_index` 默认为 `true`：物理索引在 `ensure_index` 之后被外部删除时，bulk 写入会让集群按动态 mapping 自动建出与 schema 不符的索引，写入照常成功。部署时建议把本应用的 `index_prefix` 排除在自动建索引之外，例如前缀为 `kxed_` 时 `PUT _cluster/settings {"persistent": {"action.auto_create_index": "-kxed_*,+*"}}`（按顺序匹配，列表里没有匹配的名字不允许自动建）；`index_prefix` 为空时只能整体设为 `false`。排除后这类写入回 `index_not_found_exception`，整批按 `Unavailable` 退避，relay 下一轮重新 `ensure_index`。显式建索引（`ensure_index`、重建目标）不受这项设置影响。

### ClickHouse

表是 `ReplacingMergeTree(_version, _deleted)`，不分区，只按 `_key` 排序；读取一律带 `FINAL`，取每个 key 的最高版本并跳过墓碑。租户列不进排序键，租户变更不会在旧租户下留下副本。取舍如下：

- `FINAL` 保证读到最新版本，代价是查询时合并；读取正确性不依赖后台合并。
- 文本检索按 `lowerUTF8(col) LIKE` 匹配，n-gram 跳数索引按 3 字节切分以覆盖一个 CJK 字符；短于 3 字节的词不能用索引，退回扫描。没有相关度。
- 排序、过滤与聚合字段必须用 `IndexSchema::types` 声明类型；只作检索的字段未声明时按文本处理。
- 已有表补齐缺失列，类型不符时拒绝；新列与新索引只作用于之后写入的数据。
- 数据库必须是 Atomic 引擎，重建依赖 `EXCHANGE TABLES`。
- `async_insert = true` 时写入走服务端异步插入并等待落盘确认，适合大量小批次。
- 每个请求带 `max_execution_time`（`timeout` 向上取整到秒），客户端超时后服务端不再继续执行；查询另带 `cancel_http_readonly_queries_on_client_close=1`，引擎生成的查询以 `readonly=2`、原生 SQL 以 `readonly=1` 执行，断开连接即取消。
- 写入前的版本预查每 1000 个 key 一条查询，key 列表与 In 过滤的取值按值类型装进 `Array` 查询参数，多个参数之间用 `OR` 连接：HTTP 接口每个请求最多解析 1000 个 URL 参数，逐值绑定会在 key 或取值较多时被服务端拒绝；单个参数值按 URL 编码后的长度受 `http_max_field_value_size`（默认 128 KiB）限制，长 key 与非 ASCII key 编码后膨胀，所以每个数组参数编码后不超过 64 KiB，超出时拆成下一个参数。
- 引擎生成的查询另带 `max_result_bytes`（与客户端成功回包上限同为 64 MiB，见「错误」），超出时服务端以 `396` 中止，按 `Engine` 返回。它计的是服务端内存中的结果块字节而不是 JSON 输出字节，客户端上限仍然生效。原生 SQL 不带它：`result_overflow_mode = break` 对字节上限同样生效，会静默截断结果而不置 `truncated`，原生 SQL 只受客户端上限约束。
- 写入是一条 INSERT，没有逐条结果；过载、超时与副本不可用这类可重试异常码整批返回 `Unavailable`。

### Meilisearch 与 Typesense

Meilisearch 用分页模式取精确总数，`ensure_index` 把 `pagination.maxTotalHits` 设为 `MAX_WINDOW`；过滤与聚合字段都登记为 filterable。数值主键保持原类型。

Typesense 的 `auto` 字段不能排序，排序与聚合字段必须用 `IndexSchema::types` 声明类型；可搜索字段按字符串建并带 `locale`。保留字段 `id` 不能排序。Meilisearch 与 Typesense 的分组计数一次取回至多 `MAX_ANALYTICS_ROWS + 1` 个取值（Meilisearch 由 `ensure_index` 把 `maxValuesPerFacet` 设为这个值，Typesense 按请求的 `max_facet_values`），在本地按查询排序后截断，结果集合与数据库引擎一致；取值更多时 `truncated` 为 true，且这时的结果只覆盖引擎返回的那部分取值。

### TiDB Cloud Lake

已实现，真实服务验证 UNKNOWN：本地只在 stub 上测过协议与解码，见 [已知问题](../../docs/KNOWN-ISSUES.md#search-lake)。

业务数据留在 TiDB，由用户自己的管道导入 Lake。`search.lake.url` 非空时 plugin 在主引擎之外另发布只读的 `Search<LakeEngine>`，它没有写入 API。连接串是控制台复制的 `lake://user:password@host:443/database?warehouse=name`，另支持 `role`、`tenant`、`access_token`（Bearer）与 `sslmode=disable`。`query_timeout` 覆盖提交与全部翻页的总时长，同时作为服务端执行上限。`inverted_index` 要求可搜索列建有倒排索引（`CREATE INVERTED INDEX`）。

`MemoryEngine` 只用于单进程开发与测试：N>1 时 plugin start 失败，运行中加入集群时记录一条告警。确实需要每个进程各有一份索引时在 `fabric.allow_process_local` 里列出 `search`（`KXED__FABRIC__ALLOW_PROCESS_LOCAL=search`），start 不再失败，也不写告警。

## 接入

实体实现 `Searchable`：`schema()` 声明可搜索、可过滤、可排序与可聚合字段，字段名同时是文档 JSON 的键与业务表列名；审计实体用 `IndexSchema::audited` 并让 `visible()` 返回 `audit::find_visible::<Self>()`，软删除行不会回表。`document()` 返回 `None` 时 `sync` 执行删除。

每个请求都要给出 `Scope`：`Scope::tenant(field, value)` 或 `Scope::filters(...)` 表达租户与可见性边界，只有本身不分租户的数据源才使用 `Scope::global()`。

`Scope::tenant` 收任意值，框架不核对来源：租户值必须取自可信身份，例如 handler 参数 `CurrentTenant` 的 `as_str()`，不取路径、查询串或请求体。`Scope::tenant("tenant_id", tenant.as_str())` 是正确写法；`Scope::tenant("tenant_id", query.tenant)` 让任何登录用户改查询参数就能检索其他租户的文档。原则见 [SECURITY.md](../../SECURITY.md#对象级授权与租户作用域)。

空 scope、未声明的字段、`limit` 超过 `search.max_limit`、`offset + limit` 超过 `MAX_WINDOW` 都返回 `SearchError::InvalidRequest`。

回表按引擎给出的 key 顺序重排。引擎返回、但业务表里已不存在、不可见或不在 scope 内的 key 计入 `SearchPage::stale`，同时累加到 `kxed_search_stale_keys_total{index}`；持续增长说明同步落后或丢失删除。

## 原生只读 SQL

`RawQuery` 的租户条件完全由调用方写进 SQL，框架不追加 scope。占位符用目标方言写法（PostgreSQL `$1`，其他 `?`），参数一律绑定。

- PostgreSQL 与 MySQL 在只读事务中执行，数据库拒绝任何写入。语句执行时被只读事务拒绝（SQLSTATE `25006`，例如调用了写库的函数）返回 `SearchError::InvalidRequest`；开启事务阶段的同一错误码仍按连接类错误返回 `Unavailable`。
- TiDB 拒绝 `READ ONLY` 事务，TiDB 与 SQLite 改用语句检查：只接受一条以 `SELECT` 或 `WITH` 开头的语句，拒绝写入关键字、锁定子句、文件导出、休眠与 advisory lock 函数、可执行注释以及引号内的反斜杠。检查是词法级的，不能识别有副作用的用户自定义函数；分析连接应使用只读账户。

框架只取回 `limit + 1` 行判断 `truncated`。各后端提前结束的方式如下。

| 后端 | 取到 `limit + 1` 行后的行为 |
| --- | --- |
| PostgreSQL | 把语句包进只读事务里的 `DECLARE ... NO SCROLL CURSOR`，`FETCH` `limit + 1` 行后回滚，服务端不再产出其余行 |
| MySQL | 流式读取到第 `limit + 1` 行即返回；结果截断时不回滚，直接丢弃事务。连接由连接池的归还检查在 `search.analytics.acquire_timeout`（复用业务池时是 `database.release_ping_timeout`）内读完剩余结果并回滚，超时即硬关闭；这段时间仍占一个池名额，服务端在连接关闭后停止发送 |
| TiDB、SQLite | 不在事务里执行，读到第 `limit + 1` 行即丢弃结果流，连接同样在后台经归还检查回池 |
| ClickHouse | 以 `max_result_rows = limit + 1` 与 `result_overflow_mode = break` 让服务端提前结束 |
| Elasticsearch、Lake | 按同样行数分页取回 |
| OpenSearch | 先不带 `fetch_size` 查询，因为聚合查询带上它会退回旧引擎、只回 200 组；回包带 cursor 时改用 `fetch_size` 重查并翻页 |

调用方因此不等剩余结果。自建连接池时要装 `kxed_plugin_seaorm::bound_release`，否则 MySQL 与 TiDB 的归还检查没有期限。

OpenSearch 无 LIMIT 的查询能翻过集群 `plugins.query.size_limit`，带 LIMIT 的查询与聚合查询仍止于 `min(size_limit, plugins.query.buckets)`。这两个上限从 `GET _cluster/settings?include_defaults=true` 读取，行数恰好等于上限时置 `truncated`（恰好等于上限的完整结果同样报告为截断）。账号没有读集群设置的权限时 `raw` 返回 `SearchError::Engine`，不猜测结果是否完整。

Elasticsearch 与 OpenSearch 的 cursor 翻页每页 `min(1000, limit + 1)` 行，含首页至多 `limit / 1000 + 2` 页。越过页数，或某页没有行且 cursor 没有推进时，关闭 cursor 并返回 `SearchError::Engine`，不无限翻页。

进程内存因此不随结果集增长，但数据库仍可能为排序或聚合扫描全部数据，限制扫描量要在 SQL 里写 `LIMIT`。

## 同步

`kxed_plugin_search::sync` 把业务库变更同步到实现 `IndexWriter` 的引擎。业务事务内用 `Search::record_change` 写 outbox；`SyncRelay` 以租约领取变更，按 key 合并，回读业务行后批量写入，版本号即 outbox 序号。`Search::import` 按主键分页全量导入并可断点续传；`SyncRelay::reindex` 导入新物理索引后原子切换别名。投递至少一次，最终一致。`SearchPlugin::with_sync(registry)` 配合 `search.sync.enabled = true` 由 plugin 托管 relay。不论是否开启同步，registry 登记的实体都在 `SearchPlugin` 启动时各调用一次 `ensure_index`（与 `Search::prepare` 相同），应用不必为建索引另写 Plugin；引擎不可达与 mapping 冲突时的行为见 [SYNC.md 的启动建索引](SYNC.md#启动建索引)，改字段类型的升级步骤见 [SYNC.md](SYNC.md#改字段类型)。机制、状态机、保证、指标与配置见 [SYNC.md](SYNC.md)。

注册 `SearchPlugin` 后应用 binary 带六条运维命令，没有 `with_sync(..)` 时执行它们报 `SearchPlugin::with_sync(..) is not registered` 并以 1 退出（422，`--json` 的 code 是 `search_sync_not_registered`）：

- `search status [<index>]` 看积压、死信数与最近一次导入。
- `search dead list <index>` 按 id 分页列出死信（`--limit` 缺省 64、最大 256，还有下一页时结果带 `next`，用 `--after <next>` 接着读）。
- `search dead retry <index> <id>...` 或 `search dead retry <index> --all` 把死信放回 outbox（结果是 `{index, retried, next}`，不存在的 id 跳过）。
- `search relay run` 手动推进一轮。
- `search outbox list` 列出 outbox 与死信表里出现过的每个索引名及本 binary 是否登记。
- `search outbox purge <index>` 删除未登记索引名下的 outbox 行与死信（破坏性命令，结果是 `{index, outbox, dead_letters}`，登记中的索引被拒绝，用法见 [SYNC.md 的改字段类型](SYNC.md#改字段类型)）。

`--all` 一次运行至多重放 10000 条，只处理开始时已有的死信；后面还有时结果的 `next` 非空，用 `--all --after <next>` 续接，被存储错误打断时先输出已重放的条数，再按那个错误退出。命令进程不运行托管 relay，outbox 由服务进程消费；`search relay run` 与服务进程按租约分工，不会重复写入。outbox 在 `SeaOrmPlugin` 的库里，`database.url` 是 SQLite 内存库时这些命令以 69 拒绝并报 `the database is process-local`，不把命令进程自己的空 outbox 报成没有积压。

## Config

| key | default | contract |
|---|---:|---|
| `search.engine` | `database` | `database`、`memory`，或已编译的 `elasticsearch`、`opensearch`、`clickhouse`、`meilisearch`、`typesense` |
| `search.default_limit` | `20` | `1..=max_limit` |
| `search.max_limit` | `1000` | `1..=1000` |
| `search.postgres_text_search_config` | `simple` | 1 到 63 字节的 `[a-z0-9_.]` |
| `search.analytics.url` | `""` | 为空时分析复用 SeaORM 连接；设置后指向只读副本或分析库，scheme 为 postgres、postgresql、mysql 或 sqlite，只能与 `engine = database` 同用 |
| `search.analytics.max_rows` | `10000` | `1..=100000`，分析与原生 SQL 的行数上限 |
| `search.analytics.max_connections` | `5` | `1..=256` |
| `search.analytics.acquire_timeout` | `5s` | `1ms`..=`5m`；同时是分析连接归还检查的期限，被撤销的慢查询让归还检查超时时连接被硬关闭，池名额立即让出；shutdown 关闭分析连接池的等待上限不短于这个期限（受剩余退出窗口限制），见 kxed-plugin-seaorm README「State 与 lifecycle」 |
| `search.analytics.statement_timeout` | `30s` | `1ms`..=`5m`；PostgreSQL 分析连接的服务端 `statement_timeout`，MySQL 与 TiDB 分析连接建立时设置的会话变量 `max_execution_time`（MySQL 只约束只读 `SELECT`），SQLite 没有服务端期限 |
| `search.sync.*` | `enabled = false` | 见 SYNC.md「配置」 |
| `search.elasticsearch.url`、`search.opensearch.url` | `""` | 该引擎被选中时必填，http 或 https，至多 8192 字节 |
| `.user`、`.password`、`.api_key` | `""` | `api_key` 为 Elasticsearch API key 的 base64 值，设置后优先于 user 与 password；没有 `api_key` 时 `password` 非空要求 `user` 非空或 URL 带 `user:password`，否则启动失败；URL 里的用户名与密码按百分号编码书写（`@` 写 `%40`、`:` 写 `%3A`），发送 Basic 认证前解码 |
| `.index_prefix` | `""` | 至多 64 字节的 `[a-z0-9_.-]`，不以 `-`、`_`、`+`、`.` 开头 |
| `.analyzer`、`.search_analyzer` | `standard`、`""` | `search_analyzer` 为空时检索用 `analyzer` |
| `.refresh` | `none` | `none`、`wait_for` 或 `immediate` |
| `.timeout` | `10s` | `1ms`..=`5m` |
| `.max_batch_docs`、`.max_batch_bytes` | `1000`、`10485760` | `1..=100000`、`1024..=268435456` |
| `search.clickhouse.url` | `""` | 被选中时必填，http 或 https |
| `search.clickhouse.user`、`.password` | `""` | 与 URL 里的 `user:password` 二选一，以 Basic 认证发送；`password` 非空要求 `user` 非空或 URL 带 `user:password`，否则启动失败 |
| `search.clickhouse.database` | `default` | `[A-Za-z0-9_]` 标识符，必须是 Atomic 引擎 |
| `search.clickhouse.table_prefix` | `""` | 空或 `[A-Za-z0-9_]` 标识符 |
| `search.clickhouse.timeout` | `10s` | `1ms`..=`5m` |
| `search.clickhouse.max_batch_docs`、`.max_batch_bytes` | `10000`、`33554432` | `1..=100000`、`1024..=268435456` |
| `search.clickhouse.async_insert` | `false` | 布尔 |
| `search.meilisearch.url`、`.api_key` | `""` | url 被选中时必填，http 或 https，至多 8192 字节 |
| `search.meilisearch.timeout` | `10s` | `1ms`..=`5m` |
| `search.meilisearch.task_timeout` | `10s` | `1ms`..=`5m`，等待写入与索引管理 task 完成的上限，一次写入的新增、删除与拆批重投 task 共用它，超过后取消未完成的 task 并按 `Unavailable` 处理 |
| `search.meilisearch.index_prefix` | `""` | 至多 64 字节的 `[A-Za-z0-9_-]` |
| `search.typesense.url`、`.api_key` | `""` | url 被选中时必填，http 或 https，至多 8192 字节 |
| `search.typesense.timeout` | `10s` | `1ms`..=`5m` |
| `search.typesense.index_prefix` | `""` | 至多 64 字节的 `[A-Za-z0-9_-]` |
| `search.typesense.locale` | `""` | 至多 16 字节的 `[A-Za-z-]`，只在建 collection 时生效 |
| `search.lake.url` | `""` | 为空时不发布 Lake；非空时为 `lake://` 连接串 |
| `search.lake.query_timeout` | `30s` | `1s`..=`5m` |
| `search.lake.text_match` | `inverted_index` | `inverted_index` 或 `substring` |

表中以 `.` 开头的键同时适用于 `search.elasticsearch` 与 `search.opensearch`。时长取 humantime 文本，例如 `500ms`、`10s`；整数或带 `_ms` 后缀的旧键在启动前报错。

`search.sync.enabled = true` 时，选中引擎的单次写入期限（Meilisearch 为 `timeout + task_timeout`，其余外部引擎为 `timeout`；整次写入以它为界，不随 task 或请求个数叠加，ClickHouse 的列信息、版本预查与 INSERT，Typesense 的导入与删除合计也不越过它，到期返回 `Unavailable`）必须短于 `search.sync.lease_duration` 的四分之三，否则配置加载失败，见 SYNC.md「配置」。

`search.analytics.url`、各引擎的 `url`、`password` 与 `api_key` 都是 secret，诊断与错误不回显它们。外部引擎构造时只解析参数、不建连，启动时不可达不影响 readiness，调用时返回 `SearchError::Unavailable`。外部引擎的 HTTP 客户端不跟随重定向，3xx 回包按 `Engine` 返回，认证头与 Typesense API key 不会随跨主机重定向发出；`url` 要写最终地址，例如服务端只接受 HTTPS 时直接写 `https://`。分析连接延迟建立：启动时不可达不影响 readiness，调用时返回 `SearchError::Unavailable`。shutdown 在退出窗口内关闭分析连接池，等待退出窗口的 10% 与 `search.analytics.acquire_timeout` 加 250 ms 中较长者：被取消的分析查询让归还检查占着名额，最迟在这个期限处被硬关闭。

## 版本

下限由代码依赖的服务端能力决定；仓库测试轮次只覆盖「测试版本」一列，下限与测试版本之间的版本状态为 UNKNOWN，登记与解除条件见 [已知问题](../../docs/KNOWN-ISSUES.md#backend-version-floor)。

| 后端 | 下限 | 依据 | 测试版本 |
|---|---|---|---|
| PostgreSQL | UNKNOWN | `to_tsvector`、`plainto_tsquery`、`ts_rank`、`INSERT ... RETURNING` 与 `statement_timeout` 在所有仍受社区支持的大版本中都可用；SQLx 0.9 的最低版本未单独核实 | 18.6 |
| MySQL | 5.7.8 | `MATCH ... AGAINST` 的 InnoDB FULLTEXT 与 ngram parser（5.7.6），分析连接的 `max_execution_time`（5.7.8） | 8.4.11 |
| TiDB | UNKNOWN | 未开放全文检索的部署按 `LIKE` 检索；`fts_match_word` 只在部分 TiDB Cloud 部署可用，真实全文语义 UNKNOWN | v8.5.8 |
| SQLite | SQLx 自带 | 由 `libsqlite3-sys` 打包编译，不依赖系统库 | SQLx 0.9 打包版本 |
| Elasticsearch | 8.0 | REST 实现与 `_sql?format=json` 回包按 8.x/9.x 编写，7.x 不支持 | 9.5.3 |
| OpenSearch | 2.0 | REST 实现与 `_plugins/_sql` 的 jdbc 回包按 2.x/3.x 编写，1.x 不支持 | 3.9.0 |
| ClickHouse | UNKNOWN | `ReplacingMergeTree(_version, _deleted)` 与 `ngrambf_v1` 跳数索引 | 26.8.15.10 |
| Meilisearch | 1.0 | v1 API 与 `/swap-indexes` | v1.54.3 |
| Typesense | UNKNOWN | collection 别名与导入 API | 30.2 |

## 错误

`SearchError` 只有 `Unavailable`、`InvalidRequest`、`Unsupported`、`Engine` 四类，消息由本 crate 构造，不携带连接串、SQL 或引擎原始回包。数据库错误只以类别写入日志（字段 `kind`、`code`、`error`、`connection`、`transient`，取自 `kxed_plugin_seaorm::ErrorCause`，`error` 是它的系统描述 `detail`）。

| 条件 | 返回 | 日志与后续 |
| --- | --- | --- |
| 数据库连接层故障：取不到连接、建连失败，执行中断连、协议错乱、池超时或关闭，以及服务端返回的连接类错误码（服务端关停、只读节点、TiDB 的 PD 与 TiKV 超时等） | `Unavailable` | relay 按不可用退避、不消耗 attempts |
| 数据库暂时性错误：语句超时、锁等待超时、死锁、序列化冲突、磁盘与内存等资源耗尽与 SQLite BUSY/LOCKED | `Unavailable` | relay 按不可用退避、不消耗 attempts |
| 其余数据库错误 | `Engine` | - |
| 外部引擎成功回包超过 64 MiB | `Engine` | - |
| 外部引擎非 2xx 回包 | 5xx、429、408、401、403 为 `Unavailable`，其余为 `Engine` | 401、403 记限频的 `error`，其余记限频的 `warn`；404 与 409 不记日志 |
| 外部引擎请求发送失败或读回包途中失败 | `Unavailable` | 共用一条限频的 `warn`（`search engine request failed`，字段 `engine`、`operation`、`timeout`、`connect`，`body` 为 true 表示失败发生在读回包阶段） |

两类 `Unavailable` 数据库错误的完整错误码列表见 kxed-plugin-seaorm README「Config」。

外部引擎的回包按块累计读取并设字节上限。成功回包至多 64 MiB：`MAX_ANALYTICS_ROWS + 1` 行按平均每行 640 字节约 61 MiB，100000 条 bulk 结果按每条约 200 字节约 19 MiB。非 2xx 回包至多 1 MiB，超出时不再读正文，只按状态码分类；依赖正文细分的错误（Elasticsearch 的 `max_result_window` 越界、Typesense 资源耗尽、Lake 错误码）这时退回到状态码分类。Lake 的上限按每一页计。

404 与 409 多是探测索引、别名是否存在的预期结果，由调用方判断，不记日志，不占真实拒绝的限频窗口。

确定性的超时不会自行消失：某些行的回读语句总是超过语句超时，这些行会一直退避重试、不进 dead letter，由 `KxedSearchSyncLagHigh` 告警发现，见 [SYNC.md](SYNC.md)。

执行中断连时语句结果未知。relay 按至少一次投递设计，引擎写入经 `upsert_batch` 按文档 id 与版本号覆盖，重放同一批不产生重复文档。

## 测试

`cargo test --locked -p kxed-plugin-search` 运行内存引擎与 SQLite 数据库引擎的检索、分析与写入合同，以及 plugin 的依赖、配置与 readiness 合同。PostgreSQL、MySQL 与 TiDB 需要把 `KXED_TEST_SEARCH_DATABASE_URL` 指向隔离测试库，再运行 `cargo test --locked -p kxed-plugin-search --test integration contract::shared_database_contract -- --ignored`；每个场景会重建 `kxed_search_articles` 表，PostgreSQL 与 MySQL 上还会临时创建并删除写库函数 `kxed_search_bump_views`，MySQL 账号需要 `CREATE ROUTINE` 权限，开启 binlog 时还需要 SUPER 权限或 `log_bin_trust_function_creators = 1`。同步链路见 SYNC.md「测试」。

TiDB 全文检索的语句路径用 MySQL 测试库验证：`cargo test --locked -p kxed-plugin-search --all-features --lib database::tidb_fts::tests::full_text_hits_rank_and_bind_through_fts_match_word -- --ignored --exact` 临时创建同名存储函数 `fts_match_word`（返回出现次数）与表 `kxed_search_fts_hits`，以 TiDB 方言执行检索，验证生成语句、参数绑定、多列 OR 与相关度排序，权限前提同上；TiDB Cloud 的真实分词与 BM25 语义 UNKNOWN。指向自建 TiDB 时运行同路径下的 `tidb_without_full_text_falls_back_to_like`，验证探测失败后回退 `LIKE`。

外部引擎的测试标为 ignored，需要指向可丢弃的测试服务，每个用例使用随机前缀并删除自己的索引。本机服务由仓库根 `compose.yaml` 的 `search` profile 提供，下表的环境变量由 `cargo xtask services env` 生成，见 [贡献指南](../../CONTRIBUTING.md#本地测试服务)：

| 模块 | features | 环境变量 |
|---|---|---|
| `engines` | `elasticsearch,opensearch,clickhouse,meilisearch,typesense,lake` | 无，不标 ignored；覆盖配置优先级、fail-closed、脱敏与 plugin 装配 |
| `plugin` | 无 | 无，不标 ignored；`SearchPlugin` 的依赖、配置 fail-closed、readiness 与 shutdown |
| `elasticsearch_status`、`clickhouse_status`、`typesense_status`、`meilisearch_status`、`sync_config` | 对应引擎 feature | 无，不标 ignored；本地 stub 验证状态分类（Elasticsearch 与 OpenSearch 的凭据类整批 `Unavailable`、探测到从未确认过的索引缺失逐条 `Failed`、bulk 条目回 `index_not_found_exception` 及其后再探测到缺失都整批 `Unavailable`、导入中途索引被删时返回错误且不写 dead letter、断点不越过失败页；ClickHouse 的请求设置（含 `max_result_bytes`）、过载与大批量 key 的 URL 参数个数；Typesense 的别名切换缺口、缺失 collection 与跨主机重定向不跟随；Meilisearch 管理类 task 失败）与同步期限校验 |
| `elasticsearch_replies` | `elasticsearch` | 无，不标 ignored；本地 stub 验证检索与聚合带 `allow_partial_search_results=false`、200 加分片失败按 `Unavailable` 返回，以及超过上限的成功与错误回包的分类 |
| `elasticsearch_sql` | `elasticsearch` | 无，不标 ignored；本地 stub 验证 `_sql` 翻页出错时补发 cursor 关闭，关闭失败仍返回已取到的行，cursor 不推进或页数越限时按 `Engine` 返回 |
| `elasticsearch` | `elasticsearch` 或 `opensearch` | `KXED_TEST_SEARCH_ELASTICSEARCH_URL`、`KXED_TEST_SEARCH_OPENSEARCH_URL` |
| `opensearch_sql` | `opensearch` | `KXED_TEST_SEARCH_OPENSEARCH_URL`；集群默认 `size_limit` 下写入 10001 条，验证翻页取全与 LIMIT、聚合被截断时的 `truncated` |
| `clickhouse` | `clickhouse` | `KXED_TEST_SEARCH_CLICKHOUSE_URL`，带 userinfo 的 HTTP 地址 |
| `meilisearch`、`typesense`、`external_contract` | `meilisearch`、`typesense` | `KXED_TEST_SEARCH_MEILISEARCH_URL`、`_KEY`，`KXED_TEST_SEARCH_TYPESENSE_URL`、`_KEY` |
| `lake` | `lake` | 本地 stub 不需要；真实 Lake 用 `KXED_TEST_SEARCH_LAKE_URL` |
| `reindex_engines` | `elasticsearch,opensearch,clickhouse,meilisearch,typesense` | 上述各引擎变量 |
| `engine_outage` | `elasticsearch,opensearch,clickhouse,meilisearch,typesense` | 上述各引擎变量与本机 docker；按每个共享引擎容器的镜像、环境、命令与数据卷位置另起专用容器，客户端期限 1 秒（Meilisearch 另加 1 秒 task 等待），依次 docker stop 与 docker pause：停机时拒绝连接、冻结时连接挂起，查询与写入都在期限内返回 `Unavailable`，恢复后同一个引擎实例不重建即照常写入并查回 |
| `sync_processes` | `elasticsearch` | `KXED_TEST_SEARCH_DATABASE_URL`、`KXED_TEST_SEARCH_ELASTICSEARCH_URL`，业务库中断场景另需 `KXED_TEST_TASK_DATABASE_CONTAINER` 与本机 docker；relay 子进程共享业务库与 Elasticsearch，分别经受 SIGKILL 与 SIGSTOP、一个 relay 与业务库或引擎分区、业务库 stop 与 pause，排空后索引与业务表逐行一致且没有 dead letter，见 SYNC.md「测试」 |

全部测试编进一个测试二进制 `integration`（`tests/integration/main.rs`），上表每一行是其中一个模块，按 features 条件编译。`clickhouse` 与 `external_contract` 复用 `tests/integration/contract` 的检索场景与各引擎支持的分析场景。运行方式：`cargo test --locked -p kxed-plugin-search --features=<features> --test integration <模块>:: -- --include-ignored`；过滤串按测试路径的子串匹配，`meilisearch::` 与 `typesense::` 也会选中 `external_contract` 下的同名场景。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-search --open` 生成。
