use super::storage_error;
use crate::export::{CursorTracker, encode_csv_header, encode_csv_rows};
#[cfg(feature = "xlsx")]
use crate::export::{TempFileChunkReader, export_xlsx_tempfile};
use crate::{CellValue, CursorPage, ExportOptions, SpreadsheetError, TabularFormat, TabularSchema};
use bytes::Bytes;
use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient, ObjectWriter};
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
    let mut tracker = CursorTracker::new(initial_cursor);
    let mut total_rows = 0_u64;
    loop {
        let page = fetch_page(tracker.take_current(), options.page_size).await?;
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
        if !tracker.advance(page.next_cursor)? {
            break;
        }
    }
    Ok((total_rows, byte_len))
}

#[cfg(feature = "xlsx")]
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

#[cfg(feature = "xlsx")]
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

#[cfg(not(feature = "xlsx"))]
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

#[cfg(test)]
mod tests {
    use super::execute_streaming_export;
    use crate::{
        CellValue, ColumnSpec, CursorPage, ExportOptions, SpreadsheetError, TabularFormat,
        TabularReader, TabularSchema,
    };
    use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient};

    #[tokio::test]
    async fn async_export_handles_empty_pages_and_aborts_on_stalled_cursor() {
        let store = ObjectStoreClient::memory();
        let schema = TabularSchema::new("Data").column(ColumnSpec::new("id", "ID"));
        let formats: &[TabularFormat] = {
            #[cfg(feature = "xlsx")]
            {
                &[TabularFormat::Csv, TabularFormat::Xlsx]
            }
            #[cfg(not(feature = "xlsx"))]
            {
                &[TabularFormat::Csv]
            }
        };

        for &format in formats {
            for (case, expected_ids) in [
                ("first", vec![2_i64, 3]),
                ("middle", vec![1, 3]),
                ("last", vec![1, 2]),
            ] {
                let path =
                    ObjectPath::from(format!("exports/{format:?}-{case}.{}", format.extension()));
                let options = ExportOptions::default()
                    .with_format(format)
                    .with_filename(format!("{case}.{}", format.extension()))
                    .with_page_size(1);
                let (rows, byte_len) = execute_streaming_export(
                    &store,
                    &path,
                    options.clone(),
                    schema.clone(),
                    None,
                    move |cursor, _| async move {
                        let i = cursor.map(|c| c.parse::<i64>().unwrap()).unwrap_or(1);
                        let skip = matches!((case, i), ("first", 1) | ("middle", 2) | ("last", 3));
                        Ok(CursorPage {
                            items: if skip { vec![] } else { vec![i] },
                            next_cursor: (i < 3).then(|| (i + 1).to_string()),
                        })
                    },
                    |id| vec![CellValue::Integer(*id)],
                )
                .await
                .unwrap();
                assert_eq!(rows, expected_ids.len() as u64);
                let saved = store.get(&path).await.unwrap();
                assert_eq!(saved.len(), byte_len);
                let parsed =
                    TabularReader::read_bytes(Some(&options.filename), &saved, Default::default())
                        .unwrap();
                let got: Vec<i64> = parsed
                    .rows
                    .iter()
                    .map(|r| r.cells[0].to_plain_text().parse::<i64>().unwrap())
                    .collect();
                assert_eq!(got, expected_ids);
            }

            let stalled_path =
                ObjectPath::from(format!("exports/{format:?}-stalled.{}", format.extension()));
            let err = execute_streaming_export(
                &store,
                &stalled_path,
                ExportOptions::default()
                    .with_format(format)
                    .with_filename(format!("stalled.{}", format.extension()))
                    .with_page_size(1),
                schema.clone(),
                None,
                |cursor, _| async move {
                    match cursor.as_deref() {
                        None => Ok(CursorPage {
                            items: vec![1_i64],
                            next_cursor: Some("stuck".to_owned()),
                        }),
                        Some("stuck") => Ok(CursorPage {
                            items: vec![],
                            next_cursor: Some("stuck".to_owned()),
                        }),
                        other => panic!("unexpected cursor {other:?}"),
                    }
                },
                |id| vec![CellValue::Integer(*id)],
            )
            .await
            .unwrap_err();
            assert!(matches!(err, SpreadsheetError::InvalidInput(_)));
            assert!(
                !store.exists(&stalled_path).await.unwrap(),
                "{format:?} stalled async export must not leave partial object"
            );
        }
    }
}
