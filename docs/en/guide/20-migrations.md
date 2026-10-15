# Migrations and demo data

This page writes one migration and one Seeder for a notes table, and manages the schema and the demo data with the `migrate` and `db seed` commands.

## Write the code

Create `Cargo.toml` with the SQLite driver and the migration framework features:

```toml
[package]
name = "guide-migrations"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration"] }
```

Create `config/database.toml`:

```toml
url = "sqlite://notes.sqlite?mode=rwc"
```

Create `src/note.rs` with the entity and the create-table migration:

```rust
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::entity::prelude::*;
use kxed::plugins::seaorm::sea_orm::sea_query::Table;
use kxed::plugins::seaorm::sea_orm::{self, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateNotes)]
    }
}

struct CreateNotes;

impl MigrationName for CreateNotes {
    fn name(&self) -> &str {
        "m20261015_000001_create_notes"
    }
}

#[async_trait]
impl MigrationTrait for CreateNotes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(Entity)).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Entity).to_owned()).await
    }
}
```

Create `src/seed.rs` with the demo data:

```rust
use crate::note;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set};
use kxed::plugins::seaorm::{Seed, Seeder};
use kxed::prelude::*;

pub(crate) struct DemoSeeder;

impl Seeder for DemoSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let db = seed.db().await?;
        for title in ["Plan", "Build"] {
            let note = note::ActiveModel { title: Set(title.to_owned()), ..Default::default() };
            note.insert(db).await?;
        }
        Ok(())
    }
}
```

`src/main.rs`:

```rust
mod note;
mod seed;

use kxed::plugins::seaorm::sea_orm::{EntityTrait, QueryOrder};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

async fn titles(ctx: AppCtx) -> Result<Json<Vec<String>>, AppErr> {
    let db = ctx.db()?;
    let notes = note::Entity::find().order_by_asc(note::Column::Id).all(&*db).await?;
    Ok(Json(notes.into_iter().map(|note| note.title).collect()))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(
            SeaOrmPlugin::new()
                .migrate::<note::Migrator>(MigrationLock::new("notes.migrations"))
                .seed::<seed::DemoSeeder>(),
        )
        .routes(|router| {
            router.route("/notes", get(titles));
        })
        .run()
        .await
}
```

The serving process runs the migrations at startup and never runs seeders. Add `notes.sqlite` in the working directory and its `-wal` and `-shm` files to `.gitignore`.

## Verification

Start from a fresh `notes.sqlite`; the serving process has already created the table. Run the commands in the project directory, where they read the same database as the serving process:

```bash exec
cargo run -- migrate status
```

Expected output:

```text output
MIGRATION                      STATUS
m20261015_000001_create_notes  applied
```

`migrate down` rolls back the most recently applied migration. It is a destructive command: confirm once in a terminal, and pass `--force` in a script:

```bash exec
cargo run -- migrate down --force
```

Expected output:

```text output
MIGRATION
m20261015_000001_create_notes
```

Apply it again:

```bash exec
cargo run -- migrate up
```

Expected output:

```text output
MIGRATION
m20261015_000001_create_notes
```

Write the demo data; `db seed` also takes `--force`:

```bash exec
cargo run -- db seed --force
```

Expected output:

```text output
SEEDER
DemoSeeder
```

The serving process reads the two notes the seeder wrote:

```bash exec
curl --fail --silent http://127.0.0.1:8080/notes; echo
```

Expected output:

```text output
["Plan","Build"]
```

## Coming from Laravel

