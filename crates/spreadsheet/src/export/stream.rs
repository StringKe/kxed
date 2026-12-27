use super::csv_stream::{export_csv_bytes, export_csv_response};
use super::xlsx_stream::{export_xlsx_bytes, export_xlsx_response};
use super::{CursorPage, ExportAuditEvent, ExportOptions};
use crate::{CellValue, SpreadsheetError, TabularFormat, TabularSchema};
use futures_util::stream::BoxStream;
use kxed_core::http::{Body, HeaderValue, Response, header};
use std::collections::HashSet;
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

pub(crate) struct CursorTracker {
    current: Option<String>,
    seen: HashSet<String>,
}

impl CursorTracker {
    pub(crate) fn new(initial: Option<String>) -> Self {
        let mut seen = HashSet::new();
        if let Some(cursor) = &initial {
            seen.insert(cursor.clone());
        }
        Self {
            current: initial,
            seen,
        }
    }

    pub(crate) fn take_current(&mut self) -> Option<String> {
        self.current.take()
    }

    pub(crate) fn advance(&mut self, next: Option<String>) -> Result<bool, SpreadsheetError> {
        match next {
            Some(cursor) => {
                if !self.seen.insert(cursor.clone()) {
                    return Err(SpreadsheetError::InvalidInput(format!(
                        "export pagination cursor did not advance: `{cursor}`"
                    )));
                }
                self.current = Some(cursor);
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

pub(super) struct ExportAuditGuard<Audit>
where
    Audit: Fn(ExportAuditEvent),
{
    format: TabularFormat,
    filename: String,
    started: Instant,
    row_count: u64,
    on_audit: Arc<Audit>,
    emitted: bool,
}

impl<Audit> ExportAuditGuard<Audit>
where
    Audit: Fn(ExportAuditEvent),
{
    pub(super) fn new(options: &ExportOptions, started: Instant, on_audit: Arc<Audit>) -> Self {
        Self {
            format: options.format,
            filename: options.filename.clone(),
            started,
            row_count: 0,
            on_audit,
            emitted: false,
        }
    }

    pub(super) fn set_row_count(&mut self, row_count: u64) {
        self.row_count = row_count;
    }

    pub(super) fn finish_ok(&mut self) {
        self.emit(true);
    }

    pub(super) fn finish_err(&mut self) {
        self.emit(false);
    }

    fn emit(&mut self, succeeded: bool) {
        if self.emitted {
            return;
        }
        self.emitted = true;
        (self.on_audit)(ExportAuditEvent {
            format: self.format,
            filename: self.filename.clone(),
            row_count: self.row_count,
            elapsed_ms: self.started.elapsed().as_millis() as u64,
            succeeded,
        });
    }
}

impl<Audit> Drop for ExportAuditGuard<Audit>
where
    Audit: Fn(ExportAuditEvent),
{
    fn drop(&mut self) {
        self.emit(false);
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
    let fallback = format!("export.{default_ext}");
    kxed_utils::text::sanitize_filename_ascii(raw, &fallback, 255)
}
