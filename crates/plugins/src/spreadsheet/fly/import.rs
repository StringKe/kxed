use super::XLSX_MIME;
use crate::spreadsheet::xlsx::{XlsxOptions, XlsxReader};
use crate::spreadsheet::{SpreadsheetConfig, SpreadsheetError};
use kxed_livecell::fly::resource::transfer::sheet::{
    Sheet, SheetError, SheetRow, MAX_IMPORT_BYTES, MAX_IMPORT_ROWS,
};
use kxed_livecell::fly::resource::transfer::ImportFormat;
use std::collections::BTreeSet;

/// Fly 后台 XLSX/XLS/ODS 导入格式：内置 Zip Bomb 预检、列数上限与 1,000 行同步上限。
#[derive(Clone, Debug)]
pub struct XlsxImportFormat {
    options: XlsxOptions,
}

impl Default for XlsxImportFormat {
    fn default() -> Self {
        Self::from_config(&SpreadsheetConfig::default())
    }
}

impl XlsxImportFormat {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_config(config: &SpreadsheetConfig) -> Self {
        let options = XlsxOptions::from_config(config)
            .with_max_bytes(config.max_sync_bytes.min(MAX_IMPORT_BYTES))
            .with_max_rows(config.max_sync_rows.min(MAX_IMPORT_ROWS));
        Self { options }
    }
}

impl ImportFormat for XlsxImportFormat {
    fn id(&self) -> &'static str {
        "xlsx"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &[".xlsx", ".xls", ".ods"]
    }

    fn mime_types(&self) -> &'static [&'static str] {
        &[XLSX_MIME]
    }

    fn accepts(&self, filename: Option<&str>, bytes: &[u8]) -> bool {
        let is_workbook_magic = bytes.starts_with(b"PK\x03\x04")
            || bytes.starts_with(b"PK\x05\x06")
            || bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1");
        if is_workbook_magic {
            return true;
        }
        filename.is_some_and(|name| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".xlsx") || lower.ends_with(".xls") || lower.ends_with(".ods")
        })
    }

    fn parse(&self, bytes: &[u8]) -> Result<Sheet, SheetError> {
        let mut reader = XlsxReader::from_bytes(bytes, self.options.clone()).map_err(map_error)?;
        let (raw_header, raw_rows) = reader.read_first_sheet().map_err(map_error)?;
        let header = validate_headers(raw_header)?;
        let rows = raw_rows
            .into_iter()
            .map(|row| SheetRow {
                line: row.line,
                cells: row.to_text_cells(),
            })
            .collect();
        Ok(Sheet::new(header, rows))
    }
}

fn validate_headers(raw: Vec<String>) -> Result<Vec<String>, SheetError> {
    if raw.is_empty() {
        return Err(SheetError::NoHeader);
    }
    let mut seen = BTreeSet::new();
    let mut names = Vec::with_capacity(raw.len());
    for cell in raw {
        let trimmed = cell.trim();
        if trimmed.is_empty() {
            return Err(SheetError::BlankColumn);
        }
        if !seen.insert(trimmed.to_owned()) {
            return Err(SheetError::DuplicateColumn(trimmed.to_owned()));
        }
        names.push(trimmed.to_owned());
    }
    Ok(names)
}

fn map_error(error: SpreadsheetError) -> SheetError {
    match error {
        SpreadsheetError::SyncLimitExceeded { .. } => SheetError::TooLarge,
        SpreadsheetError::TooManyRows { .. } => SheetError::TooManyRows,
        SpreadsheetError::EmptyHeader => SheetError::NoHeader,
        SpreadsheetError::BlankHeaderColumn { .. } => SheetError::BlankColumn,
        SpreadsheetError::DuplicateHeaderColumn { name } => SheetError::DuplicateColumn(name),
        other => SheetError::Invalid(other.to_string()),
    }
}

pub(super) fn render_error_receipt_xlsx(
    sheet_name: &str,
    headers: &[String],
    rows: &[kxed_livecell::fly::resource::ImportErrorRow],
    sanitize_formulas: bool,
) -> Result<Vec<u8>, String> {
    use crate::spreadsheet::{CellValue, ColumnFormat, XlsxOptions, XlsxWriter};
    let options = XlsxOptions::default()
        .with_formula_sanitization(sanitize_formulas)
        .with_constant_memory(true);
    let mut writer = XlsxWriter::new(options);
    let mut receipt_headers = Vec::with_capacity(headers.len() + 2);
    receipt_headers.push("Row".to_owned());
    receipt_headers.push("Error".to_owned());
    receipt_headers.extend(headers.iter().cloned());
    let mut formats = Vec::with_capacity(receipt_headers.len());
    formats.push(ColumnFormat::Integer);
    formats.push(ColumnFormat::Text);
    formats.resize(receipt_headers.len(), ColumnFormat::General);
    let mut widths = Vec::with_capacity(receipt_headers.len());
    widths.push(10.0);
    widths.push(36.0);
    widths.resize(receipt_headers.len(), 18.0);
    let name = format!("{sheet_name}-errors");
    writer
        .begin_raw_sheet(&name, &receipt_headers, &formats, &widths)
        .map_err(|error| error.to_string())?;
    for row in rows {
        let mut cells = Vec::with_capacity(receipt_headers.len());
        cells.push(CellValue::Integer(row.line as i64));
        cells.push(CellValue::Text(row.reason.clone()));
        for index in 0..headers.len() {
            let raw = row.cells.get(index).map_or("", String::as_str);
            cells.push(if raw.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text(raw.to_owned())
            });
        }
        writer
            .write_row(&cells)
            .map_err(|error| error.to_string())?;
    }
    writer.finish_bytes().map_err(|error| error.to_string())
}
