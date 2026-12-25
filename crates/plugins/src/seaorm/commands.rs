//! `migrate status/up/down/reset/refresh/fresh`：注册了 `SeaOrmPlugin` 就出现，执行时使用 `SeaOrmPlugin::migrate` 登记的迁移。

use crate::seaorm::{DatabaseCapability, RollbackError, SeaOrmMigrations, SeaOrmPlugin, dry_run};
use kxed_core::command::{Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use sea_orm::DbErr;
use std::sync::Arc;

const NO_MIGRATOR: &str = "SeaOrmPlugin has no migrator; register it with SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new(..))";

pub(crate) const NO_MIGRATOR_CODE: &str = "migration_not_registered";

/// `migrate down` 遇到没有实现 `down` 的迁移时 `AppErr` 的 code。
pub(super) const NO_DOWN_CODE: &str = "migration_no_down";

const STATE_UNKNOWN: &str = "; the migration status could not be read afterwards, so which migrations stayed rolled back is unknown: run `migrate status` before running this again";

kxed_core::command_group!("migrate", "Run SeaORM migrations");

#[derive(Command)]
#[command(
    name = "migrate status",
    owners = [SeaOrmPlugin],
    about = "List every migration and its status without changing the database"
)]
pub struct MigrateStatus {
    #[arg(long, value_name = "NAME", help = "Run on database.connections.<NAME>")]
    connection: Option<String>,
}

impl Command for MigrateStatus {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let migrations = migrations(ctx, self.connection.as_deref())?;
        let states = migrations.status().await.map_err(failed)?;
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
    owners = [SeaOrmPlugin],
    about = "Apply pending migrations under the same lock as the automatic migration of a starting server"
)]
pub struct MigrateUp {
    #[arg(long, value_name = "N", range = 1.., help = "Only apply the N oldest pending migrations")]
    steps: Option<u32>,
    #[arg(long, value_name = "NAME", help = "Run on database.connections.<NAME>")]
    connection: Option<String>,
    #[arg(help = "Preview pending migrations without modifying the database")]
    dry_run: bool,
}

impl Command for MigrateUp {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let migrations = migrations(ctx, self.connection.as_deref())?;
        if self.dry_run {
            return dry_run::migrate_up(&migrations, self.steps).await;
        }
        let names = migrations.up(self.steps).await.map_err(failed)?;
        Ok(listed(names).empty("Nothing to migrate.").into())
    }
}

#[derive(Command)]
#[command(
    name = "migrate down",
    owners = [SeaOrmPlugin],
    destructive,
    about = "Roll back migrations, starting from the most recently applied one",
    long_about = "Only a migration that implements MigrationTrait::down can be rolled back; one without it stops the command with an error that names it. PostgreSQL and SQLite undo the whole run when a migration fails. MySQL and TiDB commit each DDL statement, so the migrations rolled back before the failure stay rolled back and the command lists them before the error."
)]
pub struct MigrateDown {
    #[arg(long, value_name = "N", default = 1, range = 1.., help = "How many migrations to roll back")]
    steps: u32,
    #[arg(long, value_name = "NAME", help = "Run on database.connections.<NAME>")]
    connection: Option<String>,
    #[arg(help = "Preview migrations that would be rolled back without modifying the database")]
    dry_run: bool,
}

impl Command for MigrateDown {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        migrations(ctx, self.connection.as_deref()).map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let migrations = migrations(ctx, self.connection.as_deref())?;
        if self.dry_run {
            return dry_run::migrate_down(&migrations, self.steps).await;
        }
        match migrations.down(self.steps).await {
            Ok(names) => Ok(listed(names).empty("Nothing to roll back.").into()),
            Err(failure) => interrupted(failure),
        }
    }
}

