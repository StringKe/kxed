//! `db seed`：注册了 `SeaOrmPlugin` 就出现，执行 `SeaOrmPlugin::seed` 登记的 seeder。

use super::Seeders;
use crate::{DatabaseCapability, SeaOrmPlugin};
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
}

impl Command for DbSeed {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        seeders(ctx)?.select(self.class.as_deref()).map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let names = seeders(ctx)?.run(ctx, self.class.as_deref()).await?;
        Ok(seeded(names).into())
    }
}

/// 内存库上写进去的数据随命令进程一起消失，与 `migrate` 命令同样拒绝。
pub(crate) fn seeders(ctx: &AppCtx) -> Result<Arc<Seeders>, AppErr> {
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
