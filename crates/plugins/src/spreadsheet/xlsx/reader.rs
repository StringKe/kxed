use crate::spreadsheet::xlsx::zip_guard::inspect_zip_bytes;
#[cfg(feature = "object-store")]
use crate::spreadsheet::xlsx::zip_guard::inspect_zip_reader;
use crate::spreadsheet::xlsx::XlsxOptions;
use crate::spreadsheet::{CellValue, RawRow, SpreadsheetError};
#[cfg(feature = "object-store")]
use calamine::open_workbook_auto;
use calamine::{open_workbook_auto_from_rs, Data, Range, Reader, Sheets};
use std::io::Cursor;
#[cfg(feature = "object-store")]
use std::io::{Read, Seek, SeekFrom};
#[cfg(feature = "object-store")]
use tempfile::NamedTempFile;
use time::{Date, Duration, Month, PrimitiveDateTime, Time};

const ZIP_SIGNATURES: &[&[u8]] = &[b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"];

/// 安全的 XLSX / XLS / ODS 读取器：打开工作簿前先做 Zip Bomb 预检，读取时严格强制列数与行数上限。
pub struct XlsxReader<'a> {
    workbook: Sheets<Cursor<&'a [u8]>>,
    options: XlsxOptions,
}

impl<'a> XlsxReader<'a> {
    /// 校验文件大小、ZIP 解压炸弹上限与容器合法性后打开工作簿。
    pub fn from_bytes(bytes: &'a [u8], options: XlsxOptions) -> Result<Self, SpreadsheetError> {
        if bytes.len() > options.max_bytes {
            return Err(SpreadsheetError::SyncLimitExceeded {
                bytes: bytes.len(),
                max_bytes: options.max_bytes,
                rows: None,
                max_rows: options.max_rows,
            });
        }
        if ZIP_SIGNATURES.iter().any(|sig| bytes.starts_with(sig)) {
            inspect_zip_bytes(
                bytes,
                options.max_decompressed_bytes,
                options.max_compression_ratio,
            )?;
        }
        let workbook = open_workbook_auto_from_rs(Cursor::new(bytes))
            .map_err(|error| SpreadsheetError::WorkbookRead(error.to_string()))?;
        Ok(Self { workbook, options })
    }

    /// 列出工作簿内的全部工作表名。
    pub fn sheet_names(&self) -> Vec<String> {
        self.workbook.sheet_names()
    }

    /// 读取第一个工作表的表头与全部数据行。
    pub fn read_first_sheet(&mut self) -> Result<(Vec<String>, Vec<RawRow>), SpreadsheetError> {
        let first = self
            .workbook
            .sheet_names()
            .into_iter()
            .next()
            .ok_or(SpreadsheetError::EmptyHeader)?;
        self.read_sheet(&first)
    }

    /// 读取指定名称工作表的表头与全部数据行。
    pub fn read_sheet(
        &mut self,
        name: &str,
    ) -> Result<(Vec<String>, Vec<RawRow>), SpreadsheetError> {
        let range = self
            .workbook
            .worksheet_range(name)
            .map_err(|error| SpreadsheetError::WorkbookRead(error.to_string()))?;
        extract_range(&range, &self.options)
    }
}

#[cfg(feature = "object-store")]
pub(crate) fn stream_first_sheet_from_tempfile<H, F>(
    mut temp: NamedTempFile,
    options: &XlsxOptions,
    on_headers: H,
    on_row: F,
) -> Result<(), SpreadsheetError>
where
    H: FnOnce(Vec<String>) -> Result<(), SpreadsheetError>,
    F: FnMut(RawRow) -> Result<(), SpreadsheetError>,
{
    let file_len = temp.as_file().metadata()?.len();
    if file_len > options.max_bytes as u64 {
        return Err(SpreadsheetError::SyncLimitExceeded {
            bytes: usize::try_from(file_len).unwrap_or(usize::MAX),
            max_bytes: options.max_bytes,
            rows: None,
            max_rows: options.max_rows,
        });
    }
    temp.seek(SeekFrom::Start(0))?;
    let mut magic = [0_u8; 4];
    let magic_len = read_prefix(&mut temp, &mut magic)?;
    if ZIP_SIGNATURES
        .iter()
        .any(|sig| magic_len >= sig.len() && &magic[..sig.len()] == *sig)
    {
        inspect_zip_reader(
            &mut temp,
            options.max_decompressed_bytes,
            options.max_compression_ratio,
        )?;
    }
    let mut workbook = open_workbook_auto(temp.path())
        .map_err(|error| SpreadsheetError::WorkbookRead(error.to_string()))?;
    let first = workbook
        .sheet_names()
        .into_iter()
        .next()
        .ok_or(SpreadsheetError::EmptyHeader)?;
    let range = workbook
        .worksheet_range(&first)
        .map_err(|error| SpreadsheetError::WorkbookRead(error.to_string()))?;
    stream_range(&range, options, on_headers, on_row)
}