#[derive(Command)]
#[command(
    name = "migrate reset",
    owners = [SeaOrmPlugin],
    destructive,
    about = "Roll back every applied migration",
    long_about = "The same as migrate down with a step count that covers every applied migration: each one needs MigrationTrait::down, and a failure is reported the same way."
)]
pub struct MigrateReset {
    #[arg(long, value_name = "NAME", help = "Run on database.connections.<NAME>")]
    connection: Option<String>,
    #[arg(help = "Preview migrations that would be rolled back without modifying the database")]
    dry_run: bool,
}

impl Command for MigrateReset {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        migrations(ctx, self.connection.as_deref()).map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let migrations = migrations(ctx, self.connection.as_deref())?;
        if self.dry_run {
            return dry_run::migrate_reset(&migrations).await;
        }
        match migrations.reset().await {
            Ok(names) => Ok(listed(names).empty("Nothing to roll back.").into()),
            Err(failure) => interrupted(failure),
        }
    }
}

#[derive(Command)]
#[command(
    name = "migrate refresh",
    owners = [SeaOrmPlugin],
    destructive,
    about = "Roll back every applied migration, then apply all migrations again",
    long_about = "Runs migrate reset and then migrate up, each under the migration lock. When the rollback succeeds and applying fails, the database stays rolled back: fix the migration and run migrate up."
)]
pub struct MigrateRefresh {
    #[arg(help = "Run the registered seeders afterwards, like db seed")]
    seed: bool,
    #[arg(long, value_name = "NAME", help = "Run on database.connections.<NAME>")]
    connection: Option<String>,
    #[arg(help = "Preview rollback, migration, and seed steps without modifying the database")]
    dry_run: bool,
}

impl Command for MigrateRefresh {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        rebuild_check(ctx, self.connection.as_deref(), self.seed)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let connection = self.connection.as_deref();
        let migrations = migrations(ctx, connection)?;
        if self.dry_run {
            return dry_run::migrate_refresh(ctx, connection, &migrations, self.seed).await;
        }
        let rolled_back = match migrations.reset().await {
            Ok(names) => names,
            Err(failure) => return interrupted(failure),
        };
        let undone = !rolled_back.is_empty();
        let table = steps("rolled back", rolled_back, Table::new(["action", "name"]));
        let table = match migrations.up(None).await {
            Ok(names) => steps("migrated", names, table),
            // 回滚已经落库：先列出它们，再报告重新执行的失败。
            Err(error) if undone => return Ok(Output::from(table).interrupted(failed(error))),
            Err(error) => return Err(failed(error)),
        };
        seeded(ctx, connection, table, self.seed).await
    }
}

#[derive(Command)]
#[command(
    name = "migrate fresh",
    owners = [SeaOrmPlugin],
    destructive,
    about = "Drop the application tables without running down(), then apply all migrations",
    long_about = "Under the migration lock, drops every table and view in the current database or schema whose name does not start with kxed_ (the migration record table included), plus PostgreSQL enum types, then applies all migrations. Tables the framework creates all start with kxed_ and are kept. PostgreSQL and SQLite undo the whole run when it fails; MySQL and TiDB commit each DDL statement, so dropped tables stay dropped."
)]
pub struct MigrateFresh {
    #[arg(help = "Run the registered seeders afterwards, like db seed")]
    seed: bool,
    #[arg(long, value_name = "NAME", help = "Run on database.connections.<NAME>")]
    connection: Option<String>,
    #[arg(
        help = "Preview migrations and seeders without dropping tables or modifying the database"
    )]
    dry_run: bool,
}

impl Command for MigrateFresh {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        rebuild_check(ctx, self.connection.as_deref(), self.seed)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let connection = self.connection.as_deref();
        let migrations = migrations(ctx, connection)?;
        if self.dry_run {
            return dry_run::migrate_fresh(ctx, connection, &migrations, self.seed).await;
        }
        let names = migrations.fresh().await.map_err(failed)?;
        let table = steps("migrated", names, Table::new(["action", "name"]));
        seeded(ctx, connection, table, self.seed).await
    }
}

