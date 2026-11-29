use crate::spreadsheet::TabularFormat;
use axum::http::StatusCode;
use kxed_core::AppErr;
use thiserror::Error;

/// 电子表格编解码、校验、安全预检与导入导出管线的统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum SpreadsheetError {
    #[error("unsupported spreadsheet format: {0}")]
    UnsupportedFormat(String),

    #[error("spreadsheet format mismatch: expected {expected:?}, detected {detected:?}")]
    FormatMismatch {
        expected: TabularFormat,
        detected: Option<TabularFormat>,
    },

    #[error("sync import limit exceeded (bytes={bytes}/{max_bytes}, rows={rows:?}/{max_rows})")]
    SyncLimitExceeded {
        bytes: usize,
        max_bytes: usize,
        rows: Option<usize>,
        max_rows: usize,
    },

    #[error("spreadsheet zip bomb protection triggered: {reason}")]
    ZipBomb { reason: String },

    #[error("spreadsheet column count {count} exceeds limit {max}")]
    TooManyColumns { count: usize, max: usize },

    #[error("spreadsheet row count exceeds limit {max}")]
    TooManyRows { max: usize },

    #[error("spreadsheet has no header row")]
    EmptyHeader,

    #[error("spreadsheet header column {index} is blank")]
    BlankHeaderColumn { index: usize },

    #[error("spreadsheet header column `{name}` appears more than once")]
    DuplicateHeaderColumn { name: String },

    #[error("spreadsheet is missing required columns: {}", missing.join(", "))]
    MissingRequiredHeaders { missing: Vec<String> },

    #[error("spreadsheet row {line} is not valid UTF-8")]
    InvalidUtf8 { line: u64 },

    #[error("malformed CSV at line {line}: {detail}")]
    MalformedCsv { line: u64, detail: String },

    #[error("workbook read failed: {0}")]
    WorkbookRead(String),

    #[error("workbook write failed: {0}")]
    WorkbookWrite(String),

    #[error("export row count exceeds limit {max_rows}")]
    ExportLimitExceeded { max_rows: u64 },

    #[error("row {line} mapping failed: {message}")]
    RowMapping { line: u64, message: String },

    #[error("spreadsheet I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("spreadsheet object storage error: {0}")]
    Storage(String),

    #[error("spreadsheet database error: {0}")]
    Database(String),

    #[error("spreadsheet async task error: {0}")]
    Task(String),

    #[error("spreadsheet notification error: {0}")]
    Notification(String),

    #[error("invalid spreadsheet input: {0}")]
    InvalidInput(String),
}

impl SpreadsheetError {
    /// 对应 HTTP 状态码：格式、安全预检、行列超限与表头校验失败统一返回 422，同步体积超限返回 413。
    pub fn status(&self) -> StatusCode {
        match self {
            Self::SyncLimitExceeded { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            Self::UnsupportedFormat(_)
            | Self::FormatMismatch { .. }
            | Self::ZipBomb { .. }
            | Self::TooManyColumns { .. }
            | Self::TooManyRows { .. }
            | Self::EmptyHeader
            | Self::BlankHeaderColumn { .. }
            | Self::DuplicateHeaderColumn { .. }
            | Self::MissingRequiredHeaders { .. }
            | Self::InvalidUtf8 { .. }
            | Self::MalformedCsv { .. }
            | Self::WorkbookRead(_)
            | Self::ExportLimitExceeded { .. }
            | Self::RowMapping { .. }
            | Self::InvalidInput(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Storage(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::WorkbookWrite(_)
            | Self::Io(_)
            | Self::Database(_)
            | Self::Task(_)
            | Self::Notification(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// 结构化错误码，遵守全仓错误码词表。
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::SyncLimitExceeded { .. } => "file_too_large",
            Self::UnsupportedFormat(_) | Self::FormatMismatch { .. } => "invalid_format",
            Self::ZipBomb { .. }
            | Self::TooManyColumns { .. }
            | Self::TooManyRows { .. }
            | Self::ExportLimitExceeded { .. } => "invalid_limit",
            Self::EmptyHeader
            | Self::BlankHeaderColumn { .. }
            | Self::DuplicateHeaderColumn { .. }
            | Self::MissingRequiredHeaders { .. }
            | Self::InvalidUtf8 { .. }
            | Self::MalformedCsv { .. }
            | Self::WorkbookRead(_)
            | Self::RowMapping { .. }
            | Self::InvalidInput(_) => "spreadsheet_invalid",
            Self::WorkbookWrite(_) => "encode_failed",
            Self::Storage(_) => "object_store_unavailable",
            Self::Database(_) => "database_failed",
            Self::Task(_) => "task_failed",
            Self::Notification(_) => "notify_failed",
            Self::Io(_) => "app_error",
        }
    }
}

/// 将 [`SpreadsheetError`] 映射为 [`AppErr`]。
pub fn spreadsheet_error_of(error: SpreadsheetError) -> AppErr {
    let status = error.status();
    let code = error.error_code();
    AppErr::new(status, error.to_string()).with_code(code)
}

impl From<SpreadsheetError> for AppErr {
    fn from(error: SpreadsheetError) -> Self {
        spreadsheet_error_of(error)
    }
}

#[cfg(test)]
mod tests {
    use super::SpreadsheetError;
    use kxed_core::{AppErr, StatusCode};

    #[test]
    fn spreadsheet_input_errors_map_to_domain_error_code() {
        let error = AppErr::from(SpreadsheetError::EmptyHeader);
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code(), Some("spreadsheet_invalid"));
    }
}
