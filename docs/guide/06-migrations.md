# 迁移

本篇为笔记表编写可回滚的建表迁移和初始化数据脚本 `DemoSeeder`。跑通后可以用 `migrate` 命令查看、回滚与重做表结构变更，并用 `db seed` 一键往开发库里填入测试数据。

```mermaid
flowchart LR
    boot["服务启动 / migrate up"] --> lock["MigrationLock 抢分布式锁"]
    lock --> up["按序执行未跑过的 Migration::up<br/>记入 seaql_migrations"]
    seed_cmd["手动执行 db seed"] --> txn["开启写事务运行 Seeder<br/>任一失败整批回滚"]
```

## 创建工程与建表迁移

先创建空工程并开启 SQLite 与迁移支持，新建 `Cargo.toml`：

```toml
[package]
name = "guide-migrations"
version = "0.0.15-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.15-alpha", features = ["seaorm-sqlite", "seaorm-migration"] }
```

指定本地 SQLite 数据库文件（请把生成的 `notes.sqlite`、`-wal` 与 `-shm` 加入 `.gitignore`）。

新建 `config/database.toml`：

```toml
url = "sqlite://notes.sqlite?mode=rwc"
```

接着定义 `notes` 表实体和建表迁移 `CreateNotes`。每条迁移都实现 `up`（执行变更）与 `down`（撤销变更），名称按 `m<日期>_<序号>_<动作>` 递增填写。新建 `src/note.rs`：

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

本地开发刚建好空表时，经常需要塞几条固定样例数据方便联调。实现 `Seeder` 即可编写初始化数据脚本，新建 `src/seed.rs`：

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

在入口把 `Migrator` 和 `DemoSeeder` 一起挂到 `SeaOrmPlugin` 上。服务进程启动时会自动跑完未执行的建表迁移，但**不会**自动执行 `DemoSeeder`，只有手动运行 `db seed` 命令时才会写入样例数据。新建 `src/main.rs`：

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

先在终端 1 运行 `cargo run` 启动服务（启动过程中已经自动创建了 `notes` 表），另开终端 2 查看当前迁移状态：

```bash exec
cargo run -- migrate status
```

预期输出：

```text output
MIGRATION                      STATUS
m20261015_000001_create_notes  applied
```

回滚最近一条迁移（会修改或删表的命令在非交互脚本里需加上 `--force`）：

```bash exec
cargo run -- migrate down --force
```

预期输出：

```text output
MIGRATION
m20261015_000001_create_notes
```

重新把待执行的迁移跑上去建好表：

```bash exec
cargo run -- migrate up
```

预期输出：

```text output
MIGRATION
m20261015_000001_create_notes
```

运行初始化脚本往表里写入两条样例笔记：

```bash exec
cargo run -- db seed --force
```

预期输出：

```text output
SEEDER
DemoSeeder
```

请求服务接口确认读到了刚写入的两条数据：

```bash exec
curl --fail --silent http://127.0.0.1:8080/notes; echo
```

预期输出：

```text output
["Plan","Build"]
```

## 常用操作速查

| 日常场景 | 做法与命令 |
| --- | --- |
| 新增建表或加列迁移 | 新写一个实现 `MigrationTrait` 的结构体，追加到 `Migrator::migrations()` 列表末尾 |
| 查看、执行、回滚单步迁移 | 服务启动会自动执行；命令行手动跑 `cargo run -- migrate status`、`migrate up`、`migrate down` |
| 本地开发推倒重建业务表 | `migrate reset`、`migrate refresh`、`migrate fresh`（后两条可加 `--seed` 顺带写入样例数据，`fresh` 会保留 `kxed_` 开头的系统表） |
| 写入本地联调样例数据 | 实现 `Seeder`，通过 `.seed::<DemoSeeder>()` 登记，手动运行 `cargo run -- db seed` |
| 单测里批量造几十条假数据 | 开启 `testing` feature，调用 `factory::<UserFactory>().count(50).create(&db)` |
| 每个测试用例用独立干净数据库 | SQLite 用内存库；PostgreSQL / MySQL 用 `TestDatabase::create(&admin_url)` |

## 线上改表与多实例启动规则

