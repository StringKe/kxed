use super::channel_reader::ChannelBufReader;
use super::storage_error;
use crate::object_store::ObjectReader;
use crate::spreadsheet::csv::{CsvOptions, CsvReader};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::xlsx::{stream_first_sheet_from_tempfile, XlsxOptions};
use crate::spreadsheet::{CellValue, ImportOptions, RawRow, SpreadsheetError, TabularFormat};
use bytes::Bytes;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

const BYTE_CHANNEL_CAPACITY: usize = 2;
const ROW_CHANNEL_CAPACITY: usize = 64;

pub(super) struct ProbedSource {
    pub(super) format: TabularFormat,
    pub(super) reader: ObjectReader,
    pub(super) initial_chunks: Vec<Bytes>,
    pub(super) loaded_bytes: usize,
    pub(super) eof: bool,
}

pub(super) enum RowStreamEvent {
    Headers(Vec<String>),
    Row(RawRow),
}

/// 异步对象存储流式解析管线句柄，析构时自动中止上游对象读取任务。
pub(super) struct RowStream {
    pub(super) rx: mpsc::Receiver<Result<RowStreamEvent, SpreadsheetError>>,
    producer: Option<JoinHandle<()>>,
    parser: Option<JoinHandle<()>>,
}

impl RowStream {
    pub(super) async fn finish_and_check(&mut self) -> Result<(), SpreadsheetError> {
        if let Some(producer) = self.producer.take() {
            producer.await.map_err(|error| {
                SpreadsheetError::Task(format!("import reader task failed: {error}"))
            })?;
        }
        if let Some(parser) = self.parser.take() {
            parser.await.map_err(|error| {
                SpreadsheetError::Task(format!("import parser task failed: {error}"))
            })?;
        }
        Ok(())
    }
}

impl Drop for RowStream {
    fn drop(&mut self) {
        if let Some(producer) = self.producer.take() {
            producer.abort();
        }
    }
}

pub(super) fn open_csv_row_stream(source: ProbedSource, options: &ImportOptions) -> RowStream {
    let (byte_tx, byte_rx) =
        mpsc::channel::<Result<Bytes, SpreadsheetError>>(BYTE_CHANNEL_CAPACITY);
    let (row_tx, row_rx) = mpsc::channel(ROW_CHANNEL_CAPACITY);
    let max_bytes = options.max_bytes;
    let max_rows = options.max_rows;
    let producer = tokio::spawn(async move {
        let mut loaded = source.loaded_bytes;
        for chunk in source.initial_chunks {
            if byte_tx.send(Ok(chunk)).await.is_err() {
                return;
            }
        }
        if source.eof {
            return;
        }
        let mut reader = source.reader;
        loop {
            match reader.next_chunk().await {
                Ok(Some(chunk)) => {
                    loaded = loaded.saturating_add(chunk.len());
                    if loaded > max_bytes {
                        let _ = byte_tx
                            .send(Err(SpreadsheetError::SyncLimitExceeded {
                                bytes: loaded,
                                max_bytes,
                                rows: None,
                                max_rows,
                            }))
                            .await;
                        return;
                    }
                    if !chunk.is_empty() && byte_tx.send(Ok(chunk)).await.is_err() {
                        return;
                    }
                }
                Ok(None) => return,
                Err(error) => {
                    let _ = byte_tx.send(Err(storage_error(error))).await;
                    return;
                }
            }
        }
    });
    let csv_options = CsvOptions::default()
        .with_delimiter(options.delimiter)
        .with_max_bytes(options.max_bytes)
        .with_max_rows(options.max_rows)
        .with_max_columns(options.max_columns);
    let parser = tokio::task::spawn_blocking(move || {
        let mut csv = CsvReader::new(ChannelBufReader::new(byte_rx), csv_options);
        let headers = match csv.read_record() {
            Ok(Some((_, headers))) => headers,
            Ok(None) => {
                let _ = row_tx.blocking_send(Err(SpreadsheetError::EmptyHeader));
                return;
            }
            Err(error) => {
                let exact = csv.reader_mut().take_error().unwrap_or(error);
                let _ = row_tx.blocking_send(Err(exact));
                return;
            }
        };
        if row_tx
            .blocking_send(Ok(RowStreamEvent::Headers(headers)))
            .is_err()
        {
            return;
        }
        let mut rows_emitted = 0_usize;
        loop {
            match csv.read_record() {
                Ok(Some((line, fields))) => {
                    if rows_emitted >= max_rows {
                        let _ = row_tx
                            .blocking_send(Err(SpreadsheetError::TooManyRows { max: max_rows }));
                        return;
                    }
                    rows_emitted += 1;
                    let cells = fields
                        .into_iter()
                        .map(|text| {
                            if text.is_empty() {
                                CellValue::Empty
                            } else {
                                CellValue::Text(text)
                            }
                        })
                        .collect();
                    if row_tx
                        .blocking_send(Ok(RowStreamEvent::Row(RawRow { line, cells })))
                        .is_err()
                    {
                        return;
                    }
                }
                Ok(None) => return,
                Err(error) => {
                    let exact = csv.reader_mut().take_error().unwrap_or(error);
                    let _ = row_tx.blocking_send(Err(exact));
                    return;
                }
            }
        }
    });
    RowStream {
        rx: row_rx,
        producer: Some(producer),
        parser: Some(parser),
    }
}

