# 检索与分析

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为 SeaORM 业务数据提供统一的全文检索与异步索引同步接口（多维聚合分析与 ClickHouse / Lake 列式引擎见 [分析与数据湖引擎](ANALYTICS.md)）。业务代码只面向类型化的 `Search` 句柄编写，底层可在数据库原生全文索引、Elasticsearch、OpenSearch、Meilisearch、Typesense（及开启 `analytics-clickhouse` 时的 ClickHouse）之间仅靠配置切换。同步协议细节见 [搜索同步机制](SEARCH-SYNC.md)，实战步骤见 [全文检索教程](../../../docs/guide/09-search.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的数据库与检索特性（默认使用关系库原生检索，无需外部引擎；接入外部引擎时加开 `search-elasticsearch`、`search-meilisearch` 等对应特性；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["search", "seaorm-sqlite"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "seaorm-sqlite",
    "search",
] }
```

在应用配置文件中指定检索引擎（开发与轻量生产直接用 `database` 即可）：

```toml
[database]
url = "sqlite://data/app.db?mode=rwc"

[search]
engine = "database"
default_limit = 20
```

为业务实体实现 `Searchable`，注册 `SearchPlugin` 并在 `#[query]` 中按租户安全检索：

<!-- 不编译：应用侧经 kxed 主包接入示例，article 实体由应用定义 -->
```rust,ignore
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::search::sync::SyncRegistry;
use kxed::plugins::search::{Scope, SearchPage, SearchPlugin, SearchRequest};
use kxed::prelude::*;

#[query(name = "articles.search", get = "/api/articles/search")]
pub async fn find_articles(
    ctx: &AppCtx,
    tenant: CurrentTenant,
    q: String,
) -> Result<SearchPage<article::Entity>, AppErr> {
    let scope = Scope::tenant("tenant_id", tenant.as_str());
    let page = ctx
        .search()?
        .search::<article::Entity>(SearchRequest::new(scope).text(&q))
        .await?;
    Ok(page)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let registry = SyncRegistry::new().register::<article::Entity>();
    App::new()
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::with_sync(registry))
        .run()
        .await
}
```

## 核心用法

### 接入

