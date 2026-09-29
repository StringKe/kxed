# kxed-plugin-search

`kxed-plugin-search` 是 SeaORM 业务数据的检索与分析层。检索由引擎返回有序 key，再按主键回业务表取行；分析直接返回聚合结果行。引擎按能力 trait 实现，业务代码只依赖 `Search` 句柄，换引擎只改配置。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-seaorm = "0.1"
kxed-plugin-search = "0.1"
```

应用在 `SeaOrmPlugin` 之后注册 `SearchPlugin`，也可以启用 `kxed` 的 `search` feature 后使用 `kxed::plugins::search`。plugin start 发布 `Search` state，handler 从 `AppState` 取得 `Arc<Search>`。

## 能力

| 能力 | trait | 入口 | 约束 |
|---|---|---|---|
| 检索 | `SearchEngine` | `Search::keys`、`Search::search` | 返回有序 key；`search` 回表时叠加 `Searchable::visible()` 与 scope 条件 |
| 分析 | `AnalyticsEngine` | `Search::analyze`、`Search::raw` | 分组、指标、UTC 时间分桶、having、排序与截断；`raw` 只在 `caps().raw_sql` 为 true 时开放 |
| 写入同步 | `IndexWriter` | `Search::prepare`、`Search::sync`、`Search::remove`、`Search::flush`、`upsert_batch` | 调用方给出单调 `version`，不高于已存版本的写入返回 `OpOutcome::Ignored` |

写入 API 由 trait bound 限定：只实现 `SearchEngine` 或 `AnalyticsEngine` 的只读引擎没有 `sync`，调用在编译期失败。`EngineCaps` 声明相关度、全文、外部版本、原生 SQL 与单批文档数和字节数上限，同步方据此切分批次或提示降级。

## 引擎

| 引擎 | 检索 | 分析 | 原生只读 SQL | 写入同步 |
|---|---|---|---|---|
| `MemoryEngine` | 分词匹配全部词，按出现次数排相关度；中文按单字切分 | 进程内聚合 | 不开放 | 版本化写入，删除保留墓碑 |
| `DatabaseEngine` + PostgreSQL | `to_tsvector` 与 `plainto_tsquery`，`ts_rank` 排相关度 | `GROUP BY` | 只读事务 | no-op，索引就是业务表 |
| `DatabaseEngine` + MySQL | `MATCH ... AGAINST` 自然语言模式 | `GROUP BY` | 只读事务 | 同上 |
| `DatabaseEngine` + TiDB | `LIKE` 子串匹配，不区分大小写，无相关度 | `GROUP BY` | 语句白名单 | 同上 |
| `DatabaseEngine` + SQLite | 同 TiDB | `GROUP BY` | 语句白名单 | 同上 |

MySQL 的 `MATCH` 列清单必须与一个 FULLTEXT 索引的列完全一致，中文内容需要该索引使用 `WITH PARSER ngram`。PostgreSQL 的文本搜索配置名由 `search.postgres_text_search_config` 设置。

`MemoryEngine` 只用于单进程开发与测试：N>1 时 plugin start 失败，运行中加入集群时记录一条告警。

## 接入

实体实现 `Searchable`：`schema()` 声明可搜索、可过滤、可排序与可聚合字段，字段名同时是文档 JSON 的键与业务表列名；审计实体用 `IndexSchema::audited` 并让 `visible()` 返回 `audit::find_visible::<Self>()`，软删除行不会回表。`document()` 返回 `None` 时 `sync` 执行删除。

每个请求都要给出 `Scope`：`Scope::tenant(field, value)` 或 `Scope::filters(...)` 表达租户与可见性边界，只有本身不分租户的数据源才使用 `Scope::global()`。空 scope、未声明的字段、`limit` 超过 `search.max_limit`、`offset + limit` 超过 `MAX_WINDOW` 都返回 `SearchError::InvalidRequest`。

回表按引擎给出的 key 顺序重排。引擎返回、但业务表里已不存在、不可见或不在 scope 内的 key 计入 `SearchPage::stale`，同时累加到 `kxed_search_stale_keys_total{index}`；持续增长说明同步落后或丢失删除。

## 原生只读 SQL

`RawQuery` 的租户条件完全由调用方写进 SQL，框架不追加 scope。占位符用目标方言写法（PostgreSQL `$1`，其他 `?`），参数一律绑定。

- PostgreSQL 与 MySQL 在只读事务中执行，数据库拒绝任何写入。
- TiDB 拒绝 `READ ONLY` 事务，TiDB 与 SQLite 改用语句检查：只接受一条以 `SELECT` 或 `WITH` 开头的语句，拒绝写入关键字、锁定子句、文件导出、休眠与 advisory lock 函数、可执行注释以及引号内的反斜杠。检查是词法级的，不能识别有副作用的用户自定义函数；分析连接应使用只读账户。

框架按 `limit` 截断已取回的行并置 `truncated`，不改写语句；限制扫描量要在 SQL 里写 `LIMIT`。

## 同步

`kxed_plugin_search::sync` 把业务库变更同步到实现 `IndexWriter` 的引擎。业务事务内用 `Search::record_change` 写 outbox；`SyncRelay` 以租约领取变更，按 key 合并，回读业务行后批量写入，版本号即 outbox 序号。`Search::import` 按主键分页全量导入并可断点续传；`SyncRelay::reindex` 导入新物理索引后原子切换别名。投递至少一次，最终一致。`SearchPlugin::with_sync(registry)` 配合 `search.sync.enabled = true` 由 plugin 托管 relay。机制、状态机、保证、指标与配置见 [SYNC.md](SYNC.md)。

## Config

| key | default | contract |
|---|---:|---|
| `search.engine` | `database` | `database` 或 `memory` |
| `search.default_limit` | `20` | `1..=max_limit` |
| `search.max_limit` | `1000` | `1..=1000` |
| `search.postgres_text_search_config` | `simple` | 1 到 63 字节的 `[a-z0-9_.]` |
| `search.analytics.url` | `""` | 为空时分析复用 SeaORM 连接；设置后指向只读副本或分析库，scheme 为 postgres、postgresql、mysql 或 sqlite，只能与 `engine = database` 同用 |
| `search.analytics.max_rows` | `10000` | `1..=100000`，分析与原生 SQL 的行数上限 |
| `search.analytics.max_connections` | `5` | `1..=256` |
| `search.analytics.acquire_timeout_ms` | `5000` | `1..=300000` |
| `search.sync.*` | `enabled = false` | 见 SYNC.md「配置」 |

`search.analytics.url` 是 secret，诊断与错误不回显它。分析连接延迟建立：启动时不可达不影响 readiness，调用时返回 `SearchError::Unavailable`。shutdown 在退出窗口内关闭分析连接池。

## 错误

`SearchError` 只有 `Unavailable`、`InvalidRequest`、`Unsupported`、`Engine` 四类，消息由本 crate 构造，不携带连接串、SQL 或引擎原始回包；数据库错误只以类别写入日志。

## 测试

`cargo test --locked -p kxed-plugin-search` 运行内存引擎与 SQLite 数据库引擎的检索、分析与写入合同，以及 plugin 的依赖、配置与 readiness 合同。PostgreSQL、MySQL 与 TiDB 需要把 `KXED_TEST_SEARCH_DATABASE_URL` 指向隔离测试库，再运行 `cargo test --locked -p kxed-plugin-search --test contract -- --ignored`；每个场景会重建 `kxed_search_articles` 表。同步链路见 SYNC.md「测试」。

API 文档：https://docs.rs/kxed-plugin-search
