mod reader;
mod writer;

pub use reader::CsvReader;
pub use writer::CsvWriter;

use crate::spreadsheet::config::{
    DEFAULT_MAX_COLUMNS, DEFAULT_MAX_IMPORT_ROWS, DEFAULT_MAX_SYNC_BYTES,
};
use crate::spreadsheet::SpreadsheetConfig;

/// 流式 RFC 4180 CSV 读写选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsvOptions {
    pub delimiter: u8,
    pub write_bom: bool,
    pub sanitize_formulas: bool,
    pub max_bytes: usize,
    pub max_rows: usize,
    pub max_columns: usize,
}

impl Default for CsvOptions {
    fn default() -> Self {
        Self {
            delimiter: b',',
            write_bom: true,
            sanitize_formulas: true,
            max_bytes: DEFAULT_MAX_SYNC_BYTES,
            max_rows: DEFAULT_MAX_IMPORT_ROWS,
            max_columns: DEFAULT_MAX_COLUMNS,
        }
    }
}

impl CsvOptions {
    pub fn from_config(config: &SpreadsheetConfig) -> Self {
        Self {
            delimiter: b',',
            write_bom: config.write_bom,
            sanitize_formulas: config.sanitize_formulas,
            max_bytes: config.max_sync_bytes,
            max_rows: config.max_import_rows,
            max_columns: config.max_columns,
        }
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

    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    pub fn with_max_rows(mut self, max_rows: usize) -> Self {
        self.max_rows = max_rows;
        self
    }

    pub fn with_max_columns(mut self, max_columns: usize) -> Self {
        self.max_columns = max_columns;
        self
    }
}