#[cfg(feature = "object-store")]
fn read_prefix<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<usize, std::io::Error> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

fn extract_range(
    range: &Range<Data>,
    options: &XlsxOptions,
) -> Result<(Vec<String>, Vec<RawRow>), SpreadsheetError> {
    let mut headers = None;
    let mut rows = Vec::new();
    stream_range(
        range,
        options,
        |names| {
            headers = Some(names);
            Ok(())
        },
        |row| {
            rows.push(row);
            Ok(())
        },
    )?;
    Ok((headers.ok_or(SpreadsheetError::EmptyHeader)?, rows))
}

fn stream_range<H, F>(
    range: &Range<Data>,
    options: &XlsxOptions,
    on_headers: H,
    mut on_row: F,
) -> Result<(), SpreadsheetError>
where
    H: FnOnce(Vec<String>) -> Result<(), SpreadsheetError>,
    F: FnMut(RawRow) -> Result<(), SpreadsheetError>,
{
    let width = range.width();
    if width == 0 {
        return Err(SpreadsheetError::EmptyHeader);
    }
    if width > options.max_columns {
        return Err(SpreadsheetError::TooManyColumns {
            count: width,
            max: options.max_columns,
        });
    }
    let start_row = range.start().map_or(0, |(row, _)| row);
    let mut on_headers = Some(on_headers);
    let mut header_len = 0_usize;
    let mut rows_emitted = 0_usize;
    for (offset, raw_row) in range.rows().enumerate() {
        let cells: Vec<CellValue> = raw_row.iter().map(convert_cell).collect();
        if cells.iter().all(CellValue::is_empty) {
            continue;
        }
        let line = u64::from(start_row) + (offset as u64) + 1;
        if let Some(emit_headers) = on_headers.take() {
            let trimmed_width = trim_trailing_empty_width(&cells);
            let names: Vec<String> = cells[..trimmed_width]
                .iter()
                .map(CellValue::to_plain_text)
                .collect();
            header_len = names.len();
            emit_headers(names)?;
            continue;
        }
        if rows_emitted >= options.max_rows {
            return Err(SpreadsheetError::TooManyRows {
                max: options.max_rows,
            });
        }
        rows_emitted += 1;
        let mut normalized = cells;
        while normalized.len() > header_len && normalized.last().is_some_and(CellValue::is_empty) {
            normalized.pop();
        }
        on_row(RawRow {
            line,
            cells: normalized,
        })?;
    }
    if on_headers.is_some() {
        return Err(SpreadsheetError::EmptyHeader);
    }
    Ok(())
}

fn trim_trailing_empty_width(cells: &[CellValue]) -> usize {
    let mut end = cells.len();
    while end > 0 && cells[end - 1].is_empty() {
        end -= 1;
    }
    end
}

fn convert_cell(cell: &Data) -> CellValue {
    match cell {
        Data::Empty => CellValue::Empty,
        Data::String(text) => CellValue::Text(text.clone()),
        Data::Int(number) => CellValue::Integer(*number),
        Data::Float(number) => {
            if number.fract() == 0.0 && *number >= (i64::MIN as f64) && *number <= (i64::MAX as f64)
            {
                CellValue::Integer(*number as i64)
            } else {
                CellValue::Float(*number)
            }
        }
        Data::Bool(flag) => CellValue::Bool(*flag),
        Data::DateTime(dt) => format_excel_serial(dt.as_f64()),
        Data::DateTimeIso(text) => {
            if text.contains('T') || text.contains(' ') {
                CellValue::DateTime(text.clone())
            } else {
                CellValue::Date(text.clone())
            }
        }
        Data::DurationIso(text) => CellValue::Text(text.clone()),
        Data::Error(error) => CellValue::Text(error.to_string()),
    }
}

fn format_excel_serial(serial: f64) -> CellValue {
    if !serial.is_finite() || serial < 0.0 || serial > 2_958_465.0 {
        return CellValue::Float(serial);
    }
    let Ok(epoch) = Date::from_calendar_date(1899, Month::December, 30) else {
        return CellValue::Float(serial);
    };
    let whole_days = serial.trunc() as i64;
    let frac_seconds = ((serial - serial.trunc()) * 86_400.0).round() as i64;
    let total_seconds = whole_days * 86_400 + frac_seconds;
    let base = PrimitiveDateTime::new(epoch, Time::MIDNIGHT);
    let dt = base + Duration::seconds(total_seconds);
    if frac_seconds == 0 {
        CellValue::Date(format!(
            "{:04}-{:02}-{:02}",
            dt.year(),
            u8::from(dt.month()),
            dt.day()
        ))
    } else {
        CellValue::DateTime(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            dt.year(),
            u8::from(dt.month()),
            dt.day(),
            dt.hour(),
            dt.minute(),
            dt.second()
        ))
    }
}
