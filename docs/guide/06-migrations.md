# 迁移

为 SQLite 笔记表编写迁移，回滚后重建，再用 `db seed` 插入两条数据。仅在可丢弃的本地数据库里练习。

## 创建工程与建表迁移

新建 `Cargo.toml`。

```toml
[package]
name = "guide-migrations"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["seaorm-sqlite", "seaorm-migration"] }
```

指定本地 SQLite 数据库文件（请把生成的 `notes.sqlite`、`-wal` 与 `-shm` 加入 `.gitignore`）。

新建 `config/database.toml`。

```toml
url = "sqlite://notes.sqlite?mode=rwc"
```

新建 `src/note.rs`。迁移的 `up` 建表，`down` 删表，名称按 `m<日期>_<序号>_<动作>` 递增。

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

## 编写初始数据脚本与启动入口

新建 `src/seed.rs`，写入样例笔记。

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

新建 `src/main.rs`。启动服务时自动执行迁移，测试数据要另跑 `db seed`。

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

## 验证

运行 `cargo run`，另开终端查看迁移状态。

```bash exec
cargo run -- migrate status
```

预期输出如下。

```text output
MIGRATION                      STATUS
m20261015_000001_create_notes  applied
```

确认连接的是示例库，再回滚最近一次迁移。这会删除 `notes` 表。

```bash exec
cargo run -- migrate down --force
```

预期输出如下。

```text output
MIGRATION
m20261015_000001_create_notes
```

重新建表。

```bash exec
cargo run -- migrate up
```

预期输出如下。

```text output
MIGRATION
m20261015_000001_create_notes
```

写入两条笔记。

```bash exec
cargo run -- db seed --force
```

预期输出如下。

```text output
SEEDER
DemoSeeder
```

读取数据。

```bash exec
curl --fail --silent http://127.0.0.1:8080/notes; echo
```

预期输出如下。

```text output
["Plan","Build"]
```

## 线上改表与多实例启动规则

- 已执行的迁移只追加新版本，避免修改 `seaql_migrations` 中已记录的迁移。
- 多实例共用同一个 `MigrationLock` 名称，确保一次只有一个实例[执行迁移](../../crates/plugins/docs/SEAORM.md#业务表迁移)。
- 单独运行命令不会自动迁移。空库先执行 `cargo run -- migrate up`。

## 第二个数据库

用 `migrate_of` 和 `seed_of` 注册第二个库，命令行用 `--connection` 指定名称，见[具名连接](../../crates/plugins/docs/SEAORM.md#具名连接的迁移与-seeder)。

```bash
cargo run -- migrate status --connection analytics
cargo run -- migrate up --connection analytics
cargo run -- db seed --connection analytics --force
```

## 演示数据

同一批 [Seeder](../../crates/plugins/docs/SEAORM.md#seeder) 共享写事务，任一失败则整批回滚。需反复执行时按唯一键判断是否已存在。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 空库直接跑 `db seed` 提示表不存在 | 单次运维子命令不会像常驻服务那样自动执行建表迁移 | 先跑一次 `cargo run -- migrate up`，或用 `cargo run -- migrate fresh --seed --force` |
| 第二次运行 `db seed` 返回 `409` `username_taken` | `migrate fresh` 保留了 `kxed_users` 系统表，脚本重复注册同名管理员 | 在 `Seeder` 内先调 `accounts.find_by_username("admin")` 判存后再注册 |
| 脚本执行 `migrate down` 或 `fresh` 以退出码 `64` 失败 | 会删表或回滚数据的破坏性命令在无交互终端要求显式确认 | 在命令后加上 `--force` |
| 找不到 `migrate` 子命令 | `Cargo.toml` 只开了数据库驱动，漏开了迁移特性 | 在 `kxed` 的 `features` 中补上 `"seaorm-migration"` |
