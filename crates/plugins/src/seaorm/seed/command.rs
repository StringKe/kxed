//! `db seed`：注册了 `SeaOrmPlugin` 就出现，执行 `SeaOrmPlugin::seed` 登记的 seeder。

use super::Seeders;
use crate::seaorm::{DatabaseCapability, SeaOrmPlugin};
use kxed_core::command::{Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

kxed_core::command_group!("db", "Seed the database and re-encrypt encrypted columns");

#[derive(Command)]
#[command(
    name = "db seed",
    owners = [SeaOrmPlugin],
    destructive,
    about = "Run the seeders registered with SeaOrmPlugin::seed",
    long_about = "Seeders run in registration order and share one write transaction, opened by the first Seed::db call: when a seeder fails, everything written through it is rolled back and the remaining seeders do not run. A serving process never runs seeders."
)]
pub struct DbSeed {
    #[arg(
        long,
        value_name = "NAME",
        help = "Only run the seeder with this type name"
    )]
    class: Option<String>,
    #[arg(
        long,
        value_name = "NAME",
        help = "Seed the database.connections.<NAME> database instead of the main one"
    )]
    connection: Option<String>,
    #[arg(help = "Preview seeders that would run without modifying the database")]
    dry_run: bool,
}

impl Command for DbSeed {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        let connection = self.connection.as_deref();
        seeders(ctx, connection)?
            .select(self.class.as_deref())
            .map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let seeders = seeders(ctx, self.connection.as_deref())?;
        if self.dry_run {
            let names = seeders.select_names(self.class.as_deref())?;
            return Ok(planned(names).into());
        }
        let names = seeders.run(ctx, self.class.as_deref()).await?;
        Ok(seeded(names).into())
    }
}

/// 内存库上写进去的数据随命令进程一起消失，与 `migrate` 命令同样拒绝；`connection` 为 `None` 时是主连接。
pub(crate) fn seeders(ctx: &AppCtx, connection: Option<&str>) -> Result<Arc<Seeders>, AppErr> {
    if let Some(name) = connection {
        return crate::seaorm::connection::named_ops::seeders_of(ctx, name);
    }
    DatabaseCapability::require_shared(ctx)?;
    ctx.require_state::<Seeders>()
}

pub(crate) fn seeded(names: Vec<&'static str>) -> Table {
    names
        .into_iter()
        .fold(Table::new(["seeder"]), |table, name| {
            table.row([Cell::from(name)])
        })
}

fn planned(names: Vec<&'static str>) -> Table {
    names
        .into_iter()
        .fold(Table::new(["action", "seeder"]), |table, name| {
            table.row([Cell::from("would_seed"), Cell::from(name)])
        })
        .note("dry-run: no seeders were executed")
}
