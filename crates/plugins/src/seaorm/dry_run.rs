//! `migrate up/down/reset/refresh/fresh --dry-run` 的只读演练计划：只调用 `migrations.status()` 与 seeder 解析，不写库、不取迁移锁。

use crate::seaorm::commands::failed;
use crate::seaorm::{MigrationState, SeaOrmMigrations};
use kxed_core::command::{Cell, Output, Table};
use kxed_core::{AppCtx, AppErr};

pub(crate) async fn migrate_up(
    migrations: &SeaOrmMigrations,
    steps: Option<u32>,
) -> Result<Output, AppErr> {
    let states = migrations.status().await.map_err(failed)?;
    Ok(plan_up(states, steps).into())
}

pub(crate) async fn migrate_down(
    migrations: &SeaOrmMigrations,
    steps: u32,
) -> Result<Output, AppErr> {
    let states = migrations.status().await.map_err(failed)?;
    Ok(plan_down(states, steps).into())
}

pub(crate) async fn migrate_reset(migrations: &SeaOrmMigrations) -> Result<Output, AppErr> {
    migrate_down(migrations, u32::MAX).await
}

pub(crate) async fn migrate_refresh(
    ctx: &AppCtx,
    connection: Option<&str>,
    migrations: &SeaOrmMigrations,
    seed: bool,
) -> Result<Output, AppErr> {
    let states = migrations.status().await.map_err(failed)?;
    let seeders = selected_seeders(ctx, connection, seed)?;
    Ok(plan_refresh(states, seeders).into())
}

pub(crate) async fn migrate_fresh(
    ctx: &AppCtx,
    connection: Option<&str>,
    migrations: &SeaOrmMigrations,
    seed: bool,
) -> Result<Output, AppErr> {
    let states = migrations.status().await.map_err(failed)?;
    let seeders = selected_seeders(ctx, connection, seed)?;
    Ok(plan_fresh(states, seeders).into())
}

fn selected_seeders(
    ctx: &AppCtx,
    connection: Option<&str>,
    seed: bool,
) -> Result<Vec<&'static str>, AppErr> {
    if !seed {
        return Ok(Vec::new());
    }
    crate::seaorm::seed::seeders(ctx, connection)?.select_names(None)
}

fn plan_up(states: Vec<MigrationState>, steps: Option<u32>) -> Table {
    let limit = steps.map_or(usize::MAX, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let mut table = Table::new(["action", "migration"])
        .empty("Nothing to migrate.")
        .note("dry-run: no migrations were applied");
    for state in states
        .into_iter()
        .filter(|state| !state.applied)
        .take(limit)
    {
        table.push([Cell::from("would_migrate"), Cell::from(state.name)]);
    }
    table
}

fn plan_down(states: Vec<MigrationState>, steps: u32) -> Table {
    let limit = usize::try_from(steps).unwrap_or(usize::MAX);
    let mut table = Table::new(["action", "migration"])
        .empty("Nothing to roll back.")
        .note("dry-run: no migrations were rolled back");
    for state in states
        .into_iter()
        .filter(|state| state.applied)
        .rev()
        .take(limit)
    {
        table.push([Cell::from("would_rollback"), Cell::from(state.name)]);
    }
    table
}

fn plan_refresh(states: Vec<MigrationState>, seeders: Vec<&'static str>) -> Table {
    let mut table = Table::new(["action", "name"])
        .empty("Nothing to migrate.")
        .note("dry-run: no migrations were applied");
    for state in states.iter().rev().filter(|state| state.applied) {
        table.push([Cell::from("would_rollback"), Cell::from(state.name.clone())]);
    }
    for state in states {
        table.push([Cell::from("would_migrate"), Cell::from(state.name)]);
    }
    for seeder in seeders {
        table.push([Cell::from("would_seed"), Cell::from(seeder)]);
    }
    table
}

fn plan_fresh(states: Vec<MigrationState>, seeders: Vec<&'static str>) -> Table {
    let mut table = Table::new(["action", "name"])
        .empty("Nothing to migrate.")
        .note("dry-run: would drop all non-kxed_ application tables and views without running down(); no changes were made");
    for state in states {
        table.push([Cell::from("would_migrate"), Cell::from(state.name)]);
    }
    for seeder in seeders {
        table.push([Cell::from("would_seed"), Cell::from(seeder)]);
    }
    table
}
