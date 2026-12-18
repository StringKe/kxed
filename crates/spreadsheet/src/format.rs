use crate::SpreadsheetError;
use kxed_utils::text::sanitize_spreadsheet_cell;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const ZIP_LOCAL_HEADER: &[u8] = b"PK\x03\x04";
const ZIP_EMPTY_ARCHIVE: &[u8] = b"PK\x05\x06";
const ZIP_SPANNED_ARCHIVE: &[u8] = b"PK\x07\x08";
const OLE2_HEADER: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// 统一表格文件格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabularFormat {
    Csv,
    Xlsx,
}

impl TabularFormat {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
        }
    }

    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Csv => "text/csv; charset=utf-8",
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        }
    }

    /// 解析格式标识（`csv` / `xlsx`），大小写不敏感。
    pub fn parse_id(raw: &str) -> Result<Self, SpreadsheetError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "csv" => Ok(Self::Csv),
            "xlsx" => Ok(Self::Xlsx),
            other => Err(SpreadsheetError::UnsupportedFormat(other.to_owned())),
        }
    }

    /// 按文件名后缀识别表格格式；支持 `.csv`、`.tsv`、`.xlsx`、`.xls`、`.ods`。
    pub fn from_extension(filename: &str) -> Option<Self> {
        let ext = filename.rsplit('.').next()?.trim().to_ascii_lowercase();
        match ext.as_str() {
            "csv" | "tsv" => Some(Self::Csv),
            "xlsx" | "xls" | "ods" => Some(Self::Xlsx),
            _ => None,
        }
    }

    /// 按文件魔数识别表格格式：ZIP/OLE2 归为 `Xlsx`（工作簿），无 NUL 的 UTF-8 文本归为 `Csv`。
    pub fn detect_magic(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(ZIP_LOCAL_HEADER)
            || bytes.starts_with(ZIP_EMPTY_ARCHIVE)
            || bytes.starts_with(ZIP_SPANNED_ARCHIVE)
            || bytes.starts_with(OLE2_HEADER)
        {
            return Some(Self::Xlsx);
        }
        let body = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
        if body.is_empty() || body.contains(&0) {
            return None;
        }
        let sample_len = body.len().min(4096);
        let sample = &body[..sample_len];
        let utf8_ok = match std::str::from_utf8(sample) {
            Ok(_) => true,
            Err(error) => error.error_len().is_none(),
        };
        utf8_ok.then_some(Self::Csv)
    }

    /// 同时核对可选文件名扩展名与字节魔数；两者冲突时拒绝以防御伪装扩展名上传。
    pub fn detect(filename: Option<&str>, bytes: &[u8]) -> Result<Self, SpreadsheetError> {
        let by_magic = Self::detect_magic(bytes);
        match filename.and_then(Self::from_extension) {
            Some(expected) => match by_magic {
                Some(detected) if detected == expected => Ok(expected),
                detected => Err(SpreadsheetError::FormatMismatch { expected, detected }),
            },
            None => by_magic.ok_or_else(|| {
                SpreadsheetError::UnsupportedFormat(
                    "unable to detect spreadsheet format".to_owned(),
                )
            }),
        }
    }
}

/// 电子表格单元格的强类型值。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum CellValue {
    #[default]
    Empty,
    Text(String),
    Integer(i64),
    Float(f64),
    Bool(bool),
    Date(String),
    DateTime(String),
}

pub(crate) fn exact_integer(value: f64) -> Option<i64> {
    if value.fract() != 0.0 {
        return None;
    }
    i64::try_from(value as i128).ok()
}

impl CellValue {
    pub(crate) fn unsigned(value: u64) -> Self {
        match i64::try_from(value) {
            Ok(number) => Self::Integer(number),
            Err(_) => Self::Text(value.to_string()),
        }
    }

    /// JSON 整数超过 i64 范围时保留十进制文本。对象与数组序列化为紧凑 JSON 文本。
    pub fn from_json(value: &Value) -> Self {
        match value {
            Value::Null => Self::Empty,
            Value::Bool(flag) => Self::Bool(*flag),
            Value::Number(number) => {
                if let Some(int) = number.as_u64() {
                    Self::unsigned(int)
                } else if let Some(int) = number.as_i64() {
                    Self::Integer(int)
                } else if let Some(float) = number.as_f64().filter(|value| value.is_finite()) {
                    Self::Float(float)
                } else {
                    Self::Text(number.to_string())
                }
            }
            Value::String(text) => Self::Text(text.clone()),
            other => Self::Text(other.to_string()),
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty) || matches!(self, Self::Text(text) if text.is_empty())
    }

    /// 转为未清洗的展示文本。
    pub fn to_plain_text(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(text) | Self::Date(text) | Self::DateTime(text) => text.clone(),
            Self::Integer(number) => number.to_string(),
            Self::Float(number) => number.to_string(),
            Self::Bool(flag) => flag.to_string(),
        }
    }

    /// 转为导出文本；开启公式防护时通过 `kxed_utils::text::sanitize_spreadsheet_cell` 阻断公式注入。
    pub fn to_safe_text(&self, sanitize_formulas: bool) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Integer(number) => number.to_string(),
            Self::Float(number) => number.to_string(),
            Self::Bool(flag) => flag.to_string(),
            Self::Text(text) | Self::Date(text) | Self::DateTime(text) => {
                if sanitize_formulas {
                    sanitize_spreadsheet_cell(text)
                } else {
                    text.clone()
                }
            }
        }
    }
}

impl From<String> for CellValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for CellValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<i64> for CellValue {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<f64> for CellValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<bool> for CellValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

/// 解析出的一行原始表格记录，带 1 起源文件起始行号。
#[derive(Clone, Debug, PartialEq)]
pub struct RawRow {
    pub line: u64,
    pub cells: Vec<CellValue>,
}

impl RawRow {
    /// 将该行所有单元格转为原始文本列表。
    pub fn to_text_cells(&self) -> Vec<String> {
        self.cells.iter().map(CellValue::to_plain_text).collect()
    }
}
