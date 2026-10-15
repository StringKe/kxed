# 迁移与演示数据

本篇给笔记表写一条迁移和一个 Seeder，用 `migrate` 与 `db seed` 命令管理表结构和演示数据。

## 写代码

新建 `Cargo.toml`，打开 SQLite 驱动与迁移框架两个 feature：

```toml
[package]
name = "guide-migrations"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["seaorm-sqlite", "seaorm-migration"] }
```

新建 `config/database.toml`：

```toml
url = "sqlite://notes.sqlite?mode=rwc"
```

新建 `src/note.rs`，写实体和建表迁移：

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

新建 `src/seed.rs`，写演示数据：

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

`src/main.rs`：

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

服务进程启动时执行迁移，不执行 seeder。工作目录里的 `notes.sqlite` 及其 `-wal`、`-shm` 文件加进 `.gitignore`。

## 验证

从一个新的 `notes.sqlite` 开始，服务进程已经建好表。命令在项目目录里运行，与服务进程读同一个库：

```bash exec
cargo run -- migrate status
```

预期输出：

```text output
MIGRATION                      STATUS
m20261015_000001_create_notes  applied
```

`migrate down` 回滚最近执行的一条迁移，它是破坏性命令，终端里运行时确认一次，脚本里带 `--force`：

```bash exec
cargo run -- migrate down --force
```

预期输出：

```text output
MIGRATION
m20261015_000001_create_notes
```

再执行回去：

```bash exec
cargo run -- migrate up
```

预期输出：

```text output
MIGRATION
m20261015_000001_create_notes
```

写入演示数据，`db seed` 同样带 `--force`：

```bash exec
cargo run -- db seed --force
```

预期输出：

```text output
SEEDER
DemoSeeder
```

服务进程读到 seeder 写入的两条：

```bash exec
curl --fail --silent http://127.0.0.1:8080/notes; echo
```

预期输出：

```text output
["Plan","Build"]
```

## 对照 Laravel

| Laravel | kxed |
|---|---|
| `php artisan make:migration`，`up` 与 `down` | 实现 `MigrationTrait` 的 struct，登记进 `Migrator::migrations()` |
| `php artisan migrate`、`migrate:status`、`migrate:rollback` | 启动时自动执行；手动运行 `cargo run -- migrate up`、`migrate status`、`migrate down` |
| `migrate:reset`、`migrate:refresh`、`migrate:fresh`，可带 `--seed` | `cargo run -- migrate reset`、`migrate refresh`、`migrate fresh`，同样可带 `--seed`；`fresh` 不动 `kxed_` 前缀的框架表 |
| Seeder 与 `php artisan db:seed` | 实现 `Seeder`，注册时 `SeaOrmPlugin::new().seed::<DemoSeeder>()`，运行 `cargo run -- db seed` |
| Model Factory | `testing` feature 下的 `Factory` 与 `factory::<UserFactory>().count(50).create(&db)` |
| `RefreshDatabase` | SQLite 内存库每个测试一个新库；PostgreSQL 与 MySQL 用 `TestDatabase::create(&admin_url)` 每个测试建一个库 |

## 迁移的写法

`Migrator` 列出全部迁移，每条迁移有唯一名字，已执行的记在 `seaql_migrations` 表里，重复启动不重做。迁移名手写 `MigrationName`，按 `m<日期>_<序号>_<动作>` 命名，顺序与名字一致。

改表结构时追加新迁移，不改已发布的迁移；每条 `up` 都照着写出 `down`，`migrate down` 只回滚实现了 `down` 的迁移。多个进程同时启动时，只有取得迁移锁 `notes.migrations` 的进程执行迁移，各数据库的取锁方式见 [SeaORM plugin 的业务表迁移](../../plugins/seaorm/README.md#业务表迁移)。命令进程不自动迁移，新库上先启动一次服务或运行 `migrate up`。

## 演示数据

演示与开发数据写成 `Seeder`：实现 `async fn run(seed: &Seed<'_>)`，用 `seed.db().await?` 取这次运行的写事务，注册时写 `SeaOrmPlugin::new().migrate::<Migrator>(lock).seed::<DemoSeeder>()`。`cargo run -- db seed` 按登记顺序执行，任一 seeder 失败时这次运行写的数据全部回滚；`cargo run -- migrate fresh --seed` 删掉业务表、重跑迁移再播种，适合改过迁移的开发库。服务进程启动时不执行 seeder。

`db seed` 不判断是否已经写过，再运行一次会再写两条。要能重复运行时在 seeder 里按唯一键先查后写，规则见 [SeaORM plugin 的 Seeder](../../plugins/seaorm/README.md#seeder)。

`AuthPlugin::with_accounts()` 的账户表 `kxed_users` 带 `kxed_` 前缀，`migrate fresh` 不清空它，`fresh --seed` 重跑注册账户的 seeder 会得到 409 `username_taken`。账户经 `ctx.accounts()?` 写入，不在 `seed.db()` 的事务里，先按用户名查找，没有时再注册：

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

## 测试数据

测试里用 `kxed` 的 `testing` feature：`factory::<NoteFactory>().count(20).create(&db)` 按 `Factory::definition(n)` 造数据，`n` 是进程内不重复的序号。SQLite 内存库下每个测试本来就是一个新库；PostgreSQL 与 MySQL 上用 `TestDatabase::create(&admin_url)` 给每个测试建一个库，把 `database.url()` 作为 `database.url` 交给被测应用，值被丢弃时删库。细节见 [SeaORM plugin 的测试数据](../../plugins/seaorm/README.md#测试数据)。

只依赖 `kxed` 时这几项的路径是 `kxed::plugins::seaorm::{SeaOrmPlugin, Seed, Seeder}` 与 `kxed::plugins::seaorm::testing::{factory, Factory, TestDatabase}`。

## 参考

- [关系数据库](16-database.md)：同一张表上的增删改查、分页、校验与授权
- [SeaORM plugin](../../plugins/seaorm/README.md)：连接池、健康探测与业务表迁移
- [运维命令](09-commands.md)：`migrate` 各命令与 `db seed`