#[cfg(feature = "spreadsheet-xlsx")]
pub(super) async fn open_xlsx_row_stream(
    source: ProbedSource,
    options: &ImportOptions,
) -> Result<RowStream, SpreadsheetError> {
    let mut temp = tokio::task::spawn_blocking(tempfile::NamedTempFile::new)
        .await
        .map_err(|error| SpreadsheetError::Task(format!("create temp file failed: {error}")))?
        .map_err(SpreadsheetError::Io)?;
    if !source.initial_chunks.is_empty() {
        temp = write_chunks_to_temp(temp, source.initial_chunks).await?;
    }
    let mut loaded = source.loaded_bytes;
    if !source.eof {
        let mut reader = source.reader;
        while let Some(chunk) = reader.next_chunk().await.map_err(storage_error)? {
            loaded = loaded.saturating_add(chunk.len());
            if loaded > options.max_bytes {
                return Err(SpreadsheetError::SyncLimitExceeded {
                    bytes: loaded,
                    max_bytes: options.max_bytes,
                    rows: None,
                    max_rows: options.max_rows,
                });
            }
            if !chunk.is_empty() {
                temp = write_chunks_to_temp(temp, vec![chunk]).await?;
            }
        }
    }
    let xlsx_options = XlsxOptions::default()
        .with_max_bytes(options.max_bytes)
        .with_max_rows(options.max_rows)
        .with_max_columns(options.max_columns)
        .with_max_decompressed_bytes(options.max_decompressed_bytes)
        .with_max_compression_ratio(options.max_compression_ratio);
    let (row_tx, row_rx) = mpsc::channel(ROW_CHANNEL_CAPACITY);
    let parser = tokio::task::spawn_blocking(move || {
        let canceled = std::cell::Cell::new(false);
        let result = stream_first_sheet_from_tempfile(
            temp,
            &xlsx_options,
            |headers| {
                if row_tx
                    .blocking_send(Ok(RowStreamEvent::Headers(headers)))
                    .is_err()
                {
                    canceled.set(true);
                    return Err(SpreadsheetError::Task("import consumer dropped".to_owned()));
                }
                Ok(())
            },
            |row| {
                if row_tx.blocking_send(Ok(RowStreamEvent::Row(row))).is_err() {
                    canceled.set(true);
                    return Err(SpreadsheetError::Task("import consumer dropped".to_owned()));
                }
                Ok(())
            },
        );
        if let Err(error) = result {
            if !canceled.get() {
                let _ = row_tx.blocking_send(Err(error));
            }
        }
    });
    Ok(RowStream {
        rx: row_rx,
        producer: None,
        parser: Some(parser),
    })
}

#[cfg(feature = "spreadsheet-xlsx")]
async fn write_chunks_to_temp(
    mut temp: tempfile::NamedTempFile,
    chunks: Vec<Bytes>,
) -> Result<tempfile::NamedTempFile, SpreadsheetError> {
    tokio::task::spawn_blocking(move || {
        for chunk in chunks {
            std::io::Write::write_all(&mut temp, &chunk)?;
        }
        Ok::<_, std::io::Error>(temp)
    })
    .await
    .map_err(|error| SpreadsheetError::Task(format!("temp file write task aborted: {error}")))?
    .map_err(SpreadsheetError::Io)
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
pub(super) async fn open_xlsx_row_stream(
    _source: ProbedSource,
    _options: &ImportOptions,
) -> Result<RowStream, SpreadsheetError> {
    Err(SpreadsheetError::UnsupportedFormat(
        "xlsx reading requires the `spreadsheet-xlsx` feature".to_owned(),
    ))
}
