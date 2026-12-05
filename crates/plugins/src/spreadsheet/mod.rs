//! CSV / XLSX 全链路表格导入导出：统一抽象、公式注入防护、Zip Bomb 预检、标准模板生成、双事务导入与错误回执、SeaORM 强类型集成、游标流式导出、异步大表编排与 Fly 可插拔集成。

pub mod async_job;
mod config;
pub mod csv;
mod ctx;
mod error;
pub mod export;
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
pub mod fly;
mod format;
pub mod import;
mod mapper;
mod schema;
#[cfg(feature = "seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm")))]
pub mod seaorm;
mod tabular;
pub mod template;
#[cfg(feature = "spreadsheet-xlsx")]
#[cfg_attr(docsrs, doc(cfg(feature = "spreadsheet-xlsx")))]
pub mod xlsx;

#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
pub use async_job::AsyncSpreadsheetRunner;
pub use async_job::{
    classify_transfer_size, AsyncExportOutcome, AsyncExportRequest, AsyncImportOutcome,
    AsyncImportRequest, SpreadsheetJobProgress, TransferDispatchMode,
};
#[cfg(feature = "notify")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify")))]
pub use async_job::{notify_job_completed, SpreadsheetJobNotification};
pub use config::{
    SpreadsheetCapability, SpreadsheetConfig, SpreadsheetPlugin, DEFAULT_BATCH_SIZE,
    DEFAULT_DOWNLOAD_URL_LIFETIME, DEFAULT_EXPORT_PAGE_SIZE, DEFAULT_MAX_COLUMNS,
    DEFAULT_MAX_COMPRESSION_RATIO, DEFAULT_MAX_DECOMPRESSED_BYTES, DEFAULT_MAX_EXPORT_ROWS,
    DEFAULT_MAX_IMPORT_ROWS, DEFAULT_MAX_SYNC_BYTES, DEFAULT_MAX_SYNC_ROWS,
};
pub use csv::{CsvOptions, CsvReader, CsvWriter};
pub use ctx::AppCtxSpreadsheet;
pub use error::{spreadsheet_error_of, SpreadsheetError};
pub use export::{CursorPage, ExportAuditEvent, ExportOptions, ExportSheet, StreamingExport};
#[cfg(all(feature = "spreadsheet-xlsx", feature = "livecell-fly"))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(feature = "spreadsheet-xlsx", feature = "livecell-fly")))
)]
pub use fly::XlsxImportFormat;
#[cfg(feature = "livecell-fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly")))]
pub use fly::{fly_transfer_formats, MultiSheetExport, XlsxExportFormat};
pub use format::{CellValue, RawRow, TabularFormat};
pub use import::{
    run_import, BatchApplyOutcome, ImportMode, ImportOptions, ImportReport, ImportRowError,
    ImportedRow, ReceiptColumns,
};
pub use mapper::{FieldIssue, MappedRow, RowMapper};
pub use schema::{
    normalize_header_token, ColumnFormat, ColumnSpec, HeaderResolution, TabularSchema,
};
#[cfg(feature = "seaorm")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm")))]
pub use seaorm::{
    SeaOrmFindFuture, SeaOrmImportCtx, SeaOrmImportStrategy, SeaOrmImporter, SeaOrmRowBinder,
};
pub use tabular::{
    TabularReadOptions, TabularReader, TabularSheet, TabularWriteOptions, TabularWriter,
};
pub use template::TemplateOptions;
#[cfg(feature = "spreadsheet-xlsx")]
#[cfg_attr(docsrs, doc(cfg(feature = "spreadsheet-xlsx")))]
pub use xlsx::{inspect_zip_bytes, XlsxOptions, XlsxReader, XlsxWriter, ZipInspection};
