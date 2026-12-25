#![cfg_attr(docsrs, feature(doc_cfg))]

//! CSV / XLSX 全链路表格导入导出：统一抽象、公式注入防护、Zip Bomb 预检、标准模板生成、双事务导入与错误回执、SeaORM 强类型集成、游标流式导出、异步大表编排与 Fly 可插拔集成。

pub mod async_job;
mod config;
pub mod csv;
mod ctx;
mod error;
pub mod export;
#[cfg(feature = "fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
pub mod fly;
mod format;
pub mod import;
mod mapper;
mod schema;
#[cfg(feature = "seaorm")]
pub mod seaorm;
#[cfg(any(feature = "xlsx", feature = "fly"))]
mod sheet_names;
mod tabular;
pub mod template;
#[cfg(feature = "xlsx")]
pub mod xlsx;

#[cfg(feature = "object-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
pub use async_job::AsyncSpreadsheetRunner;
pub use async_job::{
    AsyncExportOutcome, AsyncExportRequest, AsyncImportOutcome, AsyncImportRequest,
    SpreadsheetJobProgress, TransferDispatchMode, classify_transfer_size,
};
#[cfg(feature = "notify")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify")))]
pub use async_job::{SpreadsheetJobNotification, notify_job_completed};
pub use config::{
    DEFAULT_BATCH_SIZE, DEFAULT_DOWNLOAD_URL_LIFETIME, DEFAULT_EXPORT_PAGE_SIZE,
    DEFAULT_MAX_COLUMNS, DEFAULT_MAX_COMPRESSION_RATIO, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_EXPORT_ROWS, DEFAULT_MAX_IMPORT_ROWS, DEFAULT_MAX_SYNC_BYTES,
    DEFAULT_MAX_SYNC_ROWS, SpreadsheetCapability, SpreadsheetConfig, SpreadsheetPlugin,
};
pub use csv::{CsvOptions, CsvReader, CsvWriter};
pub use ctx::AppCtxSpreadsheet;
pub use error::{SpreadsheetError, spreadsheet_error_of};
pub use export::{CursorPage, ExportAuditEvent, ExportOptions, ExportSheet, StreamingExport};
#[cfg(all(feature = "xlsx", feature = "fly"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "xlsx", feature = "fly"))))]
pub use fly::XlsxImportFormat;
#[cfg(feature = "fly")]
#[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
pub use fly::{MultiSheetExport, XlsxExportFormat, fly_transfer_formats};
pub use format::{CellValue, RawRow, TabularFormat};
pub use import::{
    BatchApplyOutcome, ImportMode, ImportOptions, ImportReport, ImportRowError, ImportedRow,
    ReceiptColumns, run_import,
};
pub use mapper::{FieldIssue, MappedRow, RowMapper};
pub use schema::{
    ColumnFormat, ColumnSpec, HeaderResolution, TabularSchema, normalize_header_token,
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
#[cfg(feature = "xlsx")]
#[cfg_attr(docsrs, doc(cfg(feature = "xlsx")))]
pub use xlsx::{XlsxOptions, XlsxReader, XlsxWriter, ZipInspection, inspect_zip_bytes};
