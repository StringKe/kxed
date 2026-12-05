//! Fly 管理后台开箱即用的单 Sheet 与多 Sheet XLSX 导出格式适配器（启用 `spreadsheet-xlsx` 时走 `XlsxWriter` 并额外提供 `XlsxImportFormat`）。

#[cfg(feature = "spreadsheet-xlsx")]
mod import;
#[cfg(any(not(feature = "spreadsheet-xlsx"), test))]
mod ooxml;
#[cfg(test)]
mod tests;

#[cfg(feature = "spreadsheet-xlsx")]
pub use import::XlsxImportFormat;

use crate::spreadsheet::SpreadsheetConfig;
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::{
    xlsx::{XlsxOptions, XlsxWriter},
    CellValue, ColumnFormat, ColumnSpec, TabularFormat, TabularSchema, TemplateOptions,
};
use kxed_livecell::fly::resource::transfer::{
    ExportColumn, ExportFormat, ExportSession, ExportSheetPayload, ImportErrorRow, TemplateColumn,
    TransferFormats,
};

pub(super) const XLSX_MIME: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Fly 后台 XLSX 导出格式：支持单 Sheet 流式导出、多 Sheet 同步导出、标准模板与失败行回执导出。
#[derive(Clone, Debug)]
pub struct XlsxExportFormat {
    sanitize_formulas: bool,
}

impl Default for XlsxExportFormat {
    fn default() -> Self {
        Self {
            sanitize_formulas: true,
        }
    }
}

impl XlsxExportFormat {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_config(config: &SpreadsheetConfig) -> Self {
        Self {
            sanitize_formulas: config.sanitize_formulas,
        }
    }

    pub fn with_formula_sanitization(mut self, sanitize_formulas: bool) -> Self {
        self.sanitize_formulas = sanitize_formulas;
        self
    }

    /// 同步导出单 Sheet 或多 Sheet 工作簿为完整 `.xlsx` 字节流。
    pub fn export_sheets(&self, sheets: &[ExportSheetPayload]) -> Result<Vec<u8>, String> {
        if sheets.is_empty() {
            return Err("xlsx export requires at least one sheet".to_owned());
        }
        #[cfg(feature = "spreadsheet-xlsx")]
        {
            write_sheets_with_xlsxwriter(sheets, self.sanitize_formulas)
        }
        #[cfg(not(feature = "spreadsheet-xlsx"))]
        {
            ooxml::encode_xlsx_workbook(sheets, self.sanitize_formulas)
        }
    }
}

/// 多 Sheet 同步导出构建器：按顺序组装多张工作表并输出 `.xlsx` 字节流。
#[derive(Clone, Debug, Default)]
pub struct MultiSheetExport {
    sheets: Vec<ExportSheetPayload>,
}

impl MultiSheetExport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sheet(
        mut self,
        name: impl Into<String>,
        columns: Vec<ExportColumn>,
        rows: Vec<Vec<String>>,
    ) -> Self {
        self.sheets
            .push(ExportSheetPayload::new(name, columns, rows));
        self
    }

    pub fn sheet_from_headers(
        mut self,
        name: impl Into<String>,
        headers: &[&str],
        rows: Vec<Vec<String>>,
    ) -> Self {
        let columns = headers
            .iter()
            .map(|header| ExportColumn {
                name: (*header).to_owned(),
                label: (*header).to_owned(),
            })
            .collect();
        self.sheets
            .push(ExportSheetPayload::new(name, columns, rows));
        self
    }

    pub fn sheets(&self) -> &[ExportSheetPayload] {
        &self.sheets
    }

    pub fn render(&self, format: &dyn ExportFormat) -> Result<Vec<u8>, String> {
        format.export_multi_sheet(&self.sheets)
    }

    pub fn render_xlsx(&self, format: &XlsxExportFormat) -> Result<Vec<u8>, String> {
        format.export_sheets(&self.sheets)
    }
}

#[cfg(feature = "spreadsheet-xlsx")]
struct XlsxFlySession {
    writer: XlsxWriter,
}

#[cfg(feature = "spreadsheet-xlsx")]
impl ExportSession for XlsxFlySession {
    fn write_rows(&mut self, rows: Vec<Vec<String>>) -> Result<Vec<u8>, String> {
        for row in rows {
            let cells: Vec<CellValue> = row.into_iter().map(text_to_cell).collect();
            self.writer
                .write_row(&cells)
                .map_err(|error| error.to_string())?;
        }
        Ok(Vec::new())
    }

    fn finish(self: Box<Self>) -> Result<Vec<u8>, String> {
        self.writer
            .finish_bytes()
            .map_err(|error| error.to_string())
    }
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
struct OoxmlFlySession {
    sheet: ExportSheetPayload,
    sanitize_formulas: bool,
}

#[cfg(not(feature = "spreadsheet-xlsx"))]
impl ExportSession for OoxmlFlySession {
    fn write_rows(&mut self, rows: Vec<Vec<String>>) -> Result<Vec<u8>, String> {
        self.sheet.rows.extend(rows);
        Ok(Vec::new())
    }

    fn finish(self: Box<Self>) -> Result<Vec<u8>, String> {
        ooxml::encode_xlsx_workbook(&[self.sheet], self.sanitize_formulas)
    }
}

impl ExportFormat for XlsxExportFormat {
    fn id(&self) -> &'static str {
        "xlsx"
    }

