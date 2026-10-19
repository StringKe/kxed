# search

文章写进 SQL 业务表，检索引擎只保存可搜索的文档副本。查询时引擎给出有序的主键，再回业务表取行。本示例默认用内存引擎和 SQLite 文件，换成数据库全文检索或 Elasticsearch 这类外部引擎只改配置。

## 为什么这样做

直接在业务表上写 `LIKE '%rust%'` 没有相关度排序，数据量大时也很慢。把文档同步到检索引擎后，检索交给引擎，权威数据仍在业务表：

- 业务代码只依赖 `Search` 句柄，换引擎不改 handler。
- 查询结果从业务表回读，引擎里过期或已删除的副本不会返回给用户，只计入响应里的 `stale`。
- 写入不直接调用引擎。业务行和一条 outbox 记录在同一事务提交，后台 relay 把变更写进引擎，引擎暂时不可达也不会丢变更。

## 分步说明

### 1. 声明可搜索的实体

`src/article.rs` 为 SeaORM 实体 `Article` 实现 `Searchable`：

- `schema()` 声明 `title`、`body` 可全文检索，`category` 可过滤。字段名同时是文档 JSON 的键和业务表的列名。
- `key()` 返回主键的字符串形式，relay 和导入据此回读业务行。
- `document()` 返回写进引擎的文档。返回 `None` 时这一行会从索引删除。

### 2. 注册 Plugin

`src/main.rs` 依次注册三个 Plugin：

<!-- 不编译：摘自 src/main.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
let registry = SyncRegistry::new().register::<article::Article>();
App::new()
    .plugin(SeaOrmPlugin::new().migrate::<migration::Migrator>(migration::lock()))
    .plugin(SearchPlugin::new().with_sync(registry))
    .plugin(CatalogPlugin)
```

`SeaOrmPlugin::migrate` 在发布连接之前用 `src/migration.rs` 的 `Migrator` 迁移业务表，多进程同时启动的规则见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。`SearchPlugin` 按 `search.engine` 建引擎并发布 `Search` state。`with_sync` 告诉 relay 索引名 `articles` 对应哪个实体，`SearchPlugin` 启动时也按它建好索引。`search.sync.enabled = true` 时，plugin 建 outbox 表并在后台运行 relay。

`src/catalog.rs` 的 `CatalogPlugin` 依赖 `SearchPlugin`，只为内存引擎存在：内存引擎的索引随进程退出消失，所以它在每次启动时用 `Search::import` 从业务表全量导入一次。数据库引擎直接查业务表，外部引擎自己持久保存索引，都不需要每次启动导入。

### 3. 写入时记录变更

`src/handlers.rs` 的 `create` 在一个事务里插入文章，再调用 `search.record::<Article, _>(&txn, &model)` 写 outbox，最后提交。事务回滚时 outbox 记录一起回滚。`remove` 删除行后调用 `record_change` 记录同一个 key，relay 回读时发现行已不存在，就从索引删除。两个事务都用 `db.begin_write()` 开：`remove` 先读后写，缺省的 SQLite 上 deferred 事务在 relay 同时写 outbox 时升级写锁可能失败，`begin_write` 以 IMMEDIATE 开始。

relay 每隔 `search.sync.poll_interval`（默认 `500ms`）领取一批变更，所以写入后要等一小段时间才能搜到。

### 4. 查询

`query` 用 `SearchRequest` 组装请求：`text` 是检索词，`Filter::eq("category", ...)` 是过滤条件，`page` 设置条数。每个请求都要给出 `Scope`。文章是不分租户的公开目录，所以用 `Scope::global()`；分租户的数据用 `Scope::tenant("tenant_id", id)`，回表时会叠加这个条件。

`limit` 超过 `search.max_limit` 这类请求错误返回 400 `search_invalid_request`，引擎不可达返回 503 `search_unavailable`。

## 运行

```bash
cargo run --locked -p kxed-example-search
```

服务监听 `127.0.0.1:8080`，数据写进当前目录的 `search.sqlite`。写入三篇文章：

```bash
curl -H 'content-type: application/json' -d '{"title":"Rust async runtime","body":"tasks and wakers","category":"news"}' http://127.0.0.1:8080/articles
curl -H 'content-type: application/json' -d '{"title":"Rust error handling","body":"Result and the ? operator","category":"guide"}' http://127.0.0.1:8080/articles
curl -H 'content-type: application/json' -d '{"title":"Cooking pasta","body":"salt the water","category":"news"}' http://127.0.0.1:8080/articles
```

```json
{"id":1}
{"id":2}
{"id":3}
```

等一秒后查询：

```bash
curl 'http://127.0.0.1:8080/articles/search?q=rust'
curl 'http://127.0.0.1:8080/articles/search?q=rust&category=news'
```

```json
{"total":2,"items":[{"id":1,"title":"Rust async runtime","category":"news"},{"id":2,"title":"Rust error handling","category":"guide"}],"stale":0}
{"total":1,"items":[{"id":1,"title":"Rust async runtime","category":"news"}],"stale":0}
```

删除第 1 篇，等一秒后再查：

```bash
curl -X DELETE http://127.0.0.1:8080/articles/1
curl 'http://127.0.0.1:8080/articles/search?q=rust'
curl 'http://127.0.0.1:8080/articles/search?q=rust&limit=5000'
```

```json
{"total":1,"items":[{"id":2,"title":"Rust error handling","category":"guide"}],"stale":0}
{"error":"search_invalid_request","message":"limit must be between 1 and 1000"}
```

重启进程后，`CatalogPlugin` 从 `search.sqlite` 重新导入，同样的查询立即返回第 2 篇。

## 切换引擎

默认值写在 `src/main.rs`：`database.url` 为 `sqlite://search.sqlite?mode=rwc`，`search.engine` 为 `memory`，`search.sync.enabled` 为 `true`。三者都可以用 `config/` 目录下的 TOML 文件或环境变量覆盖。

