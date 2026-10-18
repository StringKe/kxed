# Search：全文检索

本篇把聊天消息存进 SQLite 归档表，再经 Search plugin 按关键词和房间检索。

## 写代码

新建 `Cargo.toml`，打开 SeaORM 的 SQLite 驱动、SeaORM 迁移框架与 Search 三个 feature：

```toml
[package]
name = "guide-search"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search"] }
```

`SeaOrmPlugin` 按 `database.url` 连接业务数据库。

新建 `config/database.toml`：

```toml
url = "sqlite://chat.sqlite?mode=rwc"
```

`search.sync.enabled` 默认关闭，打开后 plugin 建 outbox 表并在后台运行 relay。

新建 `config/search.toml`：

```toml
[sync]
enabled = true
```

新建 `src/archive.rs`：

```rust
use kxed::plugins::search::{Filter, IndexSchema, Scope, SearchRequest, Searchable, Total};
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::sea_query::Table;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, DbErr, EntityTrait, Schema, Select,
};
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

pub(crate) mod entity {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "messages")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub room: String,
        pub author: String,
        pub text: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub(crate) use entity::Entity as Message;

impl Searchable for Message {
    const INDEX: &'static str = "messages";
    type Doc = Value;

    fn key(model: &entity::Model) -> String {
        model.id.to_string()
    }

    fn document(model: &entity::Model) -> Option<Value> {
        Some(json!({
            "id": model.id,
            "room": model.room,
            "author": model.author,
            "text": model.text,
        }))
    }

    fn schema() -> IndexSchema {
        IndexSchema::of::<Message>(Self::INDEX)
            .searchable(["text"])
            .filterable(["room"])
    }

    fn visible() -> Select<Message> {
        Message::find()
    }
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateMessages)]
    }
}

struct CreateMessages;

impl MigrationName for CreateMessages {
    fn name(&self) -> &str {
        "m20261007_000001_create_messages"
    }
}

#[async_trait]
impl MigrationTrait for CreateMessages {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(Message)).await
    }

    /// `migrate down` 只回滚实现了 `down` 的迁移；这里连同表里的消息一起删除。
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Message).to_owned()).await
    }
}

#[derive(Deserialize)]
pub(crate) struct NewMessage {
    room: String,
    author: String,
    text: String,
}

#[derive(Serialize)]
pub(crate) struct Archived {
    id: i64,
}

/// 业务行与 outbox 行在同一事务提交，事务回滚时变更记录一起回滚。
pub(crate) async fn archive(
    ctx: AppCtx,
    Json(input): Json<NewMessage>,
) -> Result<(StatusCode, Json<Archived>), AppErr> {
    let db = ctx.db()?;
    let search = ctx.search()?;
    let txn = db.begin_write().await?;
    let model = entity::ActiveModel {
        room: Set(input.room),
        author: Set(input.author),
        text: Set(input.text),
        ..Default::default()
    }
    .insert(&txn)
    .await?;
    search.record::<Message, _>(&txn, &model).await?;
    txn.commit().await?;
    Ok((StatusCode::CREATED, Json(Archived { id: model.id })))
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    room: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Hit {
    id: i64,
    room: String,
    author: String,
    text: String,
}

#[derive(Serialize)]
pub(crate) struct Hits {
    total: Option<u64>,
    items: Vec<Hit>,
}

/// 消息不分租户，所以用 `Scope::global()`；分租户的数据用 `Scope::tenant`，回表时叠加租户条件。
pub(crate) async fn find(
    ctx: AppCtx,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Hits>, AppErr> {
    let search = ctx.search()?;
    let mut request = SearchRequest::new(Scope::global()).text(query.q);
    if let Some(room) = query.room {
        request = request.filter(Filter::eq("room", room));
    }
    let page = search.search::<Message>(request).await?;
    let total = match page.total {
        Total::Exact(count) => Some(count),
        Total::AtLeast(_) | Total::Unknown => None,
    };
    let items = page
        .models
        .into_iter()
        .map(|model| Hit {
            id: model.id,
            room: model.room,
            author: model.author,
            text: model.text,
        })
        .collect();
    Ok(Json(Hits { total, items }))
}
```

`src/main.rs`：

```rust
mod archive;

use kxed::plugins::search::sync::SyncRegistry;
use kxed::plugins::search::SearchPlugin;
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<archive::Migrator>(MigrationLock::new("chat.migrations")))
        .plugin(SearchPlugin::new().with_sync(SyncRegistry::new().register::<archive::Message>()))
        .routes(|router| {
            router
                .route("/archive", post(archive::archive))
                .route("/archive/search", get(archive::find));
        })
        .run()
        .await
}
```

`App` 依次注册两个 Plugin。`SeaOrmPlugin::migrate` 在发布连接之前执行 `Migrator`，迁移失败即启动失败。`SearchPlugin` 按 `search.engine` 建引擎并发布 `Search` state，`with_sync` 告诉 relay 索引名 `messages` 对应哪个实体，`SearchPlugin` 启动时也按它登记的实体建好索引。工作目录里的 `chat.sqlite` 及其 `-wal`、`-shm` 文件加进 `.gitignore`。

