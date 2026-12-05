//! Fly 可插拔表格导入导出格式抽象：默认内置零外部重依赖的 CSV 编解码，可注册任意格式（如 XLSX）。

use super::sheet::{self, Sheet, SheetError};
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 下载文件名、MIME 类型与逐块产出的字节流；某块为 `Err` 时下载必须中断。
pub struct TransferDownload {
    pub filename: String,
    pub content_type: String,
    pub body: BoxStream<'static, Result<Vec<u8>, String>>,
}

/// 导出列的规范键与展示标题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportColumn {
    pub name: String,
    pub label: String,
}

/// 多 Sheet 同步导出的单张工作表载荷。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportSheetPayload {
    pub name: String,
    pub columns: Vec<ExportColumn>,
    pub rows: Vec<Vec<String>>,
}

impl ExportSheetPayload {
    pub fn new(
        name: impl Into<String>,
        columns: Vec<ExportColumn>,
        rows: Vec<Vec<String>>,
    ) -> Self {
        Self {
            name: name.into(),
            columns,
            rows,
        }
    }
}

/// 导入模板列的字段名、标签与是否必填。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateColumn {
    pub name: String,
    pub label: String,
    pub required: bool,
}

/// 失败行回执的单条明细。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportErrorRow {
    pub line: u64,
    pub reason: String,
    pub cells: Vec<String>,
}

/// 单次导出流式编码会话：CSV 每批立即产块，XLSX 等容器格式在 `finish` 时封包吐出。
pub trait ExportSession: Send {
    fn write_rows(&mut self, rows: Vec<Vec<String>>) -> Result<Vec<u8>, String>;

    fn finish(self: Box<Self>) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }
}

/// 可插拔导出格式：统一驱动列表导出、标准导入模板下载与失败行错误回执下载。
pub trait ExportFormat: Send + Sync {
    fn id(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn extension(&self) -> &'static str;
    fn content_type(&self) -> &'static str;

    fn begin(
        &self,
        sheet_name: &str,
        columns: &[ExportColumn],
    ) -> Result<(Vec<u8>, Box<dyn ExportSession>), String>;

    fn render_template(
        &self,
        sheet_name: &str,
        columns: &[TemplateColumn],
    ) -> Result<Vec<u8>, String>;

    fn render_error_receipt(
        &self,
        sheet_name: &str,
        headers: &[String],
        rows: &[ImportErrorRow],
    ) -> Result<Vec<u8>, String>;

    fn supports_multi_sheet(&self) -> bool {
        false
    }

    fn export_multi_sheet(&self, sheets: &[ExportSheetPayload]) -> Result<Vec<u8>, String> {
        let Some(first) = sheets.first() else {
            return Err("multi-sheet export requires at least one sheet".to_owned());
        };
        if sheets.len() > 1 {
            return Err(format!(
                "export format `{}` does not support multiple sheets",
                self.id()
            ));
        }
        let (mut out, mut session) = self.begin(&first.name, &first.columns)?;
        out.extend(session.write_rows(first.rows.clone())?);
        out.extend(session.finish()?);
        Ok(out)
    }
}

/// 可插拔导入格式：按扩展名或文件魔数接管解析，返回统一的 [`Sheet`]。
pub trait ImportFormat: Send + Sync {
    fn id(&self) -> &'static str;
    fn extensions(&self) -> &'static [&'static str];
    fn mime_types(&self) -> &'static [&'static str];
    fn accepts(&self, filename: Option<&str>, bytes: &[u8]) -> bool;
    fn parse(&self, bytes: &[u8]) -> Result<Sheet, SheetError>;
}

/// 内置零额外依赖 CSV 导出格式。
#[derive(Clone, Copy, Debug, Default)]
pub struct CsvExportFormat;

struct CsvExportSession;

impl ExportSession for CsvExportSession {
    fn write_rows(&mut self, rows: Vec<Vec<String>>) -> Result<Vec<u8>, String> {
        Ok(sheet::write_rows(rows))
    }
}

impl ExportFormat for CsvExportFormat {
    fn id(&self) -> &'static str {
        "csv"
    }

    fn label(&self) -> &'static str {
        "CSV"
    }

    fn extension(&self) -> &'static str {
        "csv"
    }

    fn content_type(&self) -> &'static str {
        "text/csv; charset=utf-8"
    }

    fn begin(
        &self,
        _sheet_name: &str,
        columns: &[ExportColumn],
    ) -> Result<(Vec<u8>, Box<dyn ExportSession>), String> {
        let headers: Vec<String> = columns
            .iter()
            .map(|col| {
                if col.label.trim().is_empty() {
                    col.name.clone()
                } else {
                    col.label.clone()
                }
            })
            .collect();
        Ok((sheet::header_chunk(&headers), Box::new(CsvExportSession)))
    }

    fn render_template(
        &self,
        _sheet_name: &str,
        columns: &[TemplateColumn],
    ) -> Result<Vec<u8>, String> {
        let names: Vec<String> = columns.iter().map(|col| col.name.clone()).collect();
        Ok(sheet::header_chunk(&names))
    }

    fn render_error_receipt(
        &self,
        _sheet_name: &str,
        headers: &[String],
        rows: &[ImportErrorRow],
    ) -> Result<Vec<u8>, String> {
        let mut receipt_headers = Vec::with_capacity(headers.len() + 2);
        receipt_headers.push("Row".to_owned());
        receipt_headers.push("Error".to_owned());
        receipt_headers.extend(headers.iter().cloned());
        let mut out = sheet::header_chunk(&receipt_headers);
        let encoded_rows = rows.iter().map(|row| {
            let mut cells = Vec::with_capacity(headers.len() + 2);
            cells.push(row.line.to_string());
            cells.push(kxed_utils::text::sanitize_spreadsheet_cell(&row.reason));
            for index in 0..headers.len() {
                let raw = row.cells.get(index).map_or("", String::as_str);
                cells.push(kxed_utils::text::sanitize_spreadsheet_cell(raw));
            }
            cells
        });
        out.extend(sheet::write_rows(encoded_rows));
        Ok(out)
    }
}

