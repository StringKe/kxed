use crate::notify::NotifyError;
use crate::seaorm::sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, QueryResult};

pub(crate) use crate::seaorm::sql::{bounded_text as bounded, placeholders, statement};
pub(crate) use kxed_utils::time::{duration_ms_i64 as millis, now_unix_ms_i64 as now_ms};

pub(crate) fn failed(operation: &'static str) -> impl Fn(DbErr) -> NotifyError {
    move |error| NotifyError::database(operation, &error)
}

pub(crate) fn int(row: &QueryResult, index: usize) -> Result<i64, NotifyError> {
    row.try_get_by_index::<i64>(index)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn int32(row: &QueryResult, index: usize) -> Result<i64, NotifyError> {
    row.try_get_by_index::<i32>(index)
        .map(i64::from)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn optional_int(row: &QueryResult, index: usize) -> Result<Option<i64>, NotifyError> {
    row.try_get_by_index::<Option<i64>>(index)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn text(row: &QueryResult, index: usize) -> Result<String, NotifyError> {
    row.try_get_by_index::<String>(index)
        .map_err(|error| NotifyError::database("notify row decoding", &error))
}

pub(crate) fn count(row: Option<QueryResult>) -> Result<u64, NotifyError> {
    let count = match row {
        Some(row) => int(&row, 0)?,
        None => 0,
    };
    Ok(u64::try_from(count).unwrap_or_default())
}

pub(crate) async fn begin(db: &DatabaseConnection) -> Result<DatabaseTransaction, NotifyError> {
    crate::seaorm::sql::begin_cancel_safe(db, failed("notify begin"), || NotifyError::Unavailable)
        .await
}