1. **实现 `Searchable`**：在 `schema()` 中声明可搜索、可过滤、可排序与可聚合的字段（审计实体使用 `IndexSchema::audited` 并令 `visible()` 返回 `audit::find_visible::<Self>()`，自动过滤软删除记录；`document()` 返回 `None` 时同步为从索引删除）。
2. **强制传入可信 `Scope`**：每次检索与分析都必须显式传入 `Scope::tenant("tenant_id", tenant.as_str())` 或 `Scope::filters(..)`（仅无租户全局表使用 `Scope::global()`）。租户值必须取自 `CurrentTenant` 等已认证身份，严禁直接拼接客户端查询参数（见 [安全边界](../../../SECURITY.md#对象级授权与租户作用域)）。
3. **有序主键回表**：`Search::search` 先由检索引擎返回按相关度或排序规则排好的主键列表，再回业务主表按原序加载最新模型并二次校验 `visible()` 与 `scope`；引擎命中但主表已删或不可见的记录计入 `SearchPage::stale` 与指标 `kxed_search_stale_keys_total{index}`。

### 能力

| 能力面 | 核心 Trait | `Search` 调用入口 | 行为约束 |
|---|---|---|---|
| 全文与条件检索 | `SearchEngine` | `keys`、`search` | 返回匹配主键或回表后的完整模型页；`limit` 受 `search.max_limit` 约束，深翻页窗口上限 `MAX_WINDOW` |
| 分组聚合分析 | `AnalyticsEngine` | `analyze`、`raw` | 支持多维分组、指标统计、UTC 时间分桶、`Having` 过滤与排序；原生只读 SQL `raw` 仅在对后端开放时可用 |
| 索引写入同步 | `IndexWriter` | `prepare`、`sync`、`remove`、`flush`、`upsert_batch` | 支持单调版本号 `version` 防乱序回退（低版本号写入返回 `OperationOutcome::Ignored`）；只读引擎无写入方法 |

### 异步 Outbox 同步与运维命令

接入外部检索引擎（如 Elasticsearch、ClickHouse、Meilisearch）时，开启 `search.sync.enabled = true`：

- **业务同事务记录变更**：在修改业务行之后，于同一数据库事务内调用 `Search::record_change(&txn, index, key)`（或类型化的 `Search::record::<Entity>(&txn, &model)`）写入 `kxed_search_outbox`；后台托管 `SyncRelay` 按租约批量合并回读并推送到外部引擎，支持断点全量导入 `Search::import` 与零停机别名切换重建 `SyncRelay::reindex`（详见 [SYNC.md](SEARCH-SYNC.md#启动建索引) 与 [在线改字段类型](SEARCH-SYNC.md#改字段类型)）。
- **内建 6 条 `search` 运维子命令**（需以 `SearchPlugin::with_sync` 注册，否则返 422 `search_sync_not_registered`）：
  - `search status [<index>]`：查看同步积压、死信数量与导入进度。
  - `search relay run`：手动推进一轮同步投递（与在线进程按租约安全互斥）。
  - `search dead list <index>` 与 `search dead retry <index> (<id>... | --all)`：分页查看死信或放回 outbox 重试。
  - `search outbox list` 与 `search outbox purge <index>`：列出各索引队列状态，或清理已下线废弃索引的残留队列。

### 原生只读 SQL

分析查询需要执行自定义复杂报表 SQL 时使用 `Search::raw(RawQuery)`（注意框架不会自动给原生 SQL 注入租户条件，调用方必须在 SQL 中显式绑定租户参数，PostgreSQL 用 `$1`、其余用 `?`）：

- **数据库级只读防线**：PostgreSQL 与 MySQL 在只读事务内执行（写操作报错转 `InvalidRequest`）；ClickHouse 以 `readonly=1` 会话执行；不支持只读事务的 TiDB、SQLite 以及 Elasticsearch/OpenSearch/Lake 则先经过严格的词法只读白名单校验（仅允许单条 `SELECT`/`WITH`），生产建议为 `search.analytics.url` 配置数据库只读账号。
- **流式行数截断**：框架最多拉取 `limit + 1` 行判断 `truncated`（PG 使用游标 `FETCH`，ClickHouse 设 `max_result_rows`，ES/OpenSearch 按页游标拉取），防止大结果集撑爆进程内存。

## Config

通用与关系库分析配置：

| key | default | contract |
|---|---:|---|
| `search.engine` | `database` | `database`、`memory`（仅限单实例测试），或已开启特性的 `elasticsearch`、`opensearch`、`meilisearch`、`typesense`、`clickhouse`（`analytics-clickhouse`） |
| `search.default_limit` | `20` | 默认每页条数，范围 `1..=max_limit` |
| `search.max_limit` | `1000` | 单页最大条数，范围 `1..=1000` |
| `search.postgres_text_search_config` | `simple` | PostgreSQL 全文检索分词配置名 |
| `search.analytics.url` | `""` | `engine = "database"` 时可选指向独立只读分析副本库；为空则复用 `SeaOrmPlugin` 连接 |
| `search.analytics.max_rows` | `10000` | 分析与原生 SQL 单次返回最大行数，范围 `1..=100000` |
| `search.analytics.max_connections` | `5` | 独立分析库连接池上限，范围 `1..=256` |
| `search.analytics.acquire_timeout` | `5s` | 分析连接获取与归还检查超时，范围 `1ms..=5m` |
| `search.analytics.statement_timeout` | `30s` | 分析 SQL 服务端执行超时，范围 `1ms..=5m` |
| `search.sync.*` | `enabled = false` | Outbox 同步轮询、批次与租约配置，见 [SYNC.md 配置](SEARCH-SYNC.md#配置) |

外部检索引擎专属配置（所有 `url`、`password`、`api_key` 均自动脱敏且禁止跟随 3xx 跨主机重定向；开启同步时单次写入超时须小于 `search.sync.lease_duration` 的 3/4）：

| key | default | contract |
|---|---:|---|
| `search.elasticsearch.url`、`search.opensearch.url` | `""` | 选中对应引擎时必填（HTTP/HTTPS） |
| `.user`、`.password`、`.api_key` | `""` | ES / OpenSearch 认证凭据（Base64 `api_key` 优先，否则用 Basic 用户名密码） |
| `.index_prefix` | `""` | 物理索引名前缀（建议在 ES 集群将前缀排除出 `action.auto_create_index`） |
| `.analyzer`、`.search_analyzer` | `standard`、`""` | 索引分词器与查询分词器（中文可选插件 `ik_max_word` / `smartcn`） |
| `.refresh` | `none` | 写入刷新策略：`none`、`wait_for` 或 `immediate` |
| `.timeout` | `10s` | 单次请求超时，范围 `1ms..=5m` |
| `.max_batch_docs`、`.max_batch_bytes` | `1000`、`10485760` | 单批同步文档数（`1..=100000`）与字节数（`1024..=268435456`）上限 |
| `search.clickhouse.url` | `""` | 选中 ClickHouse 时必填 |
| `search.clickhouse.user`、`.password` | `""` | ClickHouse HTTP Basic 认证凭据 |
| `search.clickhouse.database` | `default` | 数据库名（须为支持 `EXCHANGE TABLES` 的 Atomic 引擎） |
| `search.clickhouse.table_prefix` | `""` | 物理表名前缀 |
| `search.clickhouse.timeout` | `10s` | 单次请求超时，范围 `1ms..=5m` |
| `search.clickhouse.max_batch_docs`、`.max_batch_bytes` | `10000`、`33554432` | 单批写入行数与字节数上限 |
| `search.clickhouse.async_insert` | `false` | 是否启用服务端异步攒批插入并等待落盘 |
| `search.meilisearch.url`、`.api_key` | `""` | 选中 Meilisearch 时必填 URL 与密钥 |
| `search.meilisearch.timeout` | `10s` | HTTP 请求超时，范围 `1ms..=5m` |
| `search.meilisearch.task_timeout` | `10s` | 等待异步写入任务完成的总上限，范围 `1ms..=5m` |
| `search.meilisearch.index_prefix` | `""` | 索引名前缀 |
| `search.typesense.url`、`.api_key` | `""` | 选中 Typesense 时必填 URL 与密钥 |
| `search.typesense.timeout` | `10s` | 单次请求超时，范围 `1ms..=5m` |
| `search.typesense.index_prefix` | `""` | Collection 名前缀 |
| `search.typesense.locale` | `""` | 分词语言区域（中文填 `"zh"`，建表时生效） |
| `search.lake.url` | `""` | 非空时额外发布只读的 `Search<LakeEngine>`（`lake://` 协议） |
| `search.lake.query_timeout` | `30s` | Lake 查询总期限，范围 `1s..=5m` |
| `search.lake.text_match` | `inverted_index` | `inverted_index`（倒排打分）或 `substring` |

## 引擎与运行期边界

### 引擎

| 引擎实现 | 全文检索与打分 | 聚合分析 | 原生只读 SQL | 同步与零停机切换 |
|---|---|---|---|---|
| `DatabaseEngine`（PG / MySQL / TiDB / SQLite） | PG `ts_rank`；MySQL `MATCH AGAINST`；TiDB 有全文索引走 `fts_match_word` 否则回退 `LIKE`；SQLite `LIKE` | SQL `GROUP BY` | PG/MySQL 只读事务；TiDB/SQLite 词法白名单 | 无需同步（直接查业务表） |
| `ElasticsearchEngine` / `OpenSearchEngine` | BM25 相关度打分，支持自定义中文分词器，强制全分片成功 | 多维桶与指标聚合 | `_sql` 端点加词法只读检查 | 外部版本号防乱序，`_aliases` 原子切换 |
| `ClickHouseEngine` | `ReplacingMergeTree(_version, _deleted)` 加 `FINAL` 与 3-gram 跳数索引子串匹配 | 高吞吐列式 `GROUP BY` | `readonly=1` 会话加词法检查 | `_version` 版本化去重，`EXCHANGE TABLES` 原子互换 |
| `MeilisearchEngine` | 内置分词与相关度打分（原生支持中文） | 单字段分组计数 | 不开放 | 无外部版本（见 [版本与乱序](SEARCH-SYNC.md#版本与乱序)），`/swap-indexes` 切换 |
| `TypesenseEngine` | 内置打分（中文设 `locale = "zh"`） | 单字段分组或全局指标 | 不开放 | 无外部版本，原生 Collection 别名切换 |
| `LakeEngine`（只读附加引擎） | 倒排索引 `MATCH` 或子串匹配 | 列式 `GROUP BY` | 词法只读检查 | 只读（由外部数据管道导入） |
| `MemoryEngine` | 内存分词词频打分 | 进程内聚合 | 不开放 | 仅限单实例开发测试（集群启动需显式列入 `fabric.allow_process_local`） |

### 版本

首次建索引或建连时自动校验后端最低版本，低于下限返回 `SearchError::Unsupported` 拒绝启动：PostgreSQL >= 14、MySQL >= 8.0、TiDB >= v8.1、Elasticsearch >= 8.0、OpenSearch >= 3.5、ClickHouse >= 23.8、Meilisearch >= 1.6、Typesense >= 0.25。

### 错误

`SearchError` 收敛为四个确定变体，绝不在错误消息中回显连接串、SQL 或引擎原始报文：

| 变体 | 触发条件 | 调用与同步行为 |
| --- | --- | --- |
| `Unavailable` | 数据库连接/锁冲突暂时性故障，或外部引擎网络中断、超时、5xx、429、401/403 | 请求返 503；同步 relay 免罚退避，不消耗重试次数 `attempts`，外部引擎启动暂不可达也不阻塞实例 `/readyz` |
| `InvalidRequest` | 空 `Scope`、查询未声明字段、分页越界或只读 SQL 含违规写操作 | 请求返 400 |
| `Unsupported` | 服务端版本过低或引擎不支持所调能力 | 请求或启动报错拒绝 |
| `Engine` | 其余确定性查询/映射错误，或单次响应超过 64 MiB 安全上限 | 请求返 500；同步按重试上限进入死信队列 |
