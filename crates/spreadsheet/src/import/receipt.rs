#[cfg(feature = "xlsx")]
use crate::ColumnFormat;
use crate::csv::{CsvOptions, CsvWriter};
use crate::schema::{
    RECEIPT_ERROR_HEADER_PREFIX, RECEIPT_LINE_HEADER_PREFIX, is_reserved_receipt_header,
    normalize_header_token,
};
#[cfg(feature = "xlsx")]
use crate::xlsx::{XlsxOptions, XlsxWriter};
use crate::{CellValue, SpreadsheetError, TabularFormat};
use serde::{Deserialize, Serialize};

const DEFAULT_LINE_HEADER: &str = "__kxed_receipt_line__(行号)";
const DEFAULT_ERROR_HEADER: &str = "__kxed_receipt_error__(错误原因)";
const ENGLISH_LINE_HEADER: &str = "__kxed_receipt_line__(Row)";
const ENGLISH_ERROR_HEADER: &str = "__kxed_receipt_error__(Error)";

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
            line_header: DEFAULT_LINE_HEADER.to_owned(),
            error_header: DEFAULT_ERROR_HEADER.to_owned(),
            sheet_name: "导入失败回执".to_owned(),
            sanitize_formulas: true,
        }
    }
}

impl ReceiptColumns {
    pub fn english() -> Self {
        Self {
            line_header: ENGLISH_LINE_HEADER.to_owned(),
            error_header: ENGLISH_ERROR_HEADER.to_owned(),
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

struct ReceiptLayout {
    headers: Vec<String>,
    prepend_line: bool,
    prepend_error: bool,
    existing_reserved_line: Option<usize>,
    existing_reserved_error: Option<usize>,
}

impl ReceiptLayout {
    fn build(source_headers: &[String], columns: &ReceiptColumns) -> Self {
        let line_norm = normalize_header_token(&columns.line_header);
        let error_norm = normalize_header_token(&columns.error_header);
        let normalized_source: Vec<String> = source_headers
            .iter()
            .map(|header| normalize_header_token(header))
            .collect();

        let existing_line =
            find_matching_header(&normalized_source, &line_norm, RECEIPT_LINE_HEADER_PREFIX);
        let existing_error =
            find_matching_header(&normalized_source, &error_norm, RECEIPT_ERROR_HEADER_PREFIX);

        let prepend_line = existing_line.is_none();
        let prepend_error = existing_error.is_none() && error_norm != line_norm;
        let existing_reserved_line =
            existing_line.filter(|&idx| is_reserved_receipt_header(&normalized_source[idx]));
        let existing_reserved_error =
            existing_error.filter(|&idx| is_reserved_receipt_header(&normalized_source[idx]));

        let mut headers = Vec::with_capacity(
            source_headers.len() + usize::from(prepend_line) + usize::from(prepend_error),
        );
        if prepend_line {
            headers.push(columns.line_header.clone());
        }
        if prepend_error {
            headers.push(columns.error_header.clone());
        }
        headers.extend(source_headers.iter().cloned());

        Self {
            headers,
            prepend_line,
            prepend_error,
            existing_reserved_line,
            existing_reserved_error,
        }
    }

    fn row_cells(&self, error: &ImportRowError, source_len: usize) -> Vec<CellValue> {
        let reason = match &error.field {
            Some(field) => format!("{field}: {}", error.message),
            None => error.message.clone(),
        };
        let mut row = Vec::with_capacity(self.headers.len());
        if self.prepend_line {
            row.push(CellValue::Integer(error.line as i64));
        }
        if self.prepend_error {
            row.push(CellValue::Text(reason.clone()));
        }
        for index in 0..source_len {
            if self.existing_reserved_line == Some(index) {
                row.push(CellValue::Integer(error.line as i64));
            } else if self.existing_reserved_error == Some(index) {
                row.push(CellValue::Text(reason.clone()));
            } else {
                let text = error.raw_values.get(index).cloned().unwrap_or_default();
                if text.is_empty() {
                    row.push(CellValue::Empty);
                } else {
                    row.push(CellValue::Text(text));
                }
            }
        }
        row
    }
}

fn find_matching_header(
    normalized_headers: &[String],
    target_norm: &str,
    reserved_prefix: &str,
) -> Option<usize> {
    let target_is_reserved = target_norm.starts_with(reserved_prefix);
    normalized_headers.iter().position(|candidate| {
        candidate == target_norm || (target_is_reserved && candidate.starts_with(reserved_prefix))
    })
}

impl ImportReport {
    pub fn is_clean(&self) -> bool {
        self.failed_rows == 0 && !self.rolled_back
    }

    /// 生成带保留回执附列的错误行回执文件（支持 CSV / XLSX），所有文本默认防公式注入。
    pub fn render_error_receipt(&self, format: TabularFormat) -> Result<Vec<u8>, SpreadsheetError> {
        self.render_error_receipt_with(format, &ReceiptColumns::default())
    }

    /// 按自定义附列名称生成错误行回执文件。
    pub fn render_error_receipt_with(
        &self,
        format: TabularFormat,
        columns: &ReceiptColumns,
    ) -> Result<Vec<u8>, SpreadsheetError> {
        let layout = ReceiptLayout::build(&self.headers, columns);
        match format {
            TabularFormat::Csv => {
                let csv_options = CsvOptions::default()
                    .with_bom(true)
                    .with_formula_sanitization(columns.sanitize_formulas);
                let mut writer = CsvWriter::new(Vec::new(), csv_options);
                writer.write_header(&layout.headers)?;
                for error in &self.errors {
                    let row = layout.row_cells(error, self.headers.len());
                    writer.write_row(&row)?;
                }
                writer.into_inner()
            }
            TabularFormat::Xlsx => render_xlsx_receipt(self, &layout, columns),
        }
    }
}

#[cfg(feature = "xlsx")]
fn render_xlsx_receipt(
    report: &ImportReport,
    layout: &ReceiptLayout,
    columns: &ReceiptColumns,
) -> Result<Vec<u8>, SpreadsheetError> {
    let options = XlsxOptions::default()
        .with_formula_sanitization(columns.sanitize_formulas)
        .with_constant_memory(true);
    let mut writer = XlsxWriter::new(options);
    let mut formats = vec![ColumnFormat::General; layout.headers.len()];
    let mut widths = vec![18.0; layout.headers.len()];
    let mut offset = 0;
    if layout.prepend_line {
        formats[offset] = ColumnFormat::Integer;
        widths[offset] = 10.0;
        offset += 1;
    }
    if layout.prepend_error {
        formats[offset] = ColumnFormat::Text;
        widths[offset] = 38.0;
        offset += 1;
    }
    if let Some(index) = layout.existing_reserved_line {
        formats[offset + index] = ColumnFormat::Integer;
        widths[offset + index] = 10.0;
    }
    if let Some(index) = layout.existing_reserved_error {
        formats[offset + index] = ColumnFormat::Text;
        widths[offset + index] = 38.0;
    }
    writer.begin_raw_sheet(&columns.sheet_name, &layout.headers, &formats, &widths)?;
    for error in &report.errors {
        let row = layout.row_cells(error, report.headers.len());
        writer.write_row(&row)?;
    }
    writer.finish_bytes()
}

#[cfg(not(feature = "xlsx"))]
fn render_xlsx_receipt(
    _report: &ImportReport,
    _layout: &ReceiptLayout,
    _columns: &ReceiptColumns,
) -> Result<Vec<u8>, SpreadsheetError> {
    Err(SpreadsheetError::UnsupportedFormat(
        "xlsx error receipt requires the `spreadsheet-xlsx` feature".to_owned(),
    ))
}
