# 全文检索

在 SQLite 中存储聊天消息，按关键词检索，再用房间名缩小范围。

## 配置数据库与索引自动同步

新建 `Cargo.toml`。

```toml
[package]
name = "guide-search"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["seaorm-sqlite", "seaorm-migration", "task-sqlite", "search"] }
```

指定本地 SQLite 数据库文件。把运行生成的 `chat.sqlite`、`-wal` 与 `-shm` 加入 `.gitignore`。

新建 `config/database.toml`。

```toml
url = "sqlite://chat.sqlite?mode=rwc"
```

新建 `config/search.toml`，开启后台同步。

```toml
[sync]
enabled = true
```

## 声明可搜索字段并编写读写接口

对 `text` 做全文搜索，`room` 只做精确匹配。把消息和索引变更写进同一事务，失败时一起回滚。

新建 `src/archive.rs`。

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

/// 业务行与同步队列记录在同一笔写事务内提交，避免一边成功一边丢失。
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
    search.record::<Message>(&txn, &model).await?;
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

## 注册同步实体并启动服务

新建 `src/main.rs`。先建表，再把 `Message` 注册到 `SyncRegistry`。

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

本例所有房间共用 `Scope::global()`。多租户应用要从认证上下文读取租户并传给 `Scope::tenant`。如果直接用客户端提交的租户 ID，用户改一下 ID 就能搜到别的租户的数据。

## 验证

在空库中运行 `cargo run`，另开终端写入三条消息。

```bash exec
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"alice","text":"Rust async runtime"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"dev","author":"bob","text":"rust error handling"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"carol","text":"lunch at noon"}' http://127.0.0.1:8080/archive; echo
```

预期输出如下。

```text output
{"id":1}
{"id":2}
{"id":3}
```

接着分别测试全房间搜关键词 `rust`，以及加上 `room=lobby` 房间过滤条件：

```bash exec
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust'; echo
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust&room=lobby'; echo
```

搜索 `rust` 应命中两条。增加 `room=lobby` 后只保留第 1 条。

```text output
{"total":2,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"},{"id":2,"room":"dev","author":"bob","text":"rust error handling"}]}
{"total":1,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"}]}
```

把房间改为没有匹配消息的 `support`。成功返回空列表说明过滤条件生效。若接口返回错误，先查请求和后端状态。

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/archive/search?q=rust&room=support'; echo
```

```text output
{"total":0,"items":[]}
```

示例只在 `Total::Exact` 时填写 `total`。如果换用只提供下界或无法估算数量的搜索引擎，`total` 会是 `null`，页面仍应展示已返回的 `items`。

## 区分数据写入和索引可见

新消息能按主键查到，却暂时搜不到时，先确认搜索条件和房间限制。再用 `./app search status` 看同步进度，用 `./app search dead list` 看失败项。修复原始错误后按[索引同步](../../crates/plugins/docs/SEARCH-SYNC.md)重放，避免重复插入业务消息。

## 扩容多实例与切换外部搜索引擎

多实例要使用共享数据库或外部引擎。内存引擎只支持单实例。
启用对应 feature，修改 `search.engine` 后，调用 `Search::import` 导入已有数据。
索引字段类型变更见[重建索引](../../crates/plugins/docs/SEARCH-SYNC.md#改字段类型)。完整工程见[文章搜索](../../examples/search/README.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 新写入的记录一直搜不到 | 忘了开 `search.sync.enabled = true`，或写库后漏调了 `search.record::<M>(&txn, &model)` | 核对 `config/search.toml` 同步开关，运行 `cargo run -- search status` 查看待同步积压与死信 |
| 加 `Filter::eq` 筛选时报字段不支持过滤 | 该字段未在 `Searchable::schema()` 的 `.filterable([..])` 列表中声明 | 把需要精确过滤的列名加入 `.filterable(["room"])` 并重建索引 |
| SQLite 并发归档偶发锁冲突 | 用 `db.begin()` 开启了延迟事务，同时写业务表与待同步记录表时锁升级冲突 | 统一使用 `db.begin_write().await?` 开启立即写事务 |
| 多实例启动拒绝内存搜索后端 | 集群模式下单机内存索引无法跨实例共享 | 保持默认的 `database` 后端，或切换为共享的 Elasticsearch / OpenSearch |
