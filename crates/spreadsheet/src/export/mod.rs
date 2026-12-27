mod csv_stream;
mod stream;
#[cfg(test)]
mod stream_tests;
mod xlsx_stream;

#[cfg(feature = "object-store")]
pub(crate) use csv_stream::{encode_csv_header, encode_csv_rows};
#[cfg(feature = "object-store")]
pub(crate) use stream::CursorTracker;
#[cfg(all(feature = "xlsx", feature = "object-store"))]
pub(crate) use xlsx_stream::{TempFileChunkReader, export_xlsx_tempfile};

use crate::config::{DEFAULT_EXPORT_PAGE_SIZE, DEFAULT_MAX_EXPORT_ROWS};
use crate::{CellValue, SpreadsheetConfig, SpreadsheetError, TabularFormat, TabularSchema};
use kxed_core::http::Response;
use std::future::Future;

/// 游标分页拉取结果。
#[derive(Clone, Debug, Default)]
pub struct CursorPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

/// 附加静态工作表（用于 XLSX 多 Sheet 导出，如「汇总概览」「口径说明」）。
#[derive(Clone, Debug)]
pub struct ExportSheet {
    pub schema: TabularSchema,
    pub rows: Vec<Vec<CellValue>>,
}

impl ExportSheet {
    pub fn new(schema: TabularSchema, rows: Vec<Vec<CellValue>>) -> Self {
        Self { schema, rows }
    }
}

/// 导出审计事件载荷，在流完成或中断时回调业务审计记录器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportAuditEvent {
    pub format: TabularFormat,
    pub filename: String,
    pub row_count: u64,
    pub elapsed_ms: u64,
    pub succeeded: bool,
}

/// 流式导出选项。
#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: TabularFormat,
    pub filename: String,
    pub max_rows: u64,
    pub page_size: usize,
    pub delimiter: u8,
    pub write_bom: bool,
    pub sanitize_formulas: bool,
    pub leading_sheets: Vec<ExportSheet>,
    pub trailing_sheets: Vec<ExportSheet>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: TabularFormat::Csv,
            filename: "export.csv".to_owned(),
            max_rows: DEFAULT_MAX_EXPORT_ROWS,
            page_size: DEFAULT_EXPORT_PAGE_SIZE,
            delimiter: b',',
            write_bom: true,
            sanitize_formulas: true,
            leading_sheets: Vec::new(),
            trailing_sheets: Vec::new(),
        }
    }
}

impl ExportOptions {
    pub fn from_config(config: &SpreadsheetConfig, format: TabularFormat, stem: &str) -> Self {
        Self {
            format,
            filename: format!("{stem}.{}", format.extension()),
            max_rows: config.max_export_rows,
            page_size: config.export_page_size,
            delimiter: b',',
            write_bom: config.write_bom,
            sanitize_formulas: config.sanitize_formulas,
            leading_sheets: Vec::new(),
            trailing_sheets: Vec::new(),
        }
    }

    pub fn with_format(mut self, format: TabularFormat) -> Self {
        self.format = format;
        self
    }

    pub fn with_filename(mut self, filename: impl Into<String>) -> Self {
        self.filename = filename.into();
        self
    }

    pub fn with_max_rows(mut self, max_rows: u64) -> Self {
        self.max_rows = max_rows;
        self
    }

    pub fn with_page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    pub fn with_delimiter(mut self, delimiter: u8) -> Self {
        self.delimiter = delimiter;
        self
    }

    pub fn with_bom(mut self, write_bom: bool) -> Self {
        self.write_bom = write_bom;
        self
    }

    pub fn with_formula_sanitization(mut self, sanitize_formulas: bool) -> Self {
        self.sanitize_formulas = sanitize_formulas;
        self
    }

    pub fn with_leading_sheet(mut self, sheet: ExportSheet) -> Self {
        self.leading_sheets.push(sheet);
        self
    }

    pub fn with_trailing_sheet(mut self, sheet: ExportSheet) -> Self {
        self.trailing_sheets.push(sheet);
        self
    }
}

/// 游标分页流式导出器：CSV 逐块流式吐出，XLSX 走 `constant_memory` 落临时缓冲区再分块流式回传。
pub struct StreamingExport;

impl StreamingExport {
    /// 结合游标分页流式输出 HTTP 下载响应（自带 `Content-Disposition`、`Content-Type`、行数护栏与导出审计回调）。
    pub async fn response<T, Fetch, FetchFut, Map, Audit>(
        options: ExportOptions,
        schema: TabularSchema,
        initial_cursor: Option<String>,
        fetch_page: Fetch,
        map_row: Map,
        on_audit: Audit,
    ) -> Result<Response, SpreadsheetError>
    where
        T: Send + 'static,
        Fetch: FnMut(Option<String>, usize) -> FetchFut + Send + 'static,
        FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>> + Send + 'static,
        Map: Fn(&T) -> Vec<CellValue> + Send + Sync + 'static,
        Audit: Fn(ExportAuditEvent) + Send + Sync + 'static,
    {
        stream::export_response(
            options,
            schema,
            initial_cursor,
            fetch_page,
            map_row,
            on_audit,
        )
        .await
    }

    /// 结合游标分页将结果编码为完整字节与总行数（用于异步后台任务写 `object-store` 或测试）。
    pub async fn to_bytes<T, Fetch, FetchFut, Map>(
        options: ExportOptions,
        schema: TabularSchema,
        initial_cursor: Option<String>,
        fetch_page: Fetch,
        map_row: Map,
    ) -> Result<(Vec<u8>, u64), SpreadsheetError>
    where
        Fetch: FnMut(Option<String>, usize) -> FetchFut,
        FetchFut: Future<Output = Result<CursorPage<T>, SpreadsheetError>>,
        Map: Fn(&T) -> Vec<CellValue>,
    {
        stream::export_bytes(options, schema, initial_cursor, fetch_page, map_row).await
    }
}
