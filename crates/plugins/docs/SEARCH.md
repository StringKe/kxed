# 全文检索

[官方插件](README.md) · [文章检索示例](../../../examples/search/README.md)

按关键词搜索并返回最新模型，用 `Search::search`。只要索引主键，用 `Search::keys`。从零运行见[检索教程](../../../docs/guide/09-search.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "seaorm-sqlite",
    "search",
] }
```

本例用 SQLite。`database` 引擎直接查询业务表，无需同步。采用外部索引时也要保留业务数据库，`Search::search` 会按命中主键读取当前模型。

| 查询或写入目标 | 追加特性 | 配置入口 |
| --- | --- | --- |
| 关系库或单进程测试 | 自带于 `search`，配合业务库的 `seaorm-*` 驱动 | `search.engine` 取 `database` 或 `memory` |
| Elasticsearch、OpenSearch | `search-elasticsearch` 或 `search-opensearch` | `elasticsearch` 或 `opensearch`，填写对应连接配置 |
| Meilisearch、Typesense | `search-meilisearch` 或 `search-typesense` | `meilisearch` 或 `typesense`，填写 URL 和 API 密钥 |
| ClickHouse | `analytics-clickhouse` | `clickhouse`，填写服务地址和数据库 |
| TiDB Cloud Lake | `analytics-lake` | 单独配置 `search.lake.url`，取[附加的只读句柄](ANALYTICS.md#从同一进程查询-lake) |

在应用的 `config` 目录下新建 `database.toml`，指向本地文件。

```toml
url = "sqlite://articles.sqlite?mode=rwc"
```

在同一目录的 `search.toml` 中选择数据库引擎。

```toml
engine = "database"
default_limit = 20
```

插件不会创建业务表。可在空的 `articles.sqlite` 中执行下列 SQL，再将 `alpha` 和 `beta` 换成应用测试账号对应的租户 ID。

```sql
CREATE TABLE articles (id INTEGER PRIMARY KEY, tenant_id TEXT NOT NULL, title TEXT NOT NULL);
INSERT INTO articles (tenant_id, title) VALUES ('alpha', 'Rust 入门'), ('beta', 'Rust 进阶');
```

在应用入口定义实体、可检索字段和查询接口。`ctx.tenant_id()` 取自已认证身份，需在应用中接入[认证](AUTH.md)并提供租户。响应只返回标题。

<!-- 不编译：主包应用入口，执行查询需要业务表和带租户的登录身份 -->
```rust,ignore
use kxed::plugins::search::{IndexSchema, Scope, SearchPlugin, SearchRequest, Searchable};
use kxed::plugins::seaorm::sea_orm::{EntityTrait, Select};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::tenant::TenantSource;

mod article {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "articles")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

impl Searchable for article::Entity {
    const INDEX: &'static str = "articles";
    type Doc = Value;

    fn key(model: &article::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &article::Model) -> Option<Value> {
        Some(json!({"id": model.id, "tenant_id": model.tenant_id, "title": model.title}))
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Self>(Self::INDEX)
            .searchable(["title"])
            .filterable(["tenant_id"])
    }

