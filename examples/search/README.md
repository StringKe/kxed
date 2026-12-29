# 同步文章索引并执行全文检索

写入三篇文章。按关键词搜索，添加分类过滤，再删除文章，检查索引更新。

写法见[全文检索教程](../../docs/guide/09-search.md)和[检索手册](../../crates/plugins/docs/SEARCH.md)。

## 启动

在仓库根目录运行。[示例清单](Cargo.toml)已启用示例调用 `begin_write()` 所需的 `task-sqlite`，下面命令里的 `--features kxed/task-sqlite` 可以省略。默认业务库是当前目录的 `search.sqlite`，每次启动会从已有文章重建内存索引。下面使用临时空库，避免误删之前的文章。

```bash
demo_dir="$(mktemp -d)"
KXED__DATABASE__URL="sqlite://$demo_dir/search.sqlite?mode=rwc" \
  cargo run --locked -p kxed-example-search --features kxed/task-sqlite
```

需要切换引擎时先停止原服务。若要复用上面的测试文章，在新命令上加同一个 `KXED__DATABASE__URL`。引擎参数见[搜索配置](../../crates/plugins/docs/SEARCH.md)。

| 引擎取值 | 适用场景 | 启动方式 |
| --- | --- | --- |
| `memory` | 单实例本地开发与调试（多实例集群下拒绝启动） | 默认配置 |
| `database` | 零外部检索组件。PostgreSQL 走 `to_tsvector`，MySQL 走 `MATCH ... AGAINST`，SQLite 走大小写不敏感匹配 | `KXED__SEARCH__ENGINE=database cargo run --locked -p kxed-example-search --features kxed/task-sqlite` |
| 外部引擎 | Elasticsearch、OpenSearch、Meilisearch、Typesense | 额外启用对应的 `kxed/search-elasticsearch`、`kxed/search-opensearch`、`kxed/search-meilisearch` 或 `kxed/search-typesense`，配置引擎与服务地址 |
| `clickhouse` | 使用 ClickHouse 检索 | 额外启用 `kxed/analytics-clickhouse`，配置 `search.clickhouse.url` 和目标数据库 |

[示例清单](Cargo.toml)已启用 SQLite 与 PostgreSQL 驱动。若改接 MySQL，还需启用 `kxed/seaorm-mysql` 和对应的 SQL 事务支持。同步服务默认开启。只有内存引擎由 [CatalogPlugin](src/catalog.rs) 在启动时全量导入，切换外部引擎后按[同步说明](../../crates/plugins/docs/SEARCH-SYNC.md)导入存量数据。

## 验证

在另一个终端写入三篇文章，记录返回的 ID。`201` 表示文章与索引变更记录已经一起提交，后台任务随后更新索引。

```bash
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"title":"Rust async runtime","body":"tasks and wakers","category":"news"}' http://127.0.0.1:8080/articles; echo
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"title":"Rust error handling","body":"Result and the ? operator","category":"guide"}' http://127.0.0.1:8080/articles; echo
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"title":"Cooking pasta","body":"salt the water","category":"news"}' http://127.0.0.1:8080/articles; echo
```

重复第一条查询直到找到两篇 Rust 文章，再按分类过滤。

```bash
curl --fail 'http://127.0.0.1:8080/articles/search?q=rust'; echo
curl --fail 'http://127.0.0.1:8080/articles/search?q=rust&category=news'; echo
```

确认第一篇文章的 ID 为 1，再删除它。若复用旧库，请替换为刚写入的 ID。

```bash
curl --fail -i -X DELETE http://127.0.0.1:8080/articles/1
curl --fail 'http://127.0.0.1:8080/articles/search?q=rust'; echo
curl --silent 'http://127.0.0.1:8080/articles/search?q=rust&limit=5000'; echo
```

搜索 `rust` 应返回前两篇，加 `category=news` 后只剩第 1 篇。删除第 1 篇后再查应只剩第 2 篇。删除成功返回 204，重复删除返回 404 `article_not_found`。`limit=5000` 应返回 400 `search_invalid_request`。

结果中的 `items` 按检索顺序从业务表读取，`stale` 统计索引命中但无法取回的记录。删除后若仍有旧命中，稍后重查，等 `stale` 归零。只有引擎给出精确数量时 `total` 才有数值。这个目录使用 `Scope::global()`，查询面向所有人。分租户数据要改用 `Scope::tenant` 并在业务查询中限制访问。

```bash
cargo test --locked -p kxed-example-search --features kxed/task-sqlite
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 入口和请求处理 | [main.rs](src/main.rs) · [handlers.rs](src/handlers.rs) |
| 模型与索引 | [article.rs](src/article.rs) · [catalog.rs](src/catalog.rs) · [migration.rs](src/migration.rs) |
| 测试 | [tests.rs](src/tests.rs) |
