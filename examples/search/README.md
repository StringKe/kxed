# 同步文章索引并执行全文检索

写入三篇文章。按关键词搜索，添加分类过滤，再删除文章，检查索引更新。

## 启动

在仓库根目录运行。启用 `task-sqlite` 以便调用 `begin_write()`。默认使用 `search.sqlite` 和内存索引，以下结果按空库计算。

```bash
cargo run --locked -p kxed-example-search --features kxed/task-sqlite
```

需要切换引擎时先停止原服务，参数见[搜索配置](../../crates/plugins/docs/SEARCH.md)。

| 引擎取值 | 适用场景 | 启动方式 |
| --- | --- | --- |
| `memory` | 单实例本地开发与调试（多实例集群下拒绝启动） | 默认配置 |
| `database` | 零外部检索组件。PostgreSQL 走 `to_tsvector`，MySQL 走 `MATCH ... AGAINST`，SQLite 走大小写不敏感匹配 | `KXED__SEARCH__ENGINE=database cargo run --locked -p kxed-example-search --features kxed/task-sqlite` |
| 外部引擎 | Elasticsearch、OpenSearch、ClickHouse、Meilisearch、Typesense 大规模分词与排序 | 在 `Cargo.toml` 启用对应 `search-*` feature，注入 `KXED__SEARCH__ENGINE` 与服务地址 |

## 验证

在另一个终端写入三篇文章，等待索引同步。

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

搜索 `rust` 应返回前两篇，加 `category=news` 后只剩第 1 篇。删除第 1 篇后再查应只剩第 2 篇。若仍有旧结果，稍后重试。`limit=5000` 应返回 400 `search_invalid_request`。

```bash
cargo test --locked -p kxed-example-search --features kxed/task-sqlite
```

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 入口和请求处理 | [main.rs](src/main.rs) · [handlers.rs](src/handlers.rs) |
| 模型与索引 | [article.rs](src/article.rs) · [catalog.rs](src/catalog.rs) · [migration.rs](src/migration.rs) |
| 测试 | [tests.rs](src/tests.rs) |
