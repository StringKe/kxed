use super::stream::{CursorTracker, ExportAuditGuard, download_response};
use super::{CursorPage, ExportAuditEvent, ExportOptions};
use crate::csv::{CsvOptions, CsvWriter};
use crate::{CellValue, SpreadsheetError, TabularFormat, TabularSchema};
use futures_util::stream::{self, BoxStream, StreamExt};
use kxed_core::http::Response;
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

pub(super) async fn export_csv_bytes<T, Fetch, FetchFut, Map>(
    options: &ExportOptions,
    schema: &TabularSchema,
    initial_cursor: Option<String>,
    mut fetch_page: Fetch,
    map_row: Map,
) -> Result<(Vec<u8>, u64), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    let csv_options = CsvOptions::default()
        .with_delimiter(options.delimiter)
        .with_bom(options.write_bom)
        .with_formula_sanitization(options.sanitize_formulas);
    let mut writer = CsvWriter::new(Vec::new(), csv_options);
    let headers: Vec<String> = schema.columns.iter().map(|c| c.title.clone()).collect();
    writer.write_header(&headers)?;
    let mut tracker = CursorTracker::new(initial_cursor);
    let mut total = 0_u64;
    loop {
        let page = fetch_page(tracker.take_current(), options.page_size).await?;
        let count = page.items.len() as u64;
        total += count;
        if total > options.max_rows {
            return Err(SpreadsheetError::ExportLimitExceeded {
                max_rows: options.max_rows,
            });
        }
        for item in &page.items {
            writer.write_row(&map_row(item))?;
        }
        if !tracker.advance(page.next_cursor)? {
            break;
        }
    }
    Ok((writer.into_inner()?, total))
}

pub(super) async fn export_csv_response<T, Fetch, FetchFut, Map, Audit>(
    options: ExportOptions,
    schema: TabularSchema,
    initial_cursor: Option<String>,
    mut fetch_page: Fetch,
    map_row: Map,
    on_audit: Arc<Audit>,
) -> Result<Response, SpreadsheetError>
where
    T: Send + 'static,
    Fetch: FnMut(Option<String>, usize) -> FetchFut + Send + 'static,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>> + Send + 'static,
    Map: Fn(&T) -> Vec<CellValue> + Send + Sync + 'static,
    Audit: Fn(ExportAuditEvent) + Send + Sync + 'static,
{
    let started = Instant::now();
    let mut audit = ExportAuditGuard::new(&options, started, on_audit);
    let mut tracker = CursorTracker::new(initial_cursor);
    let first = fetch_page(tracker.take_current(), options.page_size).await?;
    let first_count = first.items.len() as u64;
    if first_count > options.max_rows {
        audit.set_row_count(first_count);
        return Err(SpreadsheetError::ExportLimitExceeded {
            max_rows: options.max_rows,
        });
    }
    let has_more = tracker.advance(first.next_cursor)?;
    let headers: Vec<String> = schema.columns.iter().map(|c| c.title.clone()).collect();
    let header_chunk = encode_csv_header(&headers, &options)?;
    let filename = options.filename.clone();
    let state = CsvStreamState {
        options,
        fetch_page,
        map_row,
        audit,
        header_chunk: Some(header_chunk),
        pending_items: Some(first.items),
        tracker,
        has_more,
        total_rows: 0,
        failed: false,
    };
    let body_stream: BoxStream<'static, Result<Vec<u8>, std::io::Error>> =
        stream::unfold(state, next_csv_chunk).boxed();
    Ok(download_response(
        TabularFormat::Csv,
        &filename,
        body_stream,
    ))
}

struct CsvStreamState<T, Fetch, Map, Audit>
where
    Audit: Fn(ExportAuditEvent),
{
    options: ExportOptions,
    fetch_page: Fetch,
    map_row: Map,
    audit: ExportAuditGuard<Audit>,
    header_chunk: Option<Vec<u8>>,
    pending_items: Option<Vec<T>>,
    tracker: CursorTracker,
    has_more: bool,
    total_rows: u64,
    failed: bool,
}

async fn next_csv_chunk<T, Fetch, FetchFut, Map, Audit>(
    mut state: CsvStreamState<T, Fetch, Map, Audit>,
) -> Option<(
    Result<Vec<u8>, std::io::Error>,
    CsvStreamState<T, Fetch, Map, Audit>,
)>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
    Audit: Fn(ExportAuditEvent),
{
    if state.failed {
        return None;
    }
    if let Some(header) = state.header_chunk.take()
        && !header.is_empty()
    {
        return Some((Ok(header), state));
    }
    loop {
        let items = match state.pending_items.take() {
            Some(items) => items,
            None => {
                if !state.has_more {
                    state.audit.finish_ok();
                    return None;
                }
                let page =
                    match (state.fetch_page)(state.tracker.take_current(), state.options.page_size)
                        .await
                    {
                        Ok(page) => page,
                        Err(error) => {
                            state.failed = true;
                            state.audit.finish_err();
                            return Some((Err(std::io::Error::other(error.to_string())), state));
                        }
                    };
                let count = page.items.len() as u64;
                if state.total_rows.saturating_add(count) > state.options.max_rows {
                    state.total_rows = state.total_rows.saturating_add(count);
                    state.audit.set_row_count(state.total_rows);
                    state.failed = true;
                    state.audit.finish_err();
                    let err = std::io::Error::other(format!(
                        "export exceeded {} rows",
                        state.options.max_rows
                    ));
                    return Some((Err(err), state));
                }
                match state.tracker.advance(page.next_cursor) {
                    Ok(has_more) => state.has_more = has_more,
                    Err(error) => {
                        state.failed = true;
                        state.audit.finish_err();
                        return Some((Err(std::io::Error::other(error.to_string())), state));
                    }
                }
                page.items
            }
        };
        if items.is_empty() {
            continue;
        }
        state.total_rows = state.total_rows.saturating_add(items.len() as u64);
        state.audit.set_row_count(state.total_rows);
        match encode_csv_rows(&items, &state.map_row, &state.options) {
            Ok(bytes) if bytes.is_empty() => continue,
            Ok(bytes) => return Some((Ok(bytes), state)),
            Err(error) => {
                state.failed = true;
                state.audit.finish_err();
                return Some((Err(std::io::Error::other(error.to_string())), state));
            }
        }
    }
}

pub(crate) fn encode_csv_header(
    headers: &[String],
    options: &ExportOptions,
) -> Result<Vec<u8>, SpreadsheetError> {
    let csv_options = CsvOptions::default()
        .with_delimiter(options.delimiter)
        .with_bom(options.write_bom)
        .with_formula_sanitization(options.sanitize_formulas);
    let mut writer = CsvWriter::new(Vec::new(), csv_options);
    writer.write_header(headers)?;
    writer.into_inner()
}

pub(crate) fn encode_csv_rows<T>(
    items: &[T],
    map_row: &impl Fn(&T) -> Vec<CellValue>,
    options: &ExportOptions,
) -> Result<Vec<u8>, SpreadsheetError> {
    let csv_options = CsvOptions::default()
        .with_delimiter(options.delimiter)
        .with_bom(false)
        .with_formula_sanitization(options.sanitize_formulas);
    let mut writer = CsvWriter::new(Vec::new(), csv_options);
    for item in items {
        writer.write_row(&map_row(item))?;
    }
    writer.into_inner()
}