分租户的数据，`Scope::tenant` 的租户值只取自可信身份，不取路径、查询串或请求体，原则见 [SECURITY.md](../../SECURITY.md#对象级授权与租户作用域)：

- 正确：handler 参数写 `tenant: CurrentTenant`，传 `Scope::tenant("tenant_id", tenant.as_str())`。
- 错误：传 `Scope::tenant("tenant_id", query.tenant)`。任何登录用户改查询参数就能检索其他租户的文档，框架不会报错。

## 验证

从一个新的 `chat.sqlite` 开始，写入三条消息：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"alice","text":"Rust async runtime"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"dev","author":"bob","text":"rust error handling"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"carol","text":"lunch at noon"}' http://127.0.0.1:8080/archive; echo
```

预期输出：

```text output
{"id":1}
{"id":2}
{"id":3}
```

按关键词检索，再加上房间过滤：

```bash exec
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust'; echo
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust&room=lobby'; echo
```

预期输出，SQLite 上的数据库引擎按主键排序：

```text output
{"total":2,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"},{"id":2,"room":"dev","author":"bob","text":"rust error handling"}]}
{"total":1,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"}]}
```

## 为什么用 Search

在业务表上写 `LIKE '%rust%'` 没有相关度排序，数据量大时也慢。Search plugin 把检索交给引擎，权威数据仍在业务表：

- 查询时引擎给出有序的主键，再回业务表取行。引擎里过期或已删除的副本不会返回给用户。
- 业务代码只依赖 `Search` 句柄，换引擎只改配置。
- 写入时业务行和一条变更记录（outbox）在同一事务提交。后台 relay 把变更写进引擎，引擎暂时不可达也不会丢变更。

本篇的引擎用默认的 `database`：它直接查业务表，写入后立即能搜到，SQLite 上是不区分大小写的子串匹配。数据库引擎下 relay 不写任何东西，但换成外部引擎时，同一份代码已经在记录变更。

## 归档模块的组成

- `entity` 是 SeaORM 实体 `messages`。
- `Searchable` 声明 `text` 可全文检索、`room` 可过滤。字段名同时是文档 JSON 的键和业务表的列名。`document()` 返回写进引擎的文档，返回 `None` 时这一行从索引删除。
- `Migrator` 是 SeaORM 迁移框架的迁移清单。每个迁移有唯一名字，已执行的记在 `seaql_migrations` 表里，重复启动不重做；以后改表结构时追加新迁移，不改已发布的迁移。
- 建业务表只写 `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(..))`，不需要为迁移另写 Plugin。多个进程同时启动时，只有取得迁移锁的进程执行迁移，其余进程拿到锁时看到迁移已记录；SQLite 上的锁是 IMMEDIATE 事务的写锁，换成 PostgreSQL、MySQL 或 TiDB 时同一行代码改用数据库锁。每条迁移照着 `up` 写出 `down`，`./app migrate down` 只回滚实现了 `down` 的迁移，见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)；[search 示例的用例](../../examples/search/src/tests.rs) 在 SQLite 上先回滚再重新执行同样写法的迁移，核对表按原结构重建。
- 建索引不需要写代码：`with_sync` 登记过的实体由 `SearchPlugin` 在启动时建好；外部引擎暂时不可达时启动照常完成，`Search` 在首次检索或写入前补建。没有登记的实体在首次使用前调用 `Search::prepare::<M>()`。改已上线字段的类型时按 [改字段类型](../../plugins/search/SYNC.md#改字段类型) 换索引名再导入。
- `archive` 在一个事务里插入消息并调用 `record` 写 outbox，SeaORM 返回的 `DbErr` 直接用 `?` 转成 `AppErr`；`find` 组装 `SearchRequest` 并回表取行。

## 多进程与外部引擎

多进程时数据库引擎只要求各进程连同一个数据库：[跑多进程](10-cluster.md)的两个进程在同一目录下打开同一个 `chat.sqlite`，跨主机换成 PostgreSQL 或 MySQL，PostgreSQL 用 `to_tsvector` 排相关度。内存引擎每个进程一份，`N>1` 时 `SearchPlugin` 拒绝启动。

换 Elasticsearch、OpenSearch 这类外部引擎时启用对应 feature、改 `search.engine`，已有数据先用 `Search::import` 导入一次，步骤见 [search 示例](../../examples/search/README.md)，各引擎的配置键见 [Search README](../../plugins/search/README.md)。

## 参考

- [Search README](../../plugins/search/README.md)：引擎与配置键
- [search 示例](../../examples/search/README.md)：外部引擎、删除同步与全量导入
- [SeaORM plugin](../../plugins/seaorm/README.md)：连接与业务表迁移
