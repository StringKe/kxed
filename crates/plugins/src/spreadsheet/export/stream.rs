use super::csv_stream::{export_csv_bytes, export_csv_response};
use super::xlsx_stream::{export_xlsx_bytes, export_xlsx_response};
use super::{CursorPage, ExportAuditEvent, ExportOptions};
use crate::spreadsheet::{CellValue, SpreadsheetError, TabularFormat, TabularSchema};
use axum::body::Body;
use axum::http::{header, HeaderValue};
use axum::response::Response;
use futures_util::stream::BoxStream;
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

pub(super) async fn export_response<T, Fetch, FetchFut, Map, Audit>(
    options: ExportOptions,
    schema: TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
    on_audit: Audit,
) -> Result<Response, SpreadsheetError>
where
    T: Send + 'static,
    Fetch: FnMut(Option<String>, usize) -> FetchFut + Send + 'static,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>> + Send + 'static,
    Map: Fn(&T) -> Vec<CellValue> + Send + Sync + 'static,
    Audit: Fn(ExportAuditEvent) + Send + Sync + 'static,
{
    let audit = Arc::new(on_audit);
    match options.format {
        TabularFormat::Csv => {
            export_csv_response(options, schema, initial_cursor, fetch_page, map_row, audit).await
        }
        TabularFormat::Xlsx => {
            export_xlsx_response::<T, Fetch, FetchFut, Map, Audit>(
                options,
                schema,
                initial_cursor,
                fetch_page,
                map_row,
                audit,
            )
            .await
        }
    }
}

pub(super) async fn export_bytes<T, Fetch, FetchFut, Map>(
    options: ExportOptions,
    schema: TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
) -> Result<(Vec<u8>, u64), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    match options.format {
        TabularFormat::Csv => {
            export_csv_bytes(&options, &schema, initial_cursor, fetch_page, map_row).await
        }
        TabularFormat::Xlsx => {
            export_xlsx_bytes(&options, &schema, initial_cursor, fetch_page, map_row).await
        }
    }
}

pub(super) fn audit_event(
    options: &ExportOptions,
    row_count: u64,
    started: Instant,
    succeeded: bool,
) -> ExportAuditEvent {
    ExportAuditEvent {
        format: options.format,
        filename: options.filename.clone(),
        row_count,
        elapsed_ms: started.elapsed().as_millis() as u64,
        succeeded,
    }
}

pub(super) fn download_response(
    format: TabularFormat,
    filename: &str,
    stream: BoxStream<'static, Result<Vec<u8>, std::io::Error>>,
) -> Response {
    let safe_name = sanitize_download_filename(filename, format.extension());
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.content_type()),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let disposition = format!("attachment; filename=\"{safe_name}\"");
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

fn sanitize_download_filename(raw: &str, default_ext: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        .collect();
    if cleaned.is_empty() {
        format!("export.{default_ext}")
    } else {
        cleaned
    }
}
