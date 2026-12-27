mod receipt;
#[cfg(test)]
mod tests;

pub use receipt::{ImportReport, ImportRowError, ReceiptColumns};

use crate::{
    FieldIssue, MappedRow, RowMapper, SpreadsheetConfig, SpreadsheetError, TabularReadOptions,
    TabularReader, TabularSchema,
};
use serde::{Deserialize, Serialize};
use std::future::Future;

/// 导入事务模式：全回滚或分批/逐行容错提交。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// 任一行校验或落库失败时整份回滚，不保留部分成功数据。
    AllOrNothing,
    /// 按批或逐行提交，记录失败行清单，其余合法行正常落库。
    #[default]
    PartialCommit,
}

/// 表格导入运行选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportOptions {
    pub mode: ImportMode,
    pub batch_size: usize,
    pub delimiter: u8,
    pub max_bytes: usize,
    pub max_rows: usize,
    pub max_columns: usize,
    pub max_decompressed_bytes: u64,
    pub max_compression_ratio: u32,
    pub sanitize_formulas: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        let config = SpreadsheetConfig::default();
        Self::from_config(&config)
    }
}

impl ImportOptions {
    pub fn from_config(config: &SpreadsheetConfig) -> Self {
        Self {
            mode: ImportMode::PartialCommit,
            batch_size: config.batch_size,
            delimiter: b',',
            max_bytes: config.max_sync_bytes,
            max_rows: config.max_sync_rows,
            max_columns: config.max_columns,
            max_decompressed_bytes: config.max_decompressed_bytes,
            max_compression_ratio: config.max_compression_ratio,
            sanitize_formulas: config.sanitize_formulas,
        }
    }

    pub fn with_mode(mut self, mode: ImportMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size.max(1);
        self
    }

    pub fn with_delimiter(mut self, delimiter: u8) -> Self {
        self.delimiter = delimiter;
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

    pub(crate) fn read_options(&self) -> TabularReadOptions {
        TabularReadOptions::default()
            .with_delimiter(self.delimiter)
            .with_max_bytes(self.max_bytes)
            .with_max_rows(self.max_rows)
            .with_max_columns(self.max_columns)
            .with_max_decompressed_bytes(self.max_decompressed_bytes)
            .with_max_compression_ratio(self.max_compression_ratio)
    }
}

/// 经 `RowMapper` 校验通过的待落库行。
#[derive(Clone, Debug)]
pub struct ImportedRow<T> {
    pub line: u64,
    pub value: T,
    pub raw_values: Vec<String>,
}

/// 单批写入回调返回的执行结果。
#[derive(Clone, Debug, Default)]
pub struct BatchApplyOutcome {
    pub succeeded: usize,
    pub errors: Vec<ImportRowError>,
}

/// 解析原始字节并按 schema 校验映射，按 [`ImportMode`] 分批提交写入。
pub async fn run_import<T, M, F, Fut>(
    filename: Option<&str>,
    bytes: &[u8],
    schema: &TabularSchema,
    options: &ImportOptions,
    mapper: &M,
    mut apply_batch: F,
) -> Result<ImportReport, SpreadsheetError>
where
    M: RowMapper<T>,
    F: FnMut(Vec<ImportedRow<T>>) -> Fut,
    Fut: Future<Output = Result<BatchApplyOutcome, SpreadsheetError>>,
{
    let sheet = TabularReader::read_bytes(filename, bytes, options.read_options())?;
    let resolution = schema.resolve_headers(&sheet.headers)?;
    let total_rows = sheet.rows.len();
    let mut valid_rows = Vec::with_capacity(total_rows);
    let mut errors = Vec::new();
    for raw in &sheet.rows {
        let mapped = MappedRow::new(raw, &resolution);
        match mapper.map_row(&mapped) {
            Ok(value) => valid_rows.push(ImportedRow {
                line: raw.line,
                value,
                raw_values: raw.to_text_cells(),
            }),
            Err(issues) => errors.push(issues_to_error(raw.line, raw.to_text_cells(), issues)),
        }
    }
    if options.mode == ImportMode::AllOrNothing && !errors.is_empty() {
        return Ok(ImportReport {
            total_rows,
            succeeded_rows: 0,
            failed_rows: errors.len(),
            rolled_back: true,
            ignored_columns: resolution.ignored,
            headers: sheet.headers,
            errors,
        });
    }
    let mut succeeded_rows = 0;
    let mut rolled_back = false;
    match options.mode {
        ImportMode::AllOrNothing => {
            if !valid_rows.is_empty() {
                let outcome = apply_batch(valid_rows).await?;
                if outcome.errors.is_empty() {
                    succeeded_rows = outcome.succeeded;
                } else {
                    rolled_back = true;
                    errors.extend(outcome.errors);
                }
            }
        }
        ImportMode::PartialCommit => {
            let chunk_size = options.batch_size.max(1);
            let mut iter = valid_rows.into_iter();
            loop {
                let chunk: Vec<ImportedRow<T>> = iter.by_ref().take(chunk_size).collect();
                if chunk.is_empty() {
                    break;
                }
                let outcome = apply_batch(chunk).await?;
                succeeded_rows += outcome.succeeded;
                errors.extend(outcome.errors);
            }
        }
    }
    Ok(ImportReport {
        total_rows,
        succeeded_rows,
        failed_rows: errors.len(),
        rolled_back,
        ignored_columns: resolution.ignored,
        headers: sheet.headers,
        errors,
    })
}

pub(crate) fn issues_to_error(
    line: u64,
    raw_values: Vec<String>,
    issues: Vec<FieldIssue>,
) -> ImportRowError {
    if issues.len() == 1 {
        let issue = issues.into_iter().next().unwrap();
        return ImportRowError {
            line,
            field: issue.field,
            message: issue.message,
            raw_values,
        };
    }
    let combined = issues
        .iter()
        .map(|issue| match &issue.field {
            Some(field) => format!("{field}: {}", issue.message),
            None => issue.message.clone(),
        })
        .collect::<Vec<_>>()
        .join("; ");
    ImportRowError {
        line,
        field: None,
        message: combined,
        raw_values,
    }
}
