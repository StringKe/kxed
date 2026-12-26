use super::import_sources::{
    ProbedSource, RowStream, RowStreamEvent, open_csv_row_stream, open_xlsx_row_stream,
};
use super::{AsyncImportRequest, SpreadsheetJobProgress, storage_error};
use crate::import::issues_to_error;
use crate::{
    BatchApplyOutcome, ImportMode, ImportOptions, ImportReport, ImportRowError, ImportedRow,
    MappedRow, RowMapper, SpreadsheetError, TabularFormat, TabularSchema,
};
use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient};
use std::future::Future;

const PROBE_BYTES: usize = 4096 + 3;

pub(super) async fn execute_streaming_import<T, M, F, Fut, P>(
    store: &ObjectStoreClient,
    request: &AsyncImportRequest,
    schema: &TabularSchema,
    options: &ImportOptions,
    mapper: &M,
    apply_batch: F,
    on_progress: P,
) -> Result<ImportReport, SpreadsheetError>
where
    M: RowMapper<T>,
    F: FnMut(Vec<ImportedRow<T>>) -> Fut,
    Fut: Future<Output = Result<BatchApplyOutcome, SpreadsheetError>>,
    P: FnMut(SpreadsheetJobProgress),
{
    let source_path = ObjectPath::from(request.source_key.as_str());
    let probed = open_and_probe_source(store, &source_path, &request.filename, options).await?;
    let stream = match probed.format {
        TabularFormat::Csv => open_csv_row_stream(probed, options),
        TabularFormat::Xlsx => open_xlsx_row_stream(probed, options).await?,
    };
    consume_row_stream(
        stream,
        schema,
        request.mode,
        options.batch_size,
        mapper,
        apply_batch,
        on_progress,
    )
    .await
}

async fn open_and_probe_source(
    store: &ObjectStoreClient,
    source_path: &ObjectPath,
    filename: &str,
    options: &ImportOptions,
) -> Result<ProbedSource, SpreadsheetError> {
    let mut reader = store.reader(source_path).await.map_err(storage_error)?;
    let meta_size = reader.meta().size;
    if meta_size > options.max_bytes as u64 {
        return Err(SpreadsheetError::SyncLimitExceeded {
            bytes: usize::try_from(meta_size).unwrap_or(usize::MAX),
            max_bytes: options.max_bytes,
            rows: None,
            max_rows: options.max_rows,
        });
    }
    let mut probe = Vec::new();
    let mut initial_chunks = Vec::new();
    let mut loaded_bytes = 0_usize;
    let mut eof = false;
    while probe.len() < PROBE_BYTES {
        match reader.next_chunk().await.map_err(storage_error)? {
            Some(chunk) => {
                loaded_bytes = loaded_bytes.saturating_add(chunk.len());
                if loaded_bytes > options.max_bytes {
                    return Err(SpreadsheetError::SyncLimitExceeded {
                        bytes: loaded_bytes,
                        max_bytes: options.max_bytes,
                        rows: None,
                        max_rows: options.max_rows,
                    });
                }
                if !chunk.is_empty() {
                    let take = (PROBE_BYTES - probe.len()).min(chunk.len());
                    probe.extend_from_slice(&chunk[..take]);
                    initial_chunks.push(chunk);
                }
            }
            None => {
                eof = true;
                break;
            }
        }
    }
    let format = TabularFormat::detect(Some(filename), &probe)?;
    Ok(ProbedSource {
        format,
        reader,
        initial_chunks,
        loaded_bytes,
        eof,
    })
}

async fn consume_row_stream<T, M, F, Fut, P>(
    mut stream: RowStream,
    schema: &TabularSchema,
    mode: ImportMode,
    batch_size: usize,
    mapper: &M,
    mut apply_batch: F,
    mut on_progress: P,
) -> Result<ImportReport, SpreadsheetError>
where
    M: RowMapper<T>,
    F: FnMut(Vec<ImportedRow<T>>) -> Fut,
    Fut: Future<Output = Result<BatchApplyOutcome, SpreadsheetError>>,
    P: FnMut(SpreadsheetJobProgress),
{
    let headers = match stream.rx.recv().await {
        Some(Ok(RowStreamEvent::Headers(headers))) => headers,
        Some(Ok(RowStreamEvent::Row(_))) => return Err(SpreadsheetError::EmptyHeader),
        Some(Err(error)) => return Err(error),
        None => {
            stream.finish_and_check().await?;
            return Err(SpreadsheetError::EmptyHeader);
        }
    };
    let resolution = schema.resolve_headers(&headers)?;
    let chunk_size = batch_size.max(1);
    let mut total_rows = 0_usize;
    let mut succeeded_rows = 0_usize;
    let mut errors = Vec::<ImportRowError>::new();
    let mut pending = Vec::<ImportedRow<T>>::new();
    let mut last_reported: Option<SpreadsheetJobProgress> = None;

    while let Some(event) = stream.rx.recv().await {
        let raw = match event? {
            RowStreamEvent::Row(row) => row,
            RowStreamEvent::Headers(_) => continue,
        };
        total_rows += 1;
        let mapped = MappedRow::new(&raw, &resolution);
        match mapper.map_row(&mapped) {
            Ok(value) => {
                if mode == ImportMode::AllOrNothing && !errors.is_empty() {
                    continue;
                }
                pending.push(ImportedRow {
                    line: raw.line,
                    value,
                    raw_values: raw.to_text_cells(),
                });
                if mode == ImportMode::PartialCommit && pending.len() >= chunk_size {
                    let batch = std::mem::take(&mut pending);
                    let outcome = apply_batch(batch).await?;
                    succeeded_rows += outcome.succeeded;
                    errors.extend(outcome.errors);
                    let snapshot = SpreadsheetJobProgress {
                        processed_rows: total_rows,
                        succeeded_rows,
                        failed_rows: errors.len(),
                    };
                    on_progress(snapshot);
                    last_reported = Some(snapshot);
                }
            }
            Err(issues) => {
                errors.push(issues_to_error(raw.line, raw.to_text_cells(), issues));
                if mode == ImportMode::AllOrNothing {
                    pending.clear();
                }
            }
        }
    }
    stream.finish_and_check().await?;

    let mut rolled_back = false;
    match mode {
        ImportMode::AllOrNothing => {
            if !errors.is_empty() {
                rolled_back = true;
            } else if !pending.is_empty() {
                let outcome = apply_batch(pending).await?;
                if outcome.errors.is_empty() {
                    succeeded_rows = outcome.succeeded;
                } else {
                    rolled_back = true;
                    errors.extend(outcome.errors);
                }
            }
        }
        ImportMode::PartialCommit => {
            if !pending.is_empty() {
                let outcome = apply_batch(pending).await?;
                succeeded_rows += outcome.succeeded;
                errors.extend(outcome.errors);
            }
        }
    }

    let final_progress = SpreadsheetJobProgress {
        processed_rows: total_rows,
        succeeded_rows,
        failed_rows: errors.len(),
    };
    if last_reported != Some(final_progress) {
        on_progress(final_progress);
    }

    Ok(ImportReport {
        total_rows,
        succeeded_rows,
        failed_rows: errors.len(),
        rolled_back,
        ignored_columns: resolution.ignored,
        headers,
        errors,
    })
}