| 引擎 | 适用场景 | 配置 |
| --- | --- | --- |
| 内存 | 单进程开发与测试 | 默认 |
| 数据库 | 不想多部署一个服务；PostgreSQL 用 `to_tsvector` 排相关度，MySQL 用 `MATCH ... AGAINST`，SQLite 退化为不区分大小写的子串匹配 | `KXED__SEARCH__ENGINE=database` |
| Elasticsearch、OpenSearch、ClickHouse、Meilisearch、Typesense | 数据量大，需要分词、相关度和聚合 | 启用 facade feature，再设引擎名与地址 |

改用数据库引擎，不需要重新构建：

```bash
KXED__SEARCH__ENGINE=database cargo run --locked -p kxed-example-search
```

数据库引擎直接查业务表，relay 对它的写入什么也不做。PostgreSQL 需要把 `KXED__DATABASE__URL` 指向数据库，本示例已启用 `seaorm-postgres`。

改用 Elasticsearch，先在 `Cargo.toml` 的 `kxed` features 里加 `search-elasticsearch`，再运行：

```bash
KXED__SEARCH__ENGINE=elasticsearch \
KXED__SEARCH__ELASTICSEARCH__URL=http://127.0.0.1:9200 \
  cargo run --locked -p kxed-example-search
```

外部引擎保存自己的索引，已有数据第一次同步要调用一次 `Search::import`，或用 `SyncRelay::reindex` 建新索引后切换别名。各引擎的配置键见 [Search README](../../plugins/search/README.md)，同步的保证、重试和 dead letter 见 [SYNC.md](../../plugins/search/SYNC.md)。

内存引擎只在本进程保存索引。多进程部署时 `SearchPlugin` 拒绝以内存引擎启动，要换成数据库或外部引擎，并让各进程的 `database.url` 指向同一个数据库。

## 测试

```bash
cargo test --locked -p kxed-example-search
```

测试分别以内存引擎和数据库引擎启动完整应用，经 HTTP 写入、按分类过滤、删除、校验非法 `limit`，再重启进程，验证索引内容与业务表一致。