- **已上线的迁移只追加不修改**：跑过的迁移名称会记入数据库的 `seaql_migrations` 表，下次启动自动跳过。需要加字段或建索引时请新增一条迁移，不要直接改已经上线的旧迁移代码。
- **多实例同时启动自动加锁**：注册时传入的 `MigrationLock::new("notes.migrations")` 会在数据库上抢锁，多个容器同时启动时只有一个实例执行迁移，其余实例等它跑完再开放端口（见 [SeaORM plugin 的业务表迁移](../../crates/plugins/docs/SEAORM.md#业务表迁移)）。
- **子命令不会自动建表**：运行单次运维子命令时不会自动触发迁移，面对全新空库请先启动一次服务或先跑一遍 `cargo run -- migrate up`。

## 第二个数据库

如果应用在 `database.connections.analytics` 配置了第二个由自己管理表结构的数据库，在 `SeaOrmPlugin` 上链式调用 `.migrate_of::<AnalyticsMigrator>("analytics", lock)` 和 `.seed_of::<VisitSeeder>("analytics")` 即可（服务启动时会先迁移主库再迁移第二个库，各自独立记录 `seaql_migrations`）。命令行操作该库时加上 `--connection analytics`（连接名未配置时返回 `422` `database_connection_missing`，详见 [具名连接的迁移与 seeder](../../crates/plugins/docs/SEAORM.md#具名连接的迁移与-seeder)）：

```bash
cargo run -- migrate status --connection analytics
cargo run -- migrate up --connection analytics
cargo run -- db seed --connection analytics --force
```

## 演示数据

`Seeder` 通过 `seed.db().await?` 获取一个数据库写事务，如果注册了多个 seeder 且中途有一个报错，整批数据都会自动回滚。如果想支持反复运行 `db seed` 而不插入重复数据，可以在脚本里先按唯一字段查询再插入（见 [SeaORM plugin 的 Seeder](../../crates/plugins/docs/SEAORM.md#seeder)）。

> [!IMPORTANT]
> 使用内建账户体系 `AuthPlugin::with_accounts()` 时，账户存在 `kxed_users` 系统表里，`migrate fresh` 重建业务表时不会清空它（且 `ctx.accounts()?` 使用独立连接，不在 `seed.db()` 事务里）。因此在 seeder 里初始化默认管理员前，请先按用户名查一下是否已存在，避免第二次运行报 `409` `username_taken`。

先按用户名查找，不存在时再创建管理员账户：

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

## 自动化测试造数

在开发依赖或测试环境开启 `kxed` 的 `testing` feature 后，可以从 `kxed::plugins::seaorm::testing::{factory, Factory, TestDatabase}` 引入测试工具：

- **用 `Factory` 批量造数**：实现 `Factory::definition(n)`（`n` 为递增序号，方便拼出不重复的邮箱或标题）后，一行 `factory::<NoteFactory>().count(20).create(&db)` 就能往测试库插入 20 条记录。
- **每个测试独占临时库**：在 PostgreSQL 或 MySQL 上跑集成测试时，调 `TestDatabase::create(&admin_url)` 会自动创建一个随机名字的干净数据库，把 `database.url()` 传给被测应用，测试函数结束时自动删库清理（完整用法见 [SeaORM plugin 的测试数据](../../crates/plugins/docs/SEAORM.md#测试数据)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 空库直接跑 `db seed` 提示表不存在 | 单次运维子命令不会像常驻服务那样自动执行建表迁移 | 先跑一次 `cargo run -- migrate up`，或用 `cargo run -- migrate fresh --seed --force` |
| 第二次运行 `db seed` 返回 `409` `username_taken` | `migrate fresh` 保留了 `kxed_users` 系统表，脚本重复注册同名管理员 | 在 `Seeder` 内先调 `accounts.find_by_username("admin")` 判存后再注册 |
| 脚本执行 `migrate down` 或 `fresh` 以退出码 `64` 失败 | 会删表或回滚数据的破坏性命令在无交互终端要求显式确认 | 在命令后加上 `--force` |
| 找不到 `migrate` 子命令 | `Cargo.toml` 只开了数据库驱动，漏开了迁移特性 | 在 `kxed` 的 `features` 中补上 `"seaorm-migration"` |

## 参考

- [关系数据库](05-database.md)：在同一张表上实现分页查询、参数校验、多租户隔离与乐观锁
- [SeaORM plugin](../../crates/plugins/docs/SEAORM.md)：连接池配置、健康探测与多库迁移细则
- [运维命令](04-commands.md)：`migrate` 全套子命令与 `db seed` 参数说明
