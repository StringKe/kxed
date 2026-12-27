mod reader;
#[cfg(test)]
mod reader_tests;
mod writer;
#[cfg(test)]
mod writer_tests;
mod zip_guard;
#[cfg(test)]
mod zip_guard_tests;

pub use reader::XlsxReader;
#[cfg(feature = "object-store")]
pub(crate) use reader::stream_first_sheet_from_tempfile;
pub use writer::XlsxWriter;
pub use zip_guard::{ZipInspection, inspect_zip_bytes};

use crate::SpreadsheetConfig;
use crate::config::{
    DEFAULT_MAX_COLUMNS, DEFAULT_MAX_COMPRESSION_RATIO, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_IMPORT_ROWS, DEFAULT_MAX_SYNC_BYTES,
};

/// XLSX / XLS / ODS 读写与安全预检选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XlsxOptions {
    pub sanitize_formulas: bool,
    pub constant_memory: bool,
    pub freeze_header: bool,
    pub bold_header: bool,
    pub max_bytes: usize,
    pub max_rows: usize,
    pub max_columns: usize,
    pub max_decompressed_bytes: u64,
    pub max_compression_ratio: u32,
}

impl Default for XlsxOptions {
    fn default() -> Self {
        Self {
            sanitize_formulas: true,
            constant_memory: true,
            freeze_header: true,
            bold_header: true,
            max_bytes: DEFAULT_MAX_SYNC_BYTES,
            max_rows: DEFAULT_MAX_IMPORT_ROWS,
            max_columns: DEFAULT_MAX_COLUMNS,
            max_decompressed_bytes: DEFAULT_MAX_DECOMPRESSED_BYTES,
            max_compression_ratio: DEFAULT_MAX_COMPRESSION_RATIO,
        }
    }
}

impl XlsxOptions {
    pub fn from_config(config: &SpreadsheetConfig) -> Self {
        Self {
            sanitize_formulas: config.sanitize_formulas,
            constant_memory: true,
            freeze_header: true,
            bold_header: true,
            max_bytes: config.max_sync_bytes,
            max_rows: config.max_import_rows,
            max_columns: config.max_columns,
            max_decompressed_bytes: config.max_decompressed_bytes,
            max_compression_ratio: config.max_compression_ratio,
        }
    }

    pub fn with_formula_sanitization(mut self, sanitize_formulas: bool) -> Self {
        self.sanitize_formulas = sanitize_formulas;
        self
    }

    pub fn with_constant_memory(mut self, constant_memory: bool) -> Self {
        self.constant_memory = constant_memory;
        self
    }

    pub fn with_freeze_header(mut self, freeze_header: bool) -> Self {
        self.freeze_header = freeze_header;
        self
    }

    pub fn with_bold_header(mut self, bold_header: bool) -> Self {
        self.bold_header = bold_header;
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

    pub fn with_max_decompressed_bytes(mut self, max_decompressed_bytes: u64) -> Self {
        self.max_decompressed_bytes = max_decompressed_bytes;
        self
    }

    pub fn with_max_compression_ratio(mut self, max_compression_ratio: u32) -> Self {
        self.max_compression_ratio = max_compression_ratio;
        self
    }
}
