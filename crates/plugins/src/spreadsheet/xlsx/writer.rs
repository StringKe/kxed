use crate::spreadsheet::xlsx::XlsxOptions;
use crate::spreadsheet::{CellValue, ColumnFormat, SpreadsheetError, TabularSchema};
use kxed_utils::text::sanitize_spreadsheet_cell;
use rust_xlsxwriter::{Color, Format, Workbook, Worksheet, XlsxError};
use std::collections::BTreeSet;
use std::io::{Seek, SeekFrom};
use tempfile::NamedTempFile;

const EXCEL_MAX_SHEET_NAME_CHARS: usize = 31;
const MIN_COL_WIDTH: f64 = 12.0;
const MAX_COL_WIDTH: f64 = 48.0;

struct ActiveSheet {
    index: usize,
    next_row: u32,
    column_formats: Vec<Option<Format>>,
}

/// 纯 Rust 流式多 Sheet XLSX 写入器，支持 `constant_memory` 低内存模式、表头加粗冻结、列宽与数字/日期/百分比格式。
pub struct XlsxWriter {
    workbook: Workbook,
    options: XlsxOptions,
    used_names: BTreeSet<String>,
    active: Option<ActiveSheet>,
}

impl XlsxWriter {
    pub fn new(options: XlsxOptions) -> Self {
        Self {
            workbook: Workbook::new(),
            options,
            used_names: BTreeSet::new(),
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
    pub fn begin_raw_sheet(
        &mut self,
        name: &str,
        headers: &[String],
        formats: &[ColumnFormat],
        widths: &[f64],
    ) -> Result<(), SpreadsheetError> {
        let sheet_name = unique_sheet_name(name, &mut self.used_names);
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
        for (col_index, title) in headers.iter().enumerate() {
            let col = u16::try_from(col_index).map_err(|_| {
                SpreadsheetError::WorkbookWrite("column index exceeds Excel u16 limit".to_owned())
            })?;
            let width = widths
                .get(col_index)
                .copied()
                .unwrap_or_else(|| estimate_width(title, None));
            worksheet
                .set_column_width(col, width)
                .map_err(write_error)?;
            let safe_title = if self.options.sanitize_formulas {
                sanitize_spreadsheet_cell(title)
            } else {
                title.clone()
            };
            worksheet
                .write_string_with_format(0, col, &safe_title, &header_format)
                .map_err(write_error)?;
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
        let sanitize = self.options.sanitize_formulas;
        let worksheet = self
            .workbook
            .worksheet_from_index(active.index)
            .map_err(write_error)?;
        for (col_index, cell) in cells.iter().enumerate() {
            let col = u16::try_from(col_index).map_err(|_| {
                SpreadsheetError::WorkbookWrite("column index exceeds Excel u16 limit".to_owned())
            })?;
            let format = active
                .column_formats
                .get(col_index)
                .and_then(Option::as_ref);
            write_cell(worksheet, row, col, cell, format, sanitize)?;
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

fn write_cell(
    worksheet: &mut Worksheet,
    row: u32,
    col: u16,
    cell: &CellValue,
    format: Option<&Format>,
    sanitize: bool,
) -> Result<(), SpreadsheetError> {
    match cell {
        CellValue::Empty => Ok(()),
        CellValue::Integer(number) => match format {
            Some(fmt) => worksheet
                .write_number_with_format(row, col, *number as f64, fmt)
                .map_err(write_error)
                .map(|_| ()),
            None => worksheet
                .write_number(row, col, *number as f64)
                .map_err(write_error)
                .map(|_| ()),
        },
        CellValue::Float(number) if number.is_finite() => match format {
            Some(fmt) => worksheet
                .write_number_with_format(row, col, *number, fmt)
                .map_err(write_error)
                .map(|_| ()),
            None => worksheet
                .write_number(row, col, *number)
                .map_err(write_error)
                .map(|_| ()),
        },
        CellValue::Float(number) => {
            let text = cell_text(&number.to_string(), sanitize);
            write_text_cell(worksheet, row, col, &text, format)
        }
        CellValue::Bool(flag) => match format {
            Some(fmt) => worksheet
                .write_boolean_with_format(row, col, *flag, fmt)
                .map_err(write_error)
                .map(|_| ()),
            None => worksheet
                .write_boolean(row, col, *flag)
                .map_err(write_error)
                .map(|_| ()),
        },
        CellValue::Text(text) | CellValue::Date(text) | CellValue::DateTime(text) => {
            let safe = cell_text(text, sanitize);
            write_text_cell(worksheet, row, col, &safe, format)
        }
    }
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
    if bold {
        format.set_bold()
    } else {
        format
    }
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

pub(crate) fn unique_sheet_name(raw: &str, used: &mut BTreeSet<String>) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !matches!(ch, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
        .collect();
    let trimmed = cleaned.trim().trim_matches('\'');
    let base = if trimmed.is_empty() {
        "Sheet".to_owned()
    } else {
        trimmed
            .chars()
            .take(EXCEL_MAX_SHEET_NAME_CHARS)
            .collect::<String>()
    };
    if used.insert(base.to_lowercase()) {
        return base;
    }
    for suffix in 2..=999 {
        let tag = format!("_{suffix}");
        let keep = EXCEL_MAX_SHEET_NAME_CHARS.saturating_sub(tag.len());
        let candidate = format!("{}{tag}", base.chars().take(keep).collect::<String>());
        if used.insert(candidate.to_lowercase()) {
            return candidate;
        }
    }
    format!("Sheet_{}", used.len() + 1)
}

fn write_error(error: XlsxError) -> SpreadsheetError {
    SpreadsheetError::WorkbookWrite(error.to_string())
}
