use super::parse_opt_day;
use super::windows::WindowRow;
use crate::rollups::clock::micros_to_datetime;
use crate::rollups::error::RollupError;
use sea_orm::sea_query::{
    Alias, DeleteStatement, InsertStatement, MysqlQueryBuilder, PostgresQueryBuilder,
    SelectStatement, SqliteQueryBuilder,
};
use sea_orm::{DbBackend, QueryResult, Statement};

pub(super) fn window_columns() -> Vec<Alias> {
    [
        "rollup",
        "version",
        "published_at",
        "schema_changed_at",
        "rescanned_on",
        "rebuild_from",
        "rebuild_next",
        "rebuild_after",
        "rescan_from",
        "rescan_next",
        "crash_count",
        "crash_day",
        "paused_until",
        "updated_at",
    ]
    .into_iter()
    .map(Alias::new)
    .collect()
}

pub(super) fn decode_window_row(row: &QueryResult) -> Result<WindowRow, RollupError> {
    let map_err = |error: sea_orm::DbErr| RollupError::database("decode rollup window", &error);
    let rollup: String = row.try_get("", "rollup").map_err(map_err)?;
    let version: i32 = row.try_get("", "version").map_err(map_err)?;
    let published_at: Option<i64> = row.try_get("", "published_at").map_err(map_err)?;
    let schema_changed_at: Option<i64> = row.try_get("", "schema_changed_at").map_err(map_err)?;
    let rescanned_on: Option<String> = row.try_get("", "rescanned_on").map_err(map_err)?;
    let rebuild_from: Option<String> = row.try_get("", "rebuild_from").map_err(map_err)?;
    let rebuild_next: Option<String> = row.try_get("", "rebuild_next").map_err(map_err)?;
    let rebuild_after: Option<i64> = row.try_get("", "rebuild_after").map_err(map_err)?;
    let rescan_from: Option<String> = row.try_get("", "rescan_from").map_err(map_err)?;
    let rescan_next: Option<String> = row.try_get("", "rescan_next").map_err(map_err)?;
    let crash_count: i32 = row.try_get("", "crash_count").map_err(map_err)?;
    let crash_day: Option<String> = row.try_get("", "crash_day").map_err(map_err)?;
    let paused_until: Option<i64> = row.try_get("", "paused_until").map_err(map_err)?;
    let updated_at: i64 = row.try_get("", "updated_at").map_err(map_err)?;
    Ok(WindowRow {
        rollup,
        version,
        published_at: published_at.map(micros_to_datetime),
        schema_changed_at: schema_changed_at.map(micros_to_datetime),
        rescanned_on: parse_opt_day(rescanned_on)?,
        rebuild_from: parse_opt_day(rebuild_from)?,
        rebuild_next: parse_opt_day(rebuild_next)?,
        rebuild_after: rebuild_after.map(micros_to_datetime),
        rescan_from: parse_opt_day(rescan_from)?,
        rescan_next: parse_opt_day(rescan_next)?,
        crash_count: u32::try_from(crash_count.max(0)).unwrap_or(0),
        crash_day: parse_opt_day(crash_day)?,
        paused_until: paused_until.map(micros_to_datetime),
        updated_at: micros_to_datetime(updated_at),
    })
}

pub(super) fn build_select(backend: DbBackend, query: &SelectStatement) -> Statement {
    let (sql, values) = match backend {
        DbBackend::Postgres => query.build(PostgresQueryBuilder),
        DbBackend::MySql => query.build(MysqlQueryBuilder),
        DbBackend::Sqlite => query.build(SqliteQueryBuilder),
        _ => query.build(SqliteQueryBuilder),
    };
    Statement::from_sql_and_values(backend, sql, values)
}

pub(super) fn build_insert(backend: DbBackend, query: &InsertStatement) -> Statement {
    let (sql, values) = match backend {
        DbBackend::Postgres => query.build(PostgresQueryBuilder),
        DbBackend::MySql => query.build(MysqlQueryBuilder),
        DbBackend::Sqlite => query.build(SqliteQueryBuilder),
        _ => query.build(SqliteQueryBuilder),
    };
    Statement::from_sql_and_values(backend, sql, values)
}

pub(super) fn build_delete(backend: DbBackend, query: &DeleteStatement) -> Statement {
    let (sql, values) = match backend {
        DbBackend::Postgres => query.build(PostgresQueryBuilder),
        DbBackend::MySql => query.build(MysqlQueryBuilder),
        DbBackend::Sqlite => query.build(SqliteQueryBuilder),
        _ => query.build(SqliteQueryBuilder),
    };
    Statement::from_sql_and_values(backend, sql, values)
}
