//! `migrate status/up/down`：注册了 `SeaOrmPlugin` 就出现，执行时使用 `SeaOrmPlugin::migrate` 登记的迁移。

use crate::{DatabaseCapability, SeaOrmMigrations, SeaOrmPlugin};
use kxed_core::command::{Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use sea_orm::DbErr;
use std::sync::Arc;

const NO_MIGRATOR: &str = "SeaOrmPlugin has no migrator; register it with SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(..))";

kxed_core::command_group!("migrate", "Run SeaORM migrations");

#[derive(Command)]
#[command(
    name = "migrate status",
    plugin = SeaOrmPlugin,
    about = "List every migration and its status without changing the database"
)]
pub struct MigrateStatus {}

impl Command for MigrateStatus {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let states = migrations(&ctx)?.status().await.map_err(failed)?;
        let mut table = Table::new(["migration", "status"]);
        for state in states {
            let status = if state.applied { "applied" } else { "pending" };
            table.push([Cell::from(state.name), Cell::from(status)]);
        }
        Ok(table.into())
    }
}

#[derive(Command)]
#[command(
    name = "migrate up",
    plugin = SeaOrmPlugin,
    about = "Apply pending migrations under the same lock as the automatic migration of a starting server"
)]
pub struct MigrateUp {
    #[arg(long, value_name = "N", range = 1.., help = "Only apply the N oldest pending migrations")]
    steps: Option<u32>,
}

impl Command for MigrateUp {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let names = migrations(&ctx)?.up(self.steps).await.map_err(failed)?;
        Ok(listed(names).empty("Nothing to migrate.").into())
    }
}

#[derive(Command)]
#[command(
    name = "migrate down",
    plugin = SeaOrmPlugin,
    destructive,
    about = "Roll back migrations, starting from the most recently applied one"
)]
pub struct MigrateDown {
    #[arg(long, value_name = "N", default = 1, range = 1.., help = "How many migrations to roll back")]
    steps: u32,
}

impl Command for MigrateDown {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        migrations(ctx).map(drop)
    }

    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let names = migrations(&ctx)?.down(self.steps).await.map_err(failed)?;
        Ok(listed(names).empty("Nothing to roll back.").into())
    }
}

/// 内存库上的迁移只落在命令进程自己的库里，`status` 读到的也只是这份空库，三条命令一并拒绝。
fn migrations(ctx: &AppCtx) -> Result<Arc<SeaOrmMigrations>, AppErr> {
    DatabaseCapability::require_shared(ctx)?;
    ctx.state::<SeaOrmMigrations>()
        .ok_or_else(|| AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, NO_MIGRATOR))
}

fn listed(names: Vec<String>) -> Table {
    names
        .into_iter()
        .fold(Table::new(["migration"]), |table, name| {
            table.row([Cell::from(name)])
        })
}

/// `DbErr` 的 Display 可能带连接串，原因按 `cause::warn` 的口径写进命令进程的 stderr 日志。
fn failed(error: DbErr) -> AppErr {
    crate::cause::warn("database migration failed", &error);
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "database migration failed; see the log for the cause",
    )
}
