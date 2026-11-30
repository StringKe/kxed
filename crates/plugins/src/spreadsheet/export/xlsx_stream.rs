use super::stream::{audit_event, download_response};
use super::{CursorPage, ExportAuditEvent, ExportOptions};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::xlsx::{XlsxOptions, XlsxWriter};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::TabularFormat;
use crate::spreadsheet::{CellValue, SpreadsheetError, TabularSchema};
use axum::response::Response;
#[cfg(feature = "spreadsheet-xlsx")]
use futures_util::stream::{self, BoxStream, StreamExt};
use std::future::Future;
#[cfg(feature = "spreadsheet-xlsx")]
use std::io::Read;
use std::sync::Arc;
#[cfg(feature = "spreadsheet-xlsx")]
use std::time::Instant;

#[cfg(feature = "spreadsheet-xlsx")]
const FILE_CHUNK_BYTES: usize = 64 * 1024;

/// 通过 `spawn_blocking` 按 64 KiB 异步分块读取临时文件，避免阻塞 tokio worker 且在流结束或丢弃时自动清理临时文件。
#[cfg(feature = "spreadsheet-xlsx")]
pub(crate) struct TempFileChunkReader {
    temp: Option<tempfile::NamedTempFile>,
    chunk_size: usize,
}

#[cfg(feature = "spreadsheet-xlsx")]
impl TempFileChunkReader {
    pub(crate) fn new(temp: tempfile::NamedTempFile) -> Self {
        Self {
            temp: Some(temp),
            chunk_size: FILE_CHUNK_BYTES,
        }
    }

    pub(crate) async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, std::io::Error> {
        let Some(mut temp) = self.temp.take() else {
            return Ok(None);
        };
        let chunk_size = self.chunk_size;
        let outcome = tokio::task::spawn_blocking(move || {
            let mut buffer = vec![0_u8; chunk_size];
            let read = loop {
                match temp.read(&mut buffer) {
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    other => break other,
                }
            };
            (temp, buffer, read)
        })
        .await;
        match outcome {
            Ok((temp, _, Ok(0))) => {
                drop(temp);
                Ok(None)
            }
            Ok((temp, mut buffer, Ok(count))) => {
                buffer.truncate(count);
                self.temp = Some(temp);
                Ok(Some(buffer))
            }
            Ok((temp, _, Err(error))) => {
                drop(temp);
                Err(error)
            }
            Err(join_error) => Err(std::io::Error::other(format!(
                "xlsx temp file read task aborted: {join_error}"
            ))),
        }
    }
}

#[cfg(all(feature = "spreadsheet-xlsx", feature = "object-store"))]
pub(crate) async fn export_xlsx_tempfile<T, Fetch, FetchFut, Map>(
    options: &ExportOptions,
    schema: &TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
) -> Result<(tempfile::NamedTempFile, u64), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    let (writer, total) =
        build_xlsx_workbook(options, schema, initial_cursor, fetch_page, map_row).await?;
    Ok((writer.finish_tempfile()?, total))
}

#[cfg(feature = "spreadsheet-xlsx")]
pub(super) async fn export_xlsx_bytes<T, Fetch, FetchFut, Map>(
    options: &ExportOptions,
    schema: &TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
) -> Result<(Vec<u8>, u64), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    let (writer, total) =
        build_xlsx_workbook(options, schema, initial_cursor, fetch_page, map_row).await?;
    Ok((writer.finish_bytes()?, total))
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
pub(super) async fn export_xlsx_bytes<T, Fetch, FetchFut, Map>(
    _options: &ExportOptions,
    _schema: &TabularSchema,
    _initial_cursor: Option<String>,
    _fetch_page: Fetch,
    _map_row: Map,
) -> Result<(Vec<u8>, u64), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    Err(SpreadsheetError::UnsupportedFormat(
        "xlsx export requires the `spreadsheet-xlsx` feature".to_owned(),
    ))
}

#[cfg(feature = "spreadsheet-xlsx")]
pub(super) async fn export_xlsx_response<T, Fetch, FetchFut, Map, Audit>(
    options: ExportOptions,
    schema: TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
    on_audit: Arc<Audit>,
) -> Result<Response, SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
    Audit: Fn(ExportAuditEvent) + Send + Sync + 'static,
{
    let started = Instant::now();
    let built = build_xlsx_workbook(&options, &schema, initial_cursor, fetch_page, map_row).await;
    let (writer, total_rows) = match built {
        Ok(result) => result,
        Err(error) => {
            on_audit(audit_event(&options, 0, started, false));
            return Err(error);
        }
    };
    let temp = match writer.finish_tempfile() {
        Ok(file) => file,
        Err(error) => {
            on_audit(audit_event(&options, total_rows, started, false));
            return Err(error);
        }
    };
    on_audit(audit_event(&options, total_rows, started, true));
    let reader = TempFileChunkReader::new(temp);
    let body_stream: BoxStream<'static, Result<Vec<u8>, std::io::Error>> =
        stream::unfold(reader, |mut reader| async move {
            match reader.next_chunk().await {
                Ok(Some(chunk)) => Some((Ok(chunk), reader)),
                Ok(None) => None,
                Err(error) => Some((Err(error), reader)),
            }
        })
        .boxed();
    Ok(download_response(
        TabularFormat::Xlsx,
        &options.filename,
        body_stream,
    ))
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
pub(super) async fn export_xlsx_response<T, Fetch, FetchFut, Map, Audit>(
    _options: ExportOptions,
    _schema: TabularSchema,
    _initial_cursor: Option<String>,
    _fetch_page: Fetch,
    _map_row: Map,
    _on_audit: Arc<Audit>,
) -> Result<Response, SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
    Audit: Fn(ExportAuditEvent) + Send + Sync + 'static,
{
    let _ = (audit_event, download_response);
    Err(SpreadsheetError::UnsupportedFormat(
        "xlsx export requires the `spreadsheet-xlsx` feature".to_owned(),
    ))
}

#[cfg(feature = "spreadsheet-xlsx")]
async fn build_xlsx_workbook<T, Fetch, FetchFut, Map>(
    options: &ExportOptions,
    schema: &TabularSchema,
    initial_cursor: Option<String>,
    mut fetch_page: Fetch,
    map_row: Map,
) -> Result<(XlsxWriter, u64), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    let xlsx_options = XlsxOptions::default()
        .with_formula_sanitization(options.sanitize_formulas)
        .with_constant_memory(true);
    let mut writer = XlsxWriter::new(xlsx_options);
    for sheet in &options.leading_sheets {
        writer.begin_sheet(&sheet.schema)?;
        for row in &sheet.rows {
            writer.write_row(row)?;
        }
    }
    writer.begin_sheet(schema)?;
    let mut cursor = initial_cursor;
    let mut total_rows = 0_u64;
    loop {
        let page = fetch_page(cursor, options.page_size).await?;
        let count = page.items.len() as u64;
        total_rows += count;
        if total_rows > options.max_rows {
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
    for sheet in &options.trailing_sheets {
        writer.begin_sheet(&sheet.schema)?;
        for row in &sheet.rows {
            writer.write_row(row)?;
        }
    }
    Ok((writer, total_rows))
}
