use crate::sheet_names::SheetNames;
use crate::xlsx::XlsxOptions;
use crate::{CellValue, ColumnFormat, SpreadsheetError, TabularSchema};
use kxed_utils::text::sanitize_spreadsheet_cell;
use rust_xlsxwriter::{Color, Format, Workbook, Worksheet, XlsxError};
use std::io::{Seek, SeekFrom};
use tempfile::NamedTempFile;

const MIN_COL_WIDTH: f64 = 12.0;
const MAX_COL_WIDTH: f64 = 48.0;
const EXCEL_MAX_ROWS: u32 = 1_048_576;
const EXCEL_MAX_COLS: usize = 16_384;
const EXCEL_MAX_STRING_UTF16_LEN: usize = 32_767;

enum PreparedCell {
    Number(f64),
    Bool(bool),
    Text(String),
}

struct ActiveSheet {
    index: usize,
    next_row: u32,
    column_formats: Vec<Option<Format>>,
}

/// 纯 Rust 流式多 Sheet XLSX 写入器，支持 `constant_memory` 低内存模式、表头加粗冻结、列宽与数字/日期/百分比格式。
pub struct XlsxWriter {
    workbook: Workbook,
    options: XlsxOptions,
    names: SheetNames,
    active: Option<ActiveSheet>,
}

impl XlsxWriter {
    pub fn new(options: XlsxOptions) -> Self {
        Self {
            workbook: Workbook::new(),
            options,
            names: SheetNames::default(),
            active: None,
        }
    }

    /// 新建工作表并写入表头、冻结首行与列宽设置。
    pub fn begin_sheet(&mut self, schema: &TabularSchema) -> Result<(), SpreadsheetError> {
        let headers: Vec<String> = schema
            .columns
            .iter()
            .map(|column| column.title.clone())
            .collect();
        let formats: Vec<ColumnFormat> = schema
            .columns
            .iter()
            .map(|column| column.format.clone())
            .collect();
        let widths: Vec<f64> = schema
            .columns
            .iter()
            .map(|column| {
                column
                    .width
                    .unwrap_or_else(|| estimate_width(&column.title, column.example.as_deref()))
            })
            .collect();
        self.begin_raw_sheet(&schema.name, &headers, &formats, &widths)
    }

    /// 按自定义表头与格式新建工作表，适合动态列或错误回执表。
    /// 表名清洗后保留最多 31 个 UTF-16 单元，空名使用 `Sheet`，忽略大小写重名时从 `_2` 起追加可用后缀。
    pub fn begin_raw_sheet(
        &mut self,
        name: &str,
        headers: &[String],
        formats: &[ColumnFormat],
        widths: &[f64],
    ) -> Result<(), SpreadsheetError> {
        let prepared_headers = prepare_headers(headers, widths, self.options.sanitize_formulas)?;
        let sheet_name = self.names.reserve(name);
        let prev_sheet_count = self.workbook.worksheets().len();
        let write_result = (|| -> Result<(), SpreadsheetError> {
            let worksheet = if self.options.constant_memory {
                self.workbook
                    .add_worksheet_with_constant_memory()
                    .map_err(write_error)?
            } else {
                self.workbook.add_worksheet()
            };
            worksheet.set_name(&sheet_name).map_err(write_error)?;
            if self.options.freeze_header {
                worksheet.set_freeze_panes(1, 0).map_err(write_error)?;
            }
            let header_format = header_style(self.options.bold_header);
            for (col, width, safe_title) in &prepared_headers {
                worksheet
                    .set_column_width(*col, *width)
                    .map_err(write_error)?;
                worksheet
                    .write_string_with_format(0, *col, safe_title, &header_format)
                    .map_err(write_error)?;
            }
            Ok(())
        })();
        if let Err(error) = write_result {
            self.workbook.worksheets_mut().truncate(prev_sheet_count);
            return Err(error);
        }
        let column_formats = formats
            .iter()
            .map(|format| {
                format
                    .excel_num_format()
                    .map(|pattern| Format::new().set_num_format(pattern))
            })
            .collect();
        let index = self.workbook.worksheets().len().saturating_sub(1);
        self.active = Some(ActiveSheet {
            index,
            next_row: 1,
            column_formats,
        });
        Ok(())
    }

    /// 向当前激活的工作表追加一行强类型单元格。
    pub fn write_row(&mut self, cells: &[CellValue]) -> Result<(), SpreadsheetError> {
        let active = self.active.as_mut().ok_or_else(|| {
            SpreadsheetError::WorkbookWrite(
                "begin_sheet must be called before write_row".to_owned(),
            )
        })?;
        let row = active.next_row;
        let prepared = prepare_row(row, cells, self.options.sanitize_formulas)?;
        let worksheet = self
            .workbook
            .worksheet_from_index(active.index)
            .map_err(write_error)?;
        for (col, cell) in prepared {
            let format = active
                .column_formats
                .get(usize::from(col))
                .and_then(Option::as_ref);
            write_prepared_cell(worksheet, row, col, &cell, format)?;
        }
        active.next_row = active.next_row.checked_add(1).ok_or_else(|| {
            SpreadsheetError::WorkbookWrite("Excel row index overflow".to_owned())
        })?;
        Ok(())
    }

    /// 供模板等高级场景直接获取当前工作表的可变引用。
    pub(crate) fn active_worksheet_mut(&mut self) -> Result<&mut Worksheet, SpreadsheetError> {
        let index = self
            .active
            .as_ref()
            .map(|sheet| sheet.index)
            .ok_or_else(|| {
                SpreadsheetError::WorkbookWrite("no active worksheet available".to_owned())
            })?;
        self.workbook
            .worksheet_from_index(index)
            .map_err(write_error)
    }