    fn label(&self) -> &'static str {
        "Excel (.xlsx)"
    }

    fn extension(&self) -> &'static str {
        "xlsx"
    }

    fn content_type(&self) -> &'static str {
        XLSX_MIME
    }

    fn begin(
        &self,
        sheet_name: &str,
        columns: &[ExportColumn],
    ) -> Result<(Vec<u8>, Box<dyn ExportSession>), String> {
        #[cfg(feature = "spreadsheet-xlsx")]
        {
            let options = XlsxOptions::default()
                .with_formula_sanitization(self.sanitize_formulas)
                .with_constant_memory(true);
            let mut writer = XlsxWriter::new(options);
            let headers: Vec<String> = columns.iter().map(|col| col.name.clone()).collect();
            let formats = vec![ColumnFormat::General; headers.len()];
            let widths = vec![18.0; headers.len()];
            writer
                .begin_raw_sheet(sheet_name, &headers, &formats, &widths)
                .map_err(|error| error.to_string())?;
            Ok((Vec::new(), Box::new(XlsxFlySession { writer })))
        }
        #[cfg(not(feature = "spreadsheet-xlsx"))]
        {
            let sheet = ExportSheetPayload::new(sheet_name, columns.to_vec(), Vec::new());
            Ok((
                Vec::new(),
                Box::new(OoxmlFlySession {
                    sheet,
                    sanitize_formulas: self.sanitize_formulas,
                }),
            ))
        }
    }

    fn render_template(
        &self,
        sheet_name: &str,
        columns: &[TemplateColumn],
    ) -> Result<Vec<u8>, String> {
        #[cfg(feature = "spreadsheet-xlsx")]
        {
            let mut schema = TabularSchema::new(sheet_name);
            for column in columns {
                let mut spec = ColumnSpec::new(&column.name, &column.label);
                if column.required {
                    spec = spec.required();
                }
                schema = schema.column(spec);
            }
            let options = TemplateOptions::default()
                .with_keys_as_headers(true)
                .with_example_row(false);
            schema
                .render_template_with(TabularFormat::Xlsx, &options)
                .map_err(|error| error.to_string())
        }
        #[cfg(not(feature = "spreadsheet-xlsx"))]
        {
            let export_cols: Vec<ExportColumn> = columns
                .iter()
                .map(|column| ExportColumn {
                    name: column.name.clone(),
                    label: column.label.clone(),
                })
                .collect();
            let sheet = ExportSheetPayload::new(sheet_name, export_cols, Vec::new());
            ooxml::encode_xlsx_workbook(&[sheet], self.sanitize_formulas)
        }
    }

    fn render_error_receipt(
        &self,
        sheet_name: &str,
        headers: &[String],
        rows: &[ImportErrorRow],
    ) -> Result<Vec<u8>, String> {
        #[cfg(feature = "spreadsheet-xlsx")]
        {
            import::render_error_receipt_xlsx(sheet_name, headers, rows, self.sanitize_formulas)
        }
        #[cfg(not(feature = "spreadsheet-xlsx"))]
        {
            let mut receipt_cols = Vec::with_capacity(headers.len() + 2);
            receipt_cols.push(ExportColumn {
                name: "Row".to_owned(),
                label: "Row".to_owned(),
            });
            receipt_cols.push(ExportColumn {
                name: "Error".to_owned(),
                label: "Error".to_owned(),
            });
            for header in headers {
                receipt_cols.push(ExportColumn {
                    name: header.clone(),
                    label: header.clone(),
                });
            }
            let receipt_rows: Vec<Vec<String>> = rows
                .iter()
                .map(|row| {
                    let mut cells = Vec::with_capacity(headers.len() + 2);
                    cells.push(row.line.to_string());
                    cells.push(row.reason.clone());
                    for index in 0..headers.len() {
                        cells.push(row.cells.get(index).cloned().unwrap_or_default());
                    }
                    cells
                })
                .collect();
            let sheet =
                ExportSheetPayload::new(format!("{sheet_name}-errors"), receipt_cols, receipt_rows);
            self.export_sheets(&[sheet])
        }
    }

    fn supports_multi_sheet(&self) -> bool {
        true
    }

    fn export_multi_sheet(&self, sheets: &[ExportSheetPayload]) -> Result<Vec<u8>, String> {
        self.export_sheets(sheets)
    }
}

/// 构造包含默认 CSV 与开箱即用 XLSX 导出能力的 Fly [`TransferFormats`]（启用 `spreadsheet-xlsx` 时含 XLSX 导入）。
pub fn fly_transfer_formats(config: &SpreadsheetConfig) -> TransferFormats {
    let formats = TransferFormats::csv_only().with_export(XlsxExportFormat::from_config(config));
    #[cfg(feature = "spreadsheet-xlsx")]
    let formats = formats.with_import(XlsxImportFormat::from_config(config));
    formats
}

#[cfg(feature = "spreadsheet-xlsx")]
fn write_sheets_with_xlsxwriter(
    sheets: &[ExportSheetPayload],
    sanitize_formulas: bool,
) -> Result<Vec<u8>, String> {
    let options = XlsxOptions::default()
        .with_formula_sanitization(sanitize_formulas)
        .with_constant_memory(true);
    let mut writer = XlsxWriter::new(options);
    for sheet in sheets {
        let headers: Vec<String> = sheet.columns.iter().map(|col| col.name.clone()).collect();
        let formats = vec![ColumnFormat::General; headers.len()];
        let widths = vec![18.0; headers.len()];
        writer
            .begin_raw_sheet(&sheet.name, &headers, &formats, &widths)
            .map_err(|error| error.to_string())?;
        for row in &sheet.rows {
            let cells: Vec<CellValue> = row.iter().cloned().map(text_to_cell).collect();
            writer
                .write_row(&cells)
                .map_err(|error| error.to_string())?;
        }
    }
    writer.finish_bytes().map_err(|error| error.to_string())
}

#[cfg(feature = "spreadsheet-xlsx")]
fn text_to_cell(text: String) -> CellValue {
    if text.is_empty() {
        CellValue::Empty
    } else {
        CellValue::Text(text)
    }
}
