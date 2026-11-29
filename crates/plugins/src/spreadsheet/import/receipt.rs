use crate::spreadsheet::csv::{CsvOptions, CsvWriter};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::xlsx::{XlsxOptions, XlsxWriter};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::ColumnFormat;
use crate::spreadsheet::{CellValue, SpreadsheetError, TabularFormat};
use serde::{Deserialize, Serialize};

/// 单行导入失败明细（保留原始单元格文本以生成可修改重传的错误回执文件）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRowError {
    pub line: u64,
    pub field: Option<String>,
    pub message: String,
    pub raw_values: Vec<String>,
}

/// 错误回执文件的附列列名配置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptColumns {
    pub line_header: String,
    pub error_header: String,
    pub sheet_name: String,
    pub sanitize_formulas: bool,
}

impl Default for ReceiptColumns {
    fn default() -> Self {
        Self {
            line_header: "行号".to_owned(),
            error_header: "错误原因".to_owned(),
            sheet_name: "导入失败回执".to_owned(),
            sanitize_formulas: true,
        }
    }
}

impl ReceiptColumns {
    pub fn english() -> Self {
        Self {
            line_header: "Row".to_owned(),
            error_header: "Error".to_owned(),
            sheet_name: "Import Errors".to_owned(),
            sanitize_formulas: true,
        }
    }
}

/// 结构化导入结果报告。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub total_rows: usize,
    pub succeeded_rows: usize,
    pub failed_rows: usize,
    pub rolled_back: bool,
    pub ignored_columns: Vec<String>,
    pub headers: Vec<String>,
    pub errors: Vec<ImportRowError>,
}

impl ImportReport {
    pub fn is_clean(&self) -> bool {
        self.failed_rows == 0 && !self.rolled_back
    }

    /// 生成带「行号」「错误原因」附列的错误行回执文件（支持 CSV / XLSX），所有文本默认防公式注入。
    pub fn render_error_receipt(&self, format: TabularFormat) -> Result<Vec<u8>, SpreadsheetError> {
        self.render_error_receipt_with(format, &ReceiptColumns::default())
    }

    /// 按自定义附列名称生成错误行回执文件。
    pub fn render_error_receipt_with(
        &self,
        format: TabularFormat,
        columns: &ReceiptColumns,
    ) -> Result<Vec<u8>, SpreadsheetError> {
        let mut headers = Vec::with_capacity(self.headers.len() + 2);
        headers.push(columns.line_header.clone());
        headers.push(columns.error_header.clone());
        headers.extend(self.headers.iter().cloned());
        match format {
            TabularFormat::Csv => {
                let csv_options = CsvOptions::default()
                    .with_bom(true)
                    .with_formula_sanitization(columns.sanitize_formulas);
                let mut writer = CsvWriter::new(Vec::new(), csv_options);
                writer.write_header(&headers)?;
                for error in &self.errors {
                    let row = receipt_row(error, self.headers.len());
                    writer.write_row(&row)?;
                }
                writer.into_inner()
            }
            TabularFormat::Xlsx => render_xlsx_receipt(self, &headers, columns),
        }
    }
}

fn receipt_row(error: &ImportRowError, header_len: usize) -> Vec<CellValue> {
    let mut row = Vec::with_capacity(header_len + 2);
    row.push(CellValue::Integer(error.line as i64));
    let reason = match &error.field {
        Some(field) => format!("{field}: {}", error.message),
        None => error.message.clone(),
    };
    row.push(CellValue::Text(reason));
    for index in 0..header_len {
        let text = error.raw_values.get(index).cloned().unwrap_or_default();
        if text.is_empty() {
            row.push(CellValue::Empty);
        } else {
            row.push(CellValue::Text(text));
        }
    }
    row
}

#[cfg(feature = "spreadsheet-xlsx")]
fn render_xlsx_receipt(
    report: &ImportReport,
    headers: &[String],
    columns: &ReceiptColumns,
) -> Result<Vec<u8>, SpreadsheetError> {
    let options = XlsxOptions::default()
        .with_formula_sanitization(columns.sanitize_formulas)
        .with_constant_memory(true);
    let mut writer = XlsxWriter::new(options);
    let mut formats = Vec::with_capacity(headers.len());
    formats.push(ColumnFormat::Integer);
    formats.push(ColumnFormat::Text);
    formats.resize(headers.len(), ColumnFormat::General);
    let mut widths = Vec::with_capacity(headers.len());
    widths.push(10.0);
    widths.push(38.0);
    widths.resize(headers.len(), 18.0);
    writer.begin_raw_sheet(&columns.sheet_name, headers, &formats, &widths)?;
    for error in &report.errors {
        let row = receipt_row(error, report.headers.len());
        writer.write_row(&row)?;
    }
    writer.finish_bytes()
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
fn render_xlsx_receipt(
    _report: &ImportReport,
    _headers: &[String],
    _columns: &ReceiptColumns,
) -> Result<Vec<u8>, SpreadsheetError> {
    Err(SpreadsheetError::UnsupportedFormat(
        "xlsx error receipt requires the `spreadsheet-xlsx` feature".to_owned(),
    ))
}