/// 没有 migrator、带 `--seed` 却没有 seeder，都在确认提示之前报出。
fn rebuild_check(ctx: &AppCtx, connection: Option<&str>, seed: bool) -> Result<(), AppErr> {
    migrations(ctx, connection).map(drop)?;
    if seed {
        crate::seaorm::seed::seeders(ctx, connection)?.select(None)?;
    }
    Ok(())
}

fn steps(action: &'static str, names: Vec<String>, table: Table) -> Table {
    names.into_iter().fold(table, |table, name| {
        table.row([Cell::from(action), Cell::from(name)])
    })
}

/// 迁移已经落库，seeder 的失败不把它们抹掉：先列出完成的步骤，再报告错误。
async fn seeded(
    ctx: &AppCtx,
    connection: Option<&str>,
    table: Table,
    seed: bool,
) -> Result<Output, AppErr> {
    let table = table.empty("Nothing to migrate.");
    if !seed {
        return Ok(table.into());
    }
    match crate::seaorm::seed::seeders(ctx, connection)?
        .run(ctx, None)
        .await
    {
        Ok(names) => {
            let names = names.into_iter().map(str::to_owned).collect();
            Ok(steps("seeded", names, table).into())
        }
        Err(error) => Ok(Output::from(table).interrupted(error)),
    }
}

/// 留在库里的回滚不能丢：先列出它们，再报告打断回滚的错误；一条都没留下时直接报错。
pub(super) fn interrupted(failure: RollbackError) -> Result<Output, AppErr> {
    let error = rollback_failed(&failure);
    if failure.rolled_back.is_empty() {
        return Err(error);
    }
    Ok(Output::from(listed(failure.rolled_back)).interrupted(error))
}

/// 没有实现 `down` 的迁移是 422 并带 code，脚本据此区分「不可回滚」与数据库故障；其余原因只进日志。
/// 失败后读不出状态时如实写明留下了什么未知，不让没有列表读成没有留下。
fn rollback_failed(failure: &RollbackError) -> AppErr {
    let unknown = if failure.state_unknown {
        STATE_UNKNOWN
    } else {
        ""
    };
    if failure.is_missing_down() {
        return AppErr::unprocessable(format!("{failure}{unknown}")).with_code(NO_DOWN_CODE);
    }
    crate::seaorm::connection::cause::warn_migration(
        "database migration rollback failed",
        failure.migration.as_deref(),
        Some("down"),
        &failure.error,
    );
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("{failure}{unknown}; see the log for the cause"),
    )
}

/// 内存库上的迁移只落在命令进程自己的库里，`status` 读到的也只是这份空库，三条命令一并拒绝。
/// plugin 已注册、命令需要的那项登记缺失：422 加稳定 code，与 `search` 缺 `with_sync` 同一口径。
fn migrations(ctx: &AppCtx, connection: Option<&str>) -> Result<Arc<SeaOrmMigrations>, AppErr> {
    if let Some(name) = connection {
        return crate::seaorm::connection::named_ops::migrations_of(ctx, name);
    }
    DatabaseCapability::require_shared(ctx)?;
    ctx.state::<SeaOrmMigrations>()
        .ok_or_else(|| AppErr::unprocessable(NO_MIGRATOR).with_code(NO_MIGRATOR_CODE))
}

fn listed(names: Vec<String>) -> Table {
    names
        .into_iter()
        .fold(Table::new(["migration"]), |table, name| {
            table.row([Cell::from(name)])
        })
}

/// `DbErr` 的 Display 可能带连接串，原因按脱敏诊断口径写进命令进程的 stderr 日志。
pub(super) fn failed(error: DbErr) -> AppErr {
    crate::seaorm::connection::cause::warn_migration(
        "database migration failed",
        None,
        Some("up"),
        &error,
    );
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "database migration failed; see the log for the cause",
    )
}