| Laravel | kxed |
|---|---|
| `php artisan make:migration`, `up` and `down` | a struct implementing `MigrationTrait`, listed in `Migrator::migrations()` |
| `php artisan migrate`, `migrate:status`, `migrate:rollback` | runs automatically at startup; by hand `cargo run -- migrate up`, `migrate status`, `migrate down` |
| `migrate:reset`, `migrate:refresh`, `migrate:fresh`, optionally with `--seed` | `cargo run -- migrate reset`, `migrate refresh`, `migrate fresh`, also with `--seed`; `fresh` leaves the framework tables prefixed `kxed_` alone |
| Seeders and `php artisan db:seed` | implement `Seeder`, register it with `SeaOrmPlugin::new().seed::<DemoSeeder>()`, run `cargo run -- db seed` |
| Model factories | `Factory` and `factory::<UserFactory>().count(50).create(&db)` behind the `testing` feature |
| `RefreshDatabase` | an in-memory SQLite database is new for every test; on PostgreSQL and MySQL `TestDatabase::create(&admin_url)` creates one database per test |

## Writing migrations

`Migrator` lists every migration. Each migration has a unique name, applied ones are recorded in the `seaql_migrations` table, and a restart does not run them again. Name a migration by hand with `MigrationName` as `m<date>_<sequence>_<action>`, so the order follows the names.

Change the schema by appending a new migration rather than editing a released one; write a `down` next to every `up`, since `migrate down` only rolls back migrations that implement `down`. When several processes start at the same time, only the process holding the migration lock `notes.migrations` runs migrations; how each database takes the lock is in [Business table migrations of the SeaORM plugin](../../../plugins/seaorm/README.md#业务表迁移). Command processes do not migrate on their own: on a new database start the service once or run `migrate up` first.

## Demo data

Write demo and development data as a `Seeder`: implement `async fn run(seed: &Seed<'_>)`, take the write transaction of the run with `seed.db().await?`, and register it with `SeaOrmPlugin::new().migrate::<Migrator>(lock).seed::<DemoSeeder>()`. `cargo run -- db seed` runs the seeders in registration order, and when one fails everything written in that run is rolled back; `cargo run -- migrate fresh --seed` drops the application tables, applies the migrations again and seeds, which suits a development database whose migrations were edited. A serving process never runs seeders.

`db seed` does not check whether it already ran, so a second run writes two more notes. A seeder that must be safe to rerun looks rows up by a unique key before writing; the rules are in [Seeder of the SeaORM plugin](../../../plugins/seaorm/README.md#seeder).

The `AuthPlugin::with_accounts()` accounts table `kxed_users` carries the `kxed_` prefix, so `migrate fresh` keeps it, and rerunning a seeder that registers accounts with `fresh --seed` gets 409 `username_taken`. Accounts are written through `ctx.accounts()?`, outside the `seed.db()` transaction; look the username up first and register only when it is missing:

```rust
use kxed::config::SecretString;
use kxed::plugins::seaorm::{Seed, Seeder};
use kxed::prelude::*;

pub(crate) struct AdminSeeder;

impl Seeder for AdminSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let accounts = seed.ctx().accounts()?;
        if accounts.find_by_username("admin").await?.is_none() {
            accounts.register("admin", SecretString::from("change this demo password")).await?;
        }
        Ok(())
    }
}
```

## Test data

Tests use the `testing` feature of `kxed`: `factory::<NoteFactory>().count(20).create(&db)` builds rows from `Factory::definition(n)`, where `n` is a sequence number that does not repeat within the process. An in-memory SQLite database is already new for every test; on PostgreSQL and MySQL `TestDatabase::create(&admin_url)` creates one database per test, you pass `database.url()` to the app under test as `database.url`, and dropping the value drops the database. Details are in [test data of the SeaORM plugin](../../../plugins/seaorm/README.md#测试数据).

With only `kxed` as a dependency, these items are at `kxed::plugins::seaorm::{SeaOrmPlugin, Seed, Seeder}` and `kxed::plugins::seaorm::testing::{factory, Factory, TestDatabase}`.

## Reference

- [Relational database](16-database.md): create, read, update and delete on the same table, with pagination, validation and authorization
- [SeaORM plugin](../../../plugins/seaorm/README.md): connection pool, health probe and business table migrations
- [Operations commands](09-commands.md): the `migrate` commands and `db seed`
