use crate::seaorm::sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, QueryResult};
use crate::search::SearchError;

pub(crate) use crate::seaorm::sql::{bounded_text as bounded, placeholders, statement};
pub(crate) use kxed_utils::time::{duration_ms_i64 as millis, now_unix_ms_i64 as now_ms};

pub const OUTBOX: &str = "kxed_search_outbox";
pub const DEAD_LETTER: &str = "kxed_search_dead_letter";
pub const PROGRESS: &str = "kxed_search_import_progress";

pub(crate) fn failed(operation: &'static str) -> impl Fn(DbErr) -> SearchError {
    move |error| SearchError::database(operation, &error)
}

pub(crate) fn int(row: &QueryResult, index: usize) -> Result<i64, SearchError> {
    row.try_get_by_index::<i64>(index)
        .map_err(|error| SearchError::database("search sync row decoding", &error))
}

pub(crate) fn text(row: &QueryResult, index: usize) -> Result<String, SearchError> {
    row.try_get_by_index::<String>(index)
        .map_err(|error| SearchError::database("search sync row decoding", &error))
}

pub(crate) fn optional_text(
    row: &QueryResult,
    index: usize,
) -> Result<Option<String>, SearchError> {
    row.try_get_by_index::<Option<String>>(index)
        .map_err(|error| SearchError::database("search sync row decoding", &error))
}

pub(crate) async fn begin(db: &DatabaseConnection) -> Result<DatabaseTransaction, SearchError> {
    crate::seaorm::sql::begin_cancel_safe(db, failed("search sync begin"), || {
        SearchError::Unavailable
    })
    .await
}
