# Search: full-text search

This page stores chat messages in a SQLite archive table and searches them by keyword and room through the Search plugin.

## Write the code

Create `Cargo.toml` with the SeaORM SQLite driver, the SeaORM migration framework and the Search features:

```toml
[package]
name = "guide-search"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration", "search"] }
```

`SeaOrmPlugin` connects to the business database at `database.url`.

Create `config/database.toml`:

```toml
url = "sqlite://chat.sqlite?mode=rwc"
```

`search.sync.enabled` is off by default. Once on, the plugin creates the outbox table and runs the relay in the background.

Create `config/search.toml`:

```toml
[sync]
enabled = true
```

Create `src/archive.rs`:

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

    /// `migrate down` only rolls back migrations that implement `down`; this one drops the table with its messages.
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

/// The business row and the outbox row commit in one transaction; a rollback discards the change record too.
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

/// Messages have no tenant, so `Scope::global()`; tenant data uses `Scope::tenant` and adds the tenant condition when reading rows back.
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

`src/main.rs`:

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

`App` registers two Plugins in order. `SeaOrmPlugin::migrate` runs `Migrator` before publishing the connection, and a failed migration fails startup. `SearchPlugin` builds the engine from `search.engine` and publishes the `Search` state, and `with_sync` tells the relay which entity the index name `messages` belongs to; `SearchPlugin` also creates the indexes of the entities registered there at startup. Add `chat.sqlite` in the working directory and its `-wal` and `-shm` files to `.gitignore`.

For tenant data, the value given to `Scope::tenant` comes only from the trusted identity, never from the path, the query string or the request body; the principle is in [SECURITY.md](../../../SECURITY.md#对象级授权与租户作用域):

- Correct: take `tenant: CurrentTenant` as a handler parameter and pass `Scope::tenant("tenant_id", tenant.as_str())`.
- Wrong: pass `Scope::tenant("tenant_id", query.tenant)`. Any signed-in user can search another tenant's documents by changing the query parameter, and the framework reports no error.

## Verification

Starting from a fresh `chat.sqlite`, write three messages:

```bash exec
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"alice","text":"Rust async runtime"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"dev","author":"bob","text":"rust error handling"}' http://127.0.0.1:8080/archive; echo
curl --fail -H 'content-type: application/json' -d '{"room":"lobby","author":"carol","text":"lunch at noon"}' http://127.0.0.1:8080/archive; echo
```

Expected output:

```text output
{"id":1}
{"id":2}
{"id":3}
```

Search by keyword, then add a room filter:

```bash exec
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust'; echo
curl --fail 'http://127.0.0.1:8080/archive/search?q=rust&room=lobby'; echo
```

Expected output; the database engine on SQLite orders by primary key:

```text output
{"total":2,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"},{"id":2,"room":"dev","author":"bob","text":"rust error handling"}]}
{"total":1,"items":[{"id":1,"room":"lobby","author":"alice","text":"Rust async runtime"}]}
```

## Why Search

`LIKE '%rust%'` on a business table has no relevance ranking and is slow on large data. The Search plugin hands searching to an engine while the authoritative data stays in the business table:

- At query time the engine returns ordered primary keys, and the rows are read back from the business table. Stale or deleted copies in the engine never reach users.
- Business code depends only on the `Search` handle; changing engines is a configuration change.
- On writes, the business row and a change record (outbox) commit in the same transaction. A background relay writes changes into the engine, and changes are not lost while the engine is temporarily unreachable.

This page uses the default `database` engine: it queries the business table directly, writes are searchable immediately, and on SQLite it does case-insensitive substring matching. With the database engine the relay writes nothing, but after switching to an external engine the same code is already recording changes.

## Parts of the archive module

- `entity` is the SeaORM entity `messages`.
- `Searchable` declares `text` as full-text searchable and `room` as filterable. Field names are both the keys of the document JSON and the column names of the business table. `document()` returns the document written to the engine; returning `None` removes the row from the index.
- `Migrator` is the migration list of the SeaORM migration framework. Every migration has a unique name, executed migrations are recorded in the `seaql_migrations` table and are not repeated on restart; later schema changes append a new migration instead of editing a released one.
- Business tables only need `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(..))`; no extra Plugin is written for migrations. When several processes start at the same time, only the process holding the migration lock runs the migrations, and the others see them recorded when they get the lock; on SQLite the lock is the write lock of an IMMEDIATE transaction, and on PostgreSQL, MySQL or TiDB the same line uses a database lock. Write a `down` next to every `up`: `./app migrate down` only rolls back migrations that implement `down`, see [Business table migrations of the SeaORM plugin](../../../plugins/seaorm/README.md#业务表迁移); [a test of the search example](../../../examples/search/src/tests.rs) rolls back a migration written the same way on SQLite, applies it again and checks that the table comes back with the same structure.
- Creating the index takes no code: `SearchPlugin` creates the index of every entity registered through `with_sync` at startup; when an external engine is temporarily unreachable startup still completes and `Search` creates the index before its first search or write. Call `Search::prepare::<M>()` before first use for an entity that is not registered. To change the type of a field that is already live, rename the index and import again as described in [Changing a field type](../../../plugins/search/SYNC.md#改字段类型).
- `archive` inserts a message and calls `record` to write the outbox in one transaction, and the `DbErr` that SeaORM returns converts into `AppErr` directly with `?`; `find` builds a `SearchRequest` and reads the rows back.

## Several processes and external engines

With several processes the database engine only requires every process to connect to the same database: the two processes of [Running several processes](10-cluster.md) open the same `chat.sqlite` in one directory, and across hosts it becomes PostgreSQL or MySQL, where PostgreSQL ranks relevance with `to_tsvector`. The memory engine keeps one copy per process, and `SearchPlugin` refuses to start at `N>1`.

To switch to an external engine such as Elasticsearch or OpenSearch, enable its feature and change `search.engine`; import existing data once with `Search::import`, as described in the [search example](../../../examples/search/README.md), and the configuration keys of each engine are in the [Search README](../../../plugins/search/README.md).

## Reference

- [Search README](../../../plugins/search/README.md): engines and configuration keys
- [search example](../../../examples/search/README.md): external engines, deletion sync and full import
- [SeaORM plugin](../../../plugins/seaorm/README.md): connections and business table migrations