    /// 封包并返回完整 XLSX 字节。
    pub fn finish_bytes(mut self) -> Result<Vec<u8>, SpreadsheetError> {
        self.workbook.save_to_buffer().map_err(write_error)
    }

    /// 封包写入临时文件并复位游标到文件开头，供大表导出低内存流式读取。
    pub fn finish_tempfile(mut self) -> Result<NamedTempFile, SpreadsheetError> {
        let mut temp = NamedTempFile::new()?;
        self.workbook
            .save_to_writer(&mut temp)
            .map_err(write_error)?;
        temp.seek(SeekFrom::Start(0))?;
        Ok(temp)
    }
}

fn prepare_headers(
    headers: &[String],
    widths: &[f64],
    sanitize: bool,
) -> Result<Vec<(u16, f64, String)>, SpreadsheetError> {
    if headers.len() > EXCEL_MAX_COLS {
        return Err(write_error(XlsxError::RowColumnLimitError));
    }
    let mut prepared = Vec::with_capacity(headers.len());
    for (col_index, title) in headers.iter().enumerate() {
        let col = u16::try_from(col_index).map_err(|_| {
            SpreadsheetError::WorkbookWrite("column index exceeds Excel u16 limit".to_owned())
        })?;
        let width = widths
            .get(col_index)
            .copied()
            .unwrap_or_else(|| estimate_width(title, None));
        let safe_title = cell_text(title, sanitize);
        validate_excel_string(&safe_title)?;
        prepared.push((col, width, safe_title));
    }
    Ok(prepared)
}

fn prepare_row(
    row: u32,
    cells: &[CellValue],
    sanitize: bool,
) -> Result<Vec<(u16, PreparedCell)>, SpreadsheetError> {
    if row >= EXCEL_MAX_ROWS || cells.len() > EXCEL_MAX_COLS {
        return Err(write_error(XlsxError::RowColumnLimitError));
    }
    let mut prepared = Vec::with_capacity(cells.len());
    for (col_index, cell) in cells.iter().enumerate() {
        let col = u16::try_from(col_index).map_err(|_| {
            SpreadsheetError::WorkbookWrite("column index exceeds Excel u16 limit".to_owned())
        })?;
        let next = match cell {
            CellValue::Empty => continue,
            CellValue::Integer(n) if (*n as f64) as i128 != i128::from(*n) => {
                PreparedCell::Text(n.to_string())
            }
            CellValue::Integer(n) => PreparedCell::Number(*n as f64),
            CellValue::Float(n) if !n.is_finite() => {
                let text = cell_text(&n.to_string(), sanitize);
                validate_excel_string(&text)?;
                PreparedCell::Text(text)
            }
            CellValue::Float(n) => PreparedCell::Number(*n),
            CellValue::Bool(flag) => PreparedCell::Bool(*flag),
            CellValue::Text(text) | CellValue::Date(text) | CellValue::DateTime(text) => {
                let safe = cell_text(text, sanitize);
                validate_excel_string(&safe)?;
                PreparedCell::Text(safe)
            }
        };
        prepared.push((col, next));
    }
    Ok(prepared)
}

fn validate_excel_string(text: &str) -> Result<(), SpreadsheetError> {
    if text.encode_utf16().count() > EXCEL_MAX_STRING_UTF16_LEN {
        return Err(write_error(XlsxError::MaxStringLengthExceeded));
    }
    Ok(())
}

fn write_prepared_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    cell: &PreparedCell,
    format: Option<&Format>,
) -> Result<(), SpreadsheetError> {
    let written = match (cell, format) {
        (PreparedCell::Number(n), Some(fmt)) => {
            worksheet.write_number_with_format(row, col, *n, fmt)
        }
        (PreparedCell::Number(n), None) => worksheet.write_number(row, col, *n),
        (PreparedCell::Bool(flag), Some(fmt)) => {
            worksheet.write_boolean_with_format(row, col, *flag, fmt)
        }
        (PreparedCell::Bool(flag), None) => worksheet.write_boolean(row, col, *flag),
        (PreparedCell::Text(text), _) => return write_text_cell(worksheet, row, col, text, format),
    };
    written.map(|_| ()).map_err(write_error)
}

fn write_text_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    text: &str,
    format: Option<&Format>,
) -> Result<(), SpreadsheetError> {
    match format {
        Some(fmt) => worksheet
            .write_string_with_format(row, col, text, fmt)
            .map_err(write_error)
            .map(|_| ()),
        None => worksheet
            .write_string(row, col, text)
            .map_err(write_error)
            .map(|_| ()),
    }
}

fn cell_text(text: &str, sanitize: bool) -> String {
    if sanitize {
        sanitize_spreadsheet_cell(text)
    } else {
        text.to_owned()
    }
}

fn header_style(bold: bool) -> Format {
    let format = Format::new().set_background_color(Color::RGB(0xF1F5F9));
    if bold { format.set_bold() } else { format }
}

fn estimate_width(title: &str, example: Option<&str>) -> f64 {
    let display_len = |text: &str| -> usize {
        text.chars()
            .map(|ch| if ch.is_ascii() { 1 } else { 2 })
            .sum()
    };
    let max_len = display_len(title).max(example.map_or(0, display_len));
    ((max_len as f64) + 4.0).clamp(MIN_COL_WIDTH, MAX_COL_WIDTH)
}

fn write_error(error: XlsxError) -> SpreadsheetError {
    SpreadsheetError::WorkbookWrite(error.to_string())
}
