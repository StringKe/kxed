use super::{CursorPage, ExportAuditEvent, ExportOptions};
use crate::spreadsheet::csv::{CsvOptions, CsvWriter};
use crate::spreadsheet::{CellValue, SpreadsheetError, TabularFormat, TabularSchema};
use axum::response::Response;
use futures_util::stream::{self, BoxStream, StreamExt};
use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use super::stream::{audit_event, download_response};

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
    let mut cursor = initial_cursor;
    let mut total = 0_u64;
    loop {
        let page = fetch_page(cursor, options.page_size).await?;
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
        match page.next_cursor {
            Some(next) if count > 0 => cursor = Some(next),
            _ => break,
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
    let first = fetch_page(initial_cursor, options.page_size).await?;
    if first.items.len() as u64 > options.max_rows {
        on_audit(audit_event(
            &options,
            first.items.len() as u64,
            started,
            false,
        ));
        return Err(SpreadsheetError::ExportLimitExceeded {
            max_rows: options.max_rows,
        });
    }
    let headers: Vec<String> = schema.columns.iter().map(|c| c.title.clone()).collect();
    let header_chunk = encode_csv_header(&headers, &options)?;
    let filename = options.filename.clone();
    let state = CsvStreamState {
        options,
        fetch_page,
        map_row,
        on_audit,
        started,
        pending: Some(first),
        cursor: None,
        total_rows: 0,
        done: false,
    };
    let body_stream: BoxStream<'static, Result<Vec<u8>, std::io::Error>> =
        stream::once(async move { Ok(header_chunk) })
            .chain(stream::unfold(state, next_csv_chunk))
            .boxed();
    Ok(download_response(
        TabularFormat::Csv,
        &filename,
        body_stream,
    ))
}

struct CsvStreamState<T, Fetch, Map, Audit> {
    options: ExportOptions,
    fetch_page: Fetch,
    map_row: Map,
    on_audit: Arc<Audit>,
    started: Instant,
    pending: Option<CursorPage<T>>,
    cursor: Option<String>,
    total_rows: u64,
    done: bool,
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
    if state.done {
        return None;
    }
    let page = match state.pending.take() {
        Some(page) => page,
        None => match (state.fetch_page)(state.cursor.take(), state.options.page_size).await {
            Ok(page) => page,
            Err(error) => {
                state.done = true;
                (state.on_audit)(audit_event(
                    &state.options,
                    state.total_rows,
                    state.started,
                    false,
                ));
                return Some((Err(std::io::Error::other(error.to_string())), state));
            }
        },
    };
    let count = page.items.len() as u64;
    state.total_rows += count;
    if state.total_rows > state.options.max_rows {
        state.done = true;
        (state.on_audit)(audit_event(
            &state.options,
            state.total_rows,
            state.started,
            false,
        ));
        let err = std::io::Error::other(format!("export exceeded {} rows", state.options.max_rows));
        return Some((Err(err), state));
    }
    match page.next_cursor {
        Some(next) if count > 0 => state.cursor = Some(next),
        _ => state.done = true,
    }
    match encode_csv_rows(&page.items, &state.map_row, &state.options) {
        Ok(bytes) => {
            if state.done {
                (state.on_audit)(audit_event(
                    &state.options,
                    state.total_rows,
                    state.started,
                    true,
                ));
            }
            Some((Ok(bytes), state))
        }
        Err(error) => {
            state.done = true;
            (state.on_audit)(audit_event(
                &state.options,
                state.total_rows,
                state.started,
                false,
            ));
            Some((Err(std::io::Error::other(error.to_string())), state))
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