/// 内置零额外依赖 CSV 导入格式。
#[derive(Clone, Copy, Debug, Default)]
pub struct CsvImportFormat;

impl ImportFormat for CsvImportFormat {
    fn id(&self) -> &'static str {
        "csv"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &[".csv"]
    }

    fn mime_types(&self) -> &'static [&'static str] {
        &["text/csv"]
    }

    fn accepts(&self, filename: Option<&str>, bytes: &[u8]) -> bool {
        if bytes.starts_with(b"PK\x03\x04")
            || bytes.starts_with(b"PK\x05\x06")
            || bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1")
        {
            return false;
        }
        match filename {
            Some(name) => {
                let lower = name.to_ascii_lowercase();
                lower.ends_with(".csv") || !lower.contains('.')
            }
            None => true,
        }
    }

    fn parse(&self, bytes: &[u8]) -> Result<Sheet, SheetError> {
        sheet::parse(bytes)
    }
}

/// 可插拔导出与导入格式注册表，默认只含内置 CSV 以保持零重依赖与完全向后兼容。
#[derive(Clone)]
pub struct TransferFormats {
    exports: Vec<Arc<dyn ExportFormat>>,
    imports: Vec<Arc<dyn ImportFormat>>,
}

impl Default for TransferFormats {
    fn default() -> Self {
        Self::csv_only()
    }
}

impl TransferFormats {
    pub fn csv_only() -> Self {
        Self {
            exports: vec![Arc::new(CsvExportFormat)],
            imports: vec![Arc::new(CsvImportFormat)],
        }
    }

    /// 注册或覆盖同名导出格式。
    pub fn with_export(mut self, format: impl ExportFormat + 'static) -> Self {
        let format: Arc<dyn ExportFormat> = Arc::new(format);
        if let Some(slot) = self
            .exports
            .iter_mut()
            .find(|existing| existing.id() == format.id())
        {
            *slot = format;
        } else {
            self.exports.push(format);
        }
        self
    }

    /// 注册或覆盖同名导入格式。
    pub fn with_import(mut self, format: impl ImportFormat + 'static) -> Self {
        let format: Arc<dyn ImportFormat> = Arc::new(format);
        if let Some(slot) = self
            .imports
            .iter_mut()
            .find(|existing| existing.id() == format.id())
        {
            *slot = format;
        } else {
            self.imports.push(format);
        }
        self
    }

    pub fn export_formats(&self) -> &[Arc<dyn ExportFormat>] {
        &self.exports
    }

    pub fn import_formats(&self) -> &[Arc<dyn ImportFormat>] {
        &self.imports
    }

    pub fn find_export(&self, id: &str) -> Option<&Arc<dyn ExportFormat>> {
        let needle = id.trim().to_ascii_lowercase();
        self.exports
            .iter()
            .find(|format| format.id().eq_ignore_ascii_case(&needle))
    }

    /// 优先匹配非 CSV 的二进制/专用格式，再回退到 CSV；确保 ZIP 容器不会被文本解析器误接管。
    pub fn find_import(
        &self,
        filename: Option<&str>,
        bytes: &[u8],
    ) -> Option<&Arc<dyn ImportFormat>> {
        self.imports
            .iter()
            .filter(|format| format.id() != "csv")
            .find(|format| format.accepts(filename, bytes))
            .or_else(|| {
                self.imports
                    .iter()
                    .find(|format| format.accepts(filename, bytes))
            })
    }

    /// 生成 HTML `<input type="file" accept="...">` 属性值。
    pub fn accept_attribute(&self) -> String {
        let mut tokens = Vec::new();
        for format in &self.imports {
            for ext in format.extensions() {
                if !tokens.iter().any(|item| item == ext) {
                    tokens.push((*ext).to_owned());
                }
            }
            for mime in format.mime_types() {
                if !tokens.iter().any(|item| item == mime) {
                    tokens.push((*mime).to_owned());
                }
            }
        }
        if tokens.is_empty() {
            ".csv,text/csv".to_owned()
        } else {
            tokens.join(",")
        }
    }
}
