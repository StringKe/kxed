# search

围绕文章目录管理演示 SQL 权威表与全文检索引擎的可靠同步架构：增删操作在同一个数据库写事务中记录 outbox，检索时按引擎命中的有序主键回表构造结果，改一行环境变量即可切换检索引擎。

## 核心看点

- 为 SeaORM 实体实现 `Searchable`，声明全文分词字段（`title`、`body`）与精确过滤字段（`category`），权威数据只存一份在业务表。
- 创建与删除在 `db.begin_write()` 写事务内原子提交业务行与 `Search::record` / `Search::record_change`，引擎短暂宕机也不丢增量，同步机制见 [Search 同步](../../crates/plugins/docs/SEARCH-SYNC.md)。
- 查询结果一律从 SQL 表按序回填，引擎内尚未刷新的已删文档自动剔除并记入 `stale` 计数，杜绝脏数据外泄。
- 增删查均声明为带 REST 投影的 procedure，同时暴露 HTTP 路由与 `/_rpc` 端点；内存引擎模式下由 `CatalogPlugin` 在启动期自动执行 `Search::import` 全量回填。

```mermaid
flowchart LR
    write["POST /articles · DELETE /articles/{id}"] --> tx["SQLite 写事务<br/>articles 表 + search outbox"]
    tx --> relay["后台 SyncRelay"]
    relay --> engine["检索引擎<br/>memory / database / 外部引擎"]
    read["GET /articles/search"] --> engine
    engine --> hydrate["按有序主键回读 articles 表"]
```

## 本地运行

默认使用工作目录下的 `search.sqlite` 与进程内 `memory` 引擎，在仓库根目录启动并监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-search
```

无需改动业务代码即可切换检索引擎（各后端完整参数见 [Search README](../../crates/plugins/docs/SEARCH.md)）：

| 引擎取值 | 适用场景 | 启动方式 |
| --- | --- | --- |
| `memory` | 单实例本地开发与调试（多实例集群下拒绝启动） | 默认配置 |
| `database` | 零外部检索组件；PostgreSQL 走 `to_tsvector`，MySQL 走 `MATCH ... AGAINST`，SQLite 走大小写不敏感匹配 | `KXED__SEARCH__ENGINE=database cargo run --locked -p kxed-example-search` |
| 外部引擎 | Elasticsearch、OpenSearch、ClickHouse、Meilisearch、Typesense 大规模分词与排序 | 在 `Cargo.toml` 启用对应 `search-*` feature，注入 `KXED__SEARCH__ENGINE` 与服务地址 |

## 验证请求

另开终端写入三篇文章（返回 `201`），等待 1 秒让后台 relay 完成增量同步，再执行关键词检索、分类过滤、删除（返回 `204`）与越界参数校验：

```bash
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"title":"Rust async runtime","body":"tasks and wakers","category":"news"}' http://127.0.0.1:8080/articles; echo
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"title":"Rust error handling","body":"Result and the ? operator","category":"guide"}' http://127.0.0.1:8080/articles; echo
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"title":"Cooking pasta","body":"salt the water","category":"news"}' http://127.0.0.1:8080/articles; echo
sleep 1
curl --fail 'http://127.0.0.1:8080/articles/search?q=rust'; echo
curl --fail 'http://127.0.0.1:8080/articles/search?q=rust&category=news'; echo

curl --fail -X DELETE http://127.0.0.1:8080/articles/1
sleep 1
curl --fail 'http://127.0.0.1:8080/articles/search?q=rust'; echo
curl --silent 'http://127.0.0.1:8080/articles/search?q=rust&limit=5000'; echo
```

预期首次检索 `rust` 返回前两篇，叠加 `category=news` 仅返回第 1 篇；删除第 1 篇后复查仅剩第 2 篇；超上限的 `limit=5000` 返回 400 `search_invalid_request`。运行双引擎自动化测试：

```bash
cargo test --locked -p kxed-example-search
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 默认配置注入，组装 `SeaOrmPlugin`、`SearchPlugin`（含 `SyncRegistry`）与 `CatalogPlugin` |
| [src/article.rs](src/article.rs) | `articles` 实体与 `Searchable` 实现（索引 schema、主键提取与字段映射） |
| [src/handlers.rs](src/handlers.rs) | `articles.create`、`articles.remove`、`articles.search` 三个 procedure 及回表逻辑 |
| [src/catalog.rs](src/catalog.rs) | `memory` 引擎启动阶段从 SQLite 全量回填索引 |
| [src/migration.rs](src/migration.rs) | `articles` 建表迁移与跨进程迁移锁 |
| [src/tests.rs](src/tests.rs) | 覆盖 `memory` 与 `database` 引擎增删查、过滤及重启恢复的端到端测试 |
