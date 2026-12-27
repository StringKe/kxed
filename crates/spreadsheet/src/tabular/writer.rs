use crate::csv::{CsvOptions, CsvWriter};
#[cfg(feature = "xlsx")]
use crate::xlsx::{XlsxOptions, XlsxWriter};
use crate::{CellValue, SpreadsheetConfig, SpreadsheetError, TabularFormat, TabularSchema};
use serde_json::Value;

/// 统一写入选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabularWriteOptions {
    pub delimiter: u8,
    pub write_bom: bool,
    pub sanitize_formulas: bool,
    pub constant_memory: bool,
    pub freeze_header: bool,
    pub bold_header: bool,
}

impl Default for TabularWriteOptions {
    fn default() -> Self {
        Self {
            delimiter: b',',
            write_bom: true,
            sanitize_formulas: true,
            constant_memory: true,
            freeze_header: true,
            bold_header: true,
        }
    }
}

impl TabularWriteOptions {
    pub fn from_config(config: &SpreadsheetConfig) -> Self {
        Self {
            write_bom: config.write_bom,
            sanitize_formulas: config.sanitize_formulas,
            ..Self::default()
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

    pub fn with_constant_memory(mut self, constant_memory: bool) -> Self {
        self.constant_memory = constant_memory;
        self
    }
}

/// 统一表格写入器：按 [`TabularFormat`] 无缝切换 CSV 与 XLSX 输出。
pub struct TabularWriter {
    format: TabularFormat,
    active_keys: Vec<String>,
    inner: WriterBackend,
}

enum WriterBackend {
    Csv(CsvWriter<Vec<u8>>),
    #[cfg(feature = "xlsx")]
    Xlsx(Box<XlsxWriter>),
}

impl TabularWriter {
    pub fn new(
        format: TabularFormat,
        schema: &TabularSchema,
        options: TabularWriteOptions,
    ) -> Result<Self, SpreadsheetError> {
        let active_keys: Vec<String> = schema
            .columns
            .iter()
            .map(|column| column.key.clone())
            .collect();
        match format {
            TabularFormat::Csv => {
                let csv_options = CsvOptions::default()
                    .with_delimiter(options.delimiter)
                    .with_bom(options.write_bom)
                    .with_formula_sanitization(options.sanitize_formulas);
                let mut writer = CsvWriter::new(Vec::new(), csv_options);
                let headers: Vec<String> = schema
                    .columns
                    .iter()
                    .map(|column| column.title.clone())
                    .collect();
                writer.write_header(&headers)?;
                Ok(Self {
                    format,
                    active_keys,
                    inner: WriterBackend::Csv(writer),
                })
            }
            TabularFormat::Xlsx => {
                #[cfg(feature = "xlsx")]
                {
                    let xlsx_options = XlsxOptions::default()
                        .with_formula_sanitization(options.sanitize_formulas)
                        .with_constant_memory(options.constant_memory)
                        .with_freeze_header(options.freeze_header)
                        .with_bold_header(options.bold_header);
                    let mut writer = XlsxWriter::new(xlsx_options);
                    writer.begin_sheet(schema)?;
                    Ok(Self {
                        format,
                        active_keys,
                        inner: WriterBackend::Xlsx(Box::new(writer)),
                    })
                }
                #[cfg(not(feature = "xlsx"))]
                {
                    Err(SpreadsheetError::UnsupportedFormat(
                        "xlsx writing requires the `spreadsheet-xlsx` feature".to_owned(),
                    ))
                }
            }
        }
    }

    pub const fn format(&self) -> TabularFormat {
        self.format
    }

    /// 切换并追加一张新的工作表（仅 XLSX 支持多 Sheet）。
    pub fn add_sheet(&mut self, schema: &TabularSchema) -> Result<(), SpreadsheetError> {
        match &mut self.inner {
            WriterBackend::Csv(_) => {
                let _ = schema;
                Err(SpreadsheetError::InvalidInput(
                    "CSV format supports only a single sheet".to_owned(),
                ))
            }
            #[cfg(feature = "xlsx")]
            WriterBackend::Xlsx(writer) => {
                let next_keys: Vec<String> = schema
                    .columns
                    .iter()
                    .map(|column| column.key.clone())
                    .collect();
                writer.begin_sheet(schema)?;
                self.active_keys = next_keys;
                Ok(())
            }
        }
    }

    /// 写入一行强类型单元格。
    pub fn write_row(&mut self, cells: &[CellValue]) -> Result<(), SpreadsheetError> {
        match &mut self.inner {
            WriterBackend::Csv(writer) => writer.write_row(cells),
            #[cfg(feature = "xlsx")]
            WriterBackend::Xlsx(writer) => writer.write_row(cells),
        }
    }

    /// 按当前工作表的列键清单从 JSON 对象取值并写入一行。
    pub fn write_json_row(&mut self, record: &Value) -> Result<(), SpreadsheetError> {
        let cells: Vec<CellValue> = self
            .active_keys
            .iter()
            .map(|key| lookup_json_path(record, key).map_or(CellValue::Empty, CellValue::from_json))
            .collect();
        self.write_row(&cells)
    }

    /// 结束写入并返回完整文件字节。
    pub fn finish_bytes(self) -> Result<Vec<u8>, SpreadsheetError> {
        match self.inner {
            WriterBackend::Csv(writer) => writer.into_inner(),
            #[cfg(feature = "xlsx")]
            WriterBackend::Xlsx(writer) => (*writer).finish_bytes(),
        }
    }
}

fn lookup_json_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .try_fold(value, |current, segment| current.get(segment))
}
