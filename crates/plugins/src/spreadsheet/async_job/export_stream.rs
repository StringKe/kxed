use super::storage_error;
use crate::object_store::{ObjectPath, ObjectStoreClient, ObjectWriter};
use crate::spreadsheet::export::{encode_csv_header, encode_csv_rows};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::export::{export_xlsx_tempfile, TempFileChunkReader};
use crate::spreadsheet::{
    CellValue, CursorPage, ExportOptions, SpreadsheetError, TabularFormat, TabularSchema,
};
use bytes::Bytes;
use std::future::Future;

pub(super) async fn execute_streaming_export<T, Fetch, FetchFut, Map>(
    store: &ObjectStoreClient,
    output_path: &ObjectPath,
    options: ExportOptions,
    schema: TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
) -> Result<(u64, usize), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    match options.format {
        TabularFormat::Csv => {
            export_csv_to_store(
                store,
                output_path,
                &options,
                &schema,
                initial_cursor,
                fetch_page,
                map_row,
            )
            .await
        }
        TabularFormat::Xlsx => {
            export_xlsx_to_store(
                store,
                output_path,
                &options,
                &schema,
                initial_cursor,
                fetch_page,
                map_row,
            )
            .await
        }
    }
}

async fn export_csv_to_store<T, Fetch, FetchFut, Map>(
    store: &ObjectStoreClient,
    output_path: &ObjectPath,
    options: &ExportOptions,
    schema: &TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
) -> Result<(u64, usize), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    let mut writer = store.writer(output_path).await.map_err(storage_error)?;
    let outcome = stream_csv_into_writer(
        &mut writer,
        options,
        schema,
        initial_cursor,
        fetch_page,
        map_row,
    )
    .await;
    let (row_count, byte_len) = match outcome {
        Ok(stats) => stats,
        Err(error) => {
            let _ = writer.abort().await;
            return Err(error);
        }
    };
    writer.finish().await.map_err(storage_error)?;
    Ok((row_count, byte_len))
}

async fn stream_csv_into_writer<T, Fetch, FetchFut, Map>(
    writer: &mut ObjectWriter,
    options: &ExportOptions,
    schema: &TabularSchema,
    initial_cursor: Option<String>,
    mut fetch_page: Fetch,
    map_row: Map,
) -> Result<(u64, usize), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    let headers: Vec<String> = schema
        .columns
        .iter()
        .map(|column| column.title.clone())
        .collect();
    let header_chunk = encode_csv_header(&headers, options)?;
    let mut byte_len = header_chunk.len();
    if !header_chunk.is_empty() {
        writer
            .write(Bytes::from(header_chunk))
            .await
            .map_err(storage_error)?;
    }
    let mut cursor = initial_cursor;
    let mut total_rows = 0_u64;
    loop {
        let page = fetch_page(cursor, options.page_size).await?;
        let count = page.items.len() as u64;
        total_rows = total_rows.saturating_add(count);
        if total_rows > options.max_rows {
            return Err(SpreadsheetError::ExportLimitExceeded {
                max_rows: options.max_rows,
            });
        }
        if !page.items.is_empty() {
            let chunk = encode_csv_rows(&page.items, &map_row, options)?;
            if !chunk.is_empty() {
                byte_len = byte_len.saturating_add(chunk.len());
                writer
                    .write(Bytes::from(chunk))
                    .await
                    .map_err(storage_error)?;
            }
        }
        match page.next_cursor {
            Some(next) if count > 0 => cursor = Some(next),
            _ => break,
        }
    }
    Ok((total_rows, byte_len))
}

#[cfg(feature = "spreadsheet-xlsx")]
async fn export_xlsx_to_store<T, Fetch, FetchFut, Map>(
    store: &ObjectStoreClient,
    output_path: &ObjectPath,
    options: &ExportOptions,
    schema: &TabularSchema,
    initial_cursor: Option<String>,
    fetch_page: Fetch,
    map_row: Map,
) -> Result<(u64, usize), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    let (temp, row_count) =
        export_xlsx_tempfile(options, schema, initial_cursor, fetch_page, map_row).await?;
    let mut reader = TempFileChunkReader::new(temp);
    let mut writer = store.writer(output_path).await.map_err(storage_error)?;
    let uploaded = upload_temp_chunks(&mut reader, &mut writer).await;
    drop(reader);
    let byte_len = match uploaded {
        Ok(len) => len,
        Err(error) => {
            let _ = writer.abort().await;
            return Err(error);
        }
    };
    writer.finish().await.map_err(storage_error)?;
    Ok((row_count, byte_len))
}

#[cfg(feature = "spreadsheet-xlsx")]
async fn upload_temp_chunks(
    reader: &mut TempFileChunkReader,
    writer: &mut ObjectWriter,
) -> Result<usize, SpreadsheetError> {
    let mut total_bytes = 0_usize;
    while let Some(chunk) = reader.next_chunk().await? {
        total_bytes = total_bytes.saturating_add(chunk.len());
        writer
            .write(Bytes::from(chunk))
            .await
            .map_err(storage_error)?;
    }
    Ok(total_bytes)
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
async fn export_xlsx_to_store<T, Fetch, FetchFut, Map>(
    _store: &ObjectStoreClient,
    _output_path: &ObjectPath,
    _options: &ExportOptions,
    _schema: &TabularSchema,
    _initial_cursor: Option<String>,
    _fetch_page: Fetch,
    _map_row: Map,
) -> Result<(u64, usize), SpreadsheetError>
where
    Fetch: FnMut(Option<String>, usize) -> FetchFut,
    FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
    Map: Fn(&T) -> Vec<CellValue>,
{
    Err(SpreadsheetError::UnsupportedFormat(
        "xlsx export requires the `spreadsheet-xlsx` feature".to_owned(),
    ))
}
