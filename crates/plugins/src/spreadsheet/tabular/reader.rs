use crate::spreadsheet::csv::{CsvOptions, CsvReader};
#[cfg(feature = "spreadsheet-xlsx")]
use crate::spreadsheet::xlsx::{XlsxOptions, XlsxReader};
use crate::spreadsheet::{RawRow, SpreadsheetConfig, SpreadsheetError, TabularFormat};

/// 统一读取选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabularReadOptions {
    pub delimiter: u8,
    pub max_bytes: usize,
    pub max_rows: usize,
    pub max_columns: usize,
    pub max_decompressed_bytes: u64,
    pub max_compression_ratio: u32,
}

impl Default for TabularReadOptions {
    fn default() -> Self {
        let config = SpreadsheetConfig::default();
        Self::from_config(&config)
    }
}

impl TabularReadOptions {
    pub fn from_config(config: &SpreadsheetConfig) -> Self {
        Self {
            delimiter: b',',
            max_bytes: config.max_sync_bytes,
            max_rows: config.max_import_rows,
            max_columns: config.max_columns,
            max_decompressed_bytes: config.max_decompressed_bytes,
            max_compression_ratio: config.max_compression_ratio,
        }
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
}

/// 读取后的单张工作表数据。
#[derive(Clone, Debug, PartialEq)]
pub struct TabularSheet {
    pub format: TabularFormat,
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<RawRow>,
}

/// 统一表格读取入口：自动校验扩展名与魔数，统一产出规范化行集合。
pub struct TabularReader;

impl TabularReader {
    /// 读取首张工作表（CSV 直接读取整表，XLSX/XLS/ODS 读取首个 Sheet）。
    pub fn read_bytes(
        filename: Option<&str>,
        bytes: &[u8],
        options: TabularReadOptions,
    ) -> Result<TabularSheet, SpreadsheetError> {
        let format = TabularFormat::detect(filename, bytes)?;
        match format {
            TabularFormat::Csv => {
                let csv_options = CsvOptions::default()
                    .with_delimiter(options.delimiter)
                    .with_max_bytes(options.max_bytes)
                    .with_max_rows(options.max_rows)
                    .with_max_columns(options.max_columns);
                let (headers, rows) = CsvReader::from_bytes(bytes, csv_options)?.read_all()?;
                Ok(TabularSheet {
                    format,
                    name: filename.unwrap_or("Sheet1").to_owned(),
                    headers,
                    rows,
                })
            }
            TabularFormat::Xlsx => Self::read_workbook_sheet(bytes, None, options),
        }
    }

    /// 按工作表名读取工作簿中的指定 Sheet（CSV 忽略表名直接读取整表）。
    pub fn read_sheet_by_name(
        filename: Option<&str>,
        bytes: &[u8],
        sheet_name: &str,
        options: TabularReadOptions,
    ) -> Result<TabularSheet, SpreadsheetError> {
        let format = TabularFormat::detect(filename, bytes)?;
        match format {
            TabularFormat::Csv => Self::read_bytes(filename, bytes, options),
            TabularFormat::Xlsx => Self::read_workbook_sheet(bytes, Some(sheet_name), options),
        }
    }

    /// 列出全部工作表名。
    pub fn list_sheets(
        filename: Option<&str>,
        bytes: &[u8],
        options: TabularReadOptions,
    ) -> Result<Vec<String>, SpreadsheetError> {
        let format = TabularFormat::detect(filename, bytes)?;
        match format {
            TabularFormat::Csv => Ok(vec![filename.unwrap_or("Sheet1").to_owned()]),
            TabularFormat::Xlsx => {
                #[cfg(feature = "spreadsheet-xlsx")]
                {
                    let xlsx_options = XlsxOptions::default()
                        .with_max_bytes(options.max_bytes)
                        .with_max_rows(options.max_rows)
                        .with_max_columns(options.max_columns)
                        .with_max_decompressed_bytes(options.max_decompressed_bytes)
                        .with_max_compression_ratio(options.max_compression_ratio);
                    let reader = XlsxReader::from_bytes(bytes, xlsx_options)?;
                    Ok(reader.sheet_names())
                }
                #[cfg(not(feature = "spreadsheet-xlsx"))]
                {
                    let _ = options;
                    Err(SpreadsheetError::UnsupportedFormat(
                        "xlsx reading requires the `spreadsheet-xlsx` feature".to_owned(),
                    ))
                }
            }
        }
    }

    fn read_workbook_sheet(
        bytes: &[u8],
        sheet_name: Option<&str>,
        options: TabularReadOptions,
    ) -> Result<TabularSheet, SpreadsheetError> {
        #[cfg(feature = "spreadsheet-xlsx")]
        {
            let xlsx_options = XlsxOptions::default()
                .with_max_bytes(options.max_bytes)
                .with_max_rows(options.max_rows)
                .with_max_columns(options.max_columns)
                .with_max_decompressed_bytes(options.max_decompressed_bytes)
                .with_max_compression_ratio(options.max_compression_ratio);
            let mut reader = XlsxReader::from_bytes(bytes, xlsx_options)?;
            let name = match sheet_name {
                Some(name) => name.to_owned(),
                None => reader
                    .sheet_names()
                    .into_iter()
                    .next()
                    .ok_or(SpreadsheetError::EmptyHeader)?,
            };
            let (headers, rows) = reader.read_sheet(&name)?;
            Ok(TabularSheet {
                format: TabularFormat::Xlsx,
                name,
                headers,
                rows,
            })
        }
        #[cfg(not(feature = "spreadsheet-xlsx"))]
        {
            let _ = (bytes, sheet_name, options);
            Err(SpreadsheetError::UnsupportedFormat(
                "xlsx reading requires the `spreadsheet-xlsx` feature".to_owned(),
            ))
        }
    }
}