    fn visible() -> Select<Self> {
        Self::find()
    }
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct ArticleSearch {
    #[garde(length(min = 1, max = 120))]
    pub q: String,
}

#[query(name = "articles.find", get = "/api/articles")]
pub async fn find_articles(ctx: &AppCtx, input: ArticleSearch) -> Result<Vec<String>, AppErr> {
    let tenant = ctx.tenant_id()?;
    let scope = Scope::tenant("tenant_id", tenant.as_str());
    let page = ctx
        .search()?
        .search::<article::Entity>(SearchRequest::new(scope).text(input.q))
        .await?;
    Ok(page.models.into_iter().map(|model| model.title).collect())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new())
        .plugin(SearchPlugin::new())
        .run()
        .await
}
```

两个租户分别请求 `GET /api/articles?q=Rust`。`alpha` 应只看到「Rust 入门」，`beta` 应只看到「Rust 进阶」。若两次结果相同，检查身份中的租户和 `Scope::tenant` 使用的列。

## 执行检索与聚合

### 接入

1. 在 `schema()` 标明可搜索、过滤、排序和聚合的字段。审计实体用 `IndexSchema::audited`，在 `visible()` 返回 `audit::find_visible::<Self>()` 排除软删除记录。
2. 从 `CurrentTenant` 等已认证身份构造 `Scope::tenant` 或 `Scope::filters`。仅全局表用 `Scope::global()`。[租户 ID 不能直接取自查询参数](../../../SECURITY.md#对象级授权与租户作用域)。
3. 用两个租户搜索同一个词，检查每页只包含当前租户可见的模型。`search` 按命中顺序回表，复查 `visible()` 与 `scope`。`keys` 不做回表复查。

用 `SearchRequest::page(offset, limit)` 按偏移量分页，第一页从 0 开始。`filter` 缩小结果范围，`sort` 按已声明的可排序字段排序。过滤条件不能替代可信的租户作用域。

某一页返回的模型少于该页索引命中数时，查看 `SearchPage::stale` 和 `kxed_search_stale_keys_total{index}`。它们统计主表中已经删除或不可见的记录。分页仍按索引命中的位置推进，若持续出现旧主键，检查[同步队列与死信](SEARCH-SYNC.md#死信重放与可观测指标)。

### 能力

| 接口 | 方法 | 限制 |
| --- | --- | --- |
| `SearchEngine` | `keys`、`search` | `limit` 不能超过 `search.max_limit`，`offset + limit` 最多 10,000（`MAX_WINDOW`） |
| `AnalyticsEngine` | `analyze`、`raw` | [聚合查询](ANALYTICS.md) 需启用 `analytics`。原生 SQL 支持情况见[引擎](#引擎) |
| `IndexWriter` | `prepare`、`sync`、`remove`、`flush`、`upsert_batch` | 只读引擎无写入方法。支持外部版本的引擎忽略低版本写入，返回 `OperationOutcome::Ignored` |

### 异步 Outbox 同步与运维命令

1. 用 `SyncRegistry::new().register::<article::Entity>()` 建立 `registry`。将示例中的插件换成 `SearchPlugin::new().with_sync(registry)`，设 `search.sync.enabled = true`。
2. 更新业务行后，在同一事务里调用 `record::<Entity>(&txn, &model)` 或 `record_change(&txn, index, key)` 写入 `kxed_search_outbox`。实体的 `document()` 返回 `None` 表示删除索引记录。
3. `SyncRelay` 按租约合并变更、回读主表并投递。用 `search status` 检查积压。若返回 422 `search_sync_not_registered`，检查 `with_sync` 注册。

已有表丢失领取索引时，可再次执行 `search::sync::migrate`，自定义表名用 `migrate_tables`。迁移保留待投递记录，只在目标表上检查索引。见[重复启动测试](../tests/search/integration/sync/schema.rs)。

| 应用子命令 | 用途 |
| --- | --- |
| `search status [<index>]` | 查看积压、死信和导入进度 |
| `search relay run` | 按租约执行一轮投递 |
| `search dead list <index>` | 分页查看死信 |
| `search dead retry <index> <id>...` | 指定死信重新入队，重试全部时将 ID 换为 `--all` |
| `search outbox list` | 查看各索引队列 |
| `search outbox purge <index>` | 清理已下线索引的残留队列 |

首次导入和在线切换见 [Search::import 与 SyncRelay::reindex](SEARCH-SYNC.md#全量导入与零停机重建)。已有字段类型变化时按[升级索引名](SEARCH-SYNC.md#改字段类型)处理。

### 原生只读 SQL

`Search::raw(RawQuery)` 不会补租户条件。只提交单条 `SELECT` 或 `WITH`，用 `RawQuery::bind` 绑定可信租户 ID。PostgreSQL 用 `$1`，其余用 `?`。

- `search.analytics.url` 仅供 `database` 引擎使用。为分析库配置只读账号。PostgreSQL、MySQL 另外使用只读事务，TiDB、SQLite 依靠[词法检查](../src/analytics/guard.rs)筛除明显写操作。只运行应用维护的 SQL，不接受终端用户直接提交的整段语句。
- 检查 `truncated` 判断结果是否截断。引擎用 `limit + 1` 判断是否有下一行。PostgreSQL 用游标 `FETCH`，ClickHouse 设 `max_result_rows`，ES 和 OpenSearch 按页拉取。

## Config

关系库分析和分页共用下表。

| key | default | contract |
|---|---:|---|
| `search.engine` | `database` | `database`、`memory` 或已启用特性的外部引擎，详见[引擎](#引擎) |
| `search.default_limit` | `20` | 默认每页条数，范围 `1..=max_limit` |
| `search.max_limit` | `1000` | 单页最大条数，范围 `1..=1000` |
| `search.postgres_text_search_config` | `simple` | PostgreSQL 全文检索分词配置名 |
| `search.analytics.url` | `""` | `database` 的只读分析副本。留空复用 `SeaOrmPlugin` 连接 |
| `search.analytics.max_rows` | `10000` | 分析与原生 SQL 单次返回最大行数，范围 `1..=100000` |
| `search.analytics.max_connections` | `5` | 独立分析库连接池上限，范围 `1..=256` |
| `search.analytics.acquire_timeout` | `5s` | 分析连接获取与归还检查超时，范围 `1ms..=5m` |
| `search.analytics.statement_timeout` | `30s` | 分析 SQL 服务端执行超时，范围 `1ms..=5m` |
| `search.sync.*` | `enabled = false` | [同步轮询、批次与租约](SEARCH-SYNC.md#配置) |

外部引擎会脱敏 `url`、`password` 和 `api_key`，拒绝跨主机重定向。同步时，单次写入超时须小于 `search.sync.lease_duration` 的 3/4。

| key | default | contract |
|---|---:|---|
| `search.elasticsearch.url`、`search.opensearch.url` | `""` | 选中对应引擎时必填（HTTP/HTTPS） |
| `.user`、`.password`、`.api_key` | `""` | ES / OpenSearch 认证凭据（Base64 `api_key` 优先，否则用 Basic 用户名密码） |
| `.index_prefix` | `""` | 物理索引名前缀（建议在 ES 集群将前缀排除出 `action.auto_create_index`） |
| `.analyzer`、`.search_analyzer` | `standard`、`""` | 索引分词器与查询分词器（中文可选插件 `ik_max_word` / `smartcn`） |
| `.refresh` | `none` | 写入刷新策略为 `none`、`wait_for` 或 `immediate` |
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

| `search.engine` 与实现 | 全文检索 | 聚合 | 原生 SQL | 同步与切换 |
|---|---|---|---|---|
| `database` / `DatabaseEngine` | PG 用 `ts_rank`，MySQL 用 `MATCH AGAINST`。TiDB 有全文索引用 `fts_match_word`，否则与 SQLite 一样用 `LIKE` | `GROUP BY` | PG、MySQL 只读事务，TiDB、SQLite 词法检查 | 直查业务表 |
| `elasticsearch`、`opensearch` / `ElasticsearchEngine`、`OpenSearchEngine` | BM25，支持中文分词器，要求全部分片成功 | 多维分桶与指标 | `_sql` 加词法检查 | 外部版本，`_aliases` 原子切换 |
| `clickhouse` / `ClickHouseEngine` | 3-gram 跳数索引，子串匹配 | `GROUP BY` | `readonly=1` 加词法检查 | `_version` 去重，`EXCHANGE TABLES` 切换 |
| `meilisearch` / `MeilisearchEngine` | 内置分词与打分，支持中文 | 单字段分组计数 | 不支持 | [无外部版本](SEARCH-SYNC.md#版本与乱序)，`/swap-indexes` 切换 |
| `typesense` / `TypesenseEngine` | 内置打分，中文设 `locale = "zh"` | 单字段分组或全局指标 | 不支持 | 无外部版本，Collection 别名切换 |
| 附加的 `LakeEngine` | 倒排索引 `MATCH` 或子串匹配 | `GROUP BY` | 词法检查 | 只读，外部导入 |
| `memory` / `MemoryEngine` | 内存词频打分 | 进程内聚合 | 不支持 | 仅单实例测试。集群默认拒绝，例外需列入 `fabric.allow_process_local` |

### 版本

首次建索引或连接时检查最低版本。版本过低会返回 `SearchError::Unsupported` 并阻止启动。

| 后端 | 最低版本 | 后端 | 最低版本 |
| --- | --- | --- | --- |
| PostgreSQL | 14 | MySQL | 8.0 |
| TiDB | 8.1 | ClickHouse | 23.8 |
| Elasticsearch | 8.0 | OpenSearch | 3.5 |
| Meilisearch | 1.6 | Typesense | 0.25 |

### 错误

`SearchError` 消息省略连接串、SQL 和引擎原始响应。

| HTTP / 错误码 | `SearchError` | 处理 |
| --- | --- | --- |
| 400 `search_invalid_request` | `InvalidRequest` | 检查空 `Scope`、字段声明、分页上限和 SQL 只读限制 |
| 501 `search_unsupported` | `Unsupported` | 核对后端版本和引擎能力 |
| 503 `search_unavailable` | `Unavailable` | 查连接、锁冲突、超时、401/403、429 或 5xx。投递退避不消耗 `attempts`，外部引擎暂不可达不影响 `/readyz` |
| 500 `search_failed` | `Engine` | 查查询、映射或单次响应是否超过 64 MiB。同步重试耗尽后查死信 |
