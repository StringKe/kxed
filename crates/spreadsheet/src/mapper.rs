use crate::{CellValue, HeaderResolution, RawRow};

/// 单行字段校验或映射问题。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldIssue {
    pub field: Option<String>,
    pub message: String,
}

impl FieldIssue {
    pub fn row(message: impl Into<String>) -> Self {
        Self {
            field: None,
            message: message.into(),
        }
    }

    pub fn field(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: Some(field.into()),
            message: message.into(),
        }
    }
}

/// 已按 [`HeaderResolution`] 建立列键映射的单行只读视图。
pub struct MappedRow<'a> {
    pub line: u64,
    pub raw: &'a RawRow,
    resolution: &'a HeaderResolution,
}

impl<'a> MappedRow<'a> {
    pub fn new(raw: &'a RawRow, resolution: &'a HeaderResolution) -> Self {
        Self {
            line: raw.line,
            raw,
            resolution,
        }
    }

    pub fn get(&self, key: &str) -> Option<&'a CellValue> {
        let index = *self.resolution.key_indices.get(key)?;
        self.raw.cells.get(index)
    }

    pub fn text(&self, key: &str) -> Option<String> {
        let value = self.get(key)?;
        if value.is_empty() {
            return None;
        }
        let text = value.to_plain_text();
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    pub fn required_text(&self, key: &str) -> Result<String, FieldIssue> {
        self.text(key)
            .ok_or_else(|| FieldIssue::field(key, "value is required"))
    }

    pub fn parse_i64(&self, key: &str) -> Result<Option<i64>, FieldIssue> {
        match self.get(key) {
            None | Some(CellValue::Empty) => Ok(None),
            Some(CellValue::Integer(value)) => Ok(Some(*value)),
            Some(CellValue::Float(value)) => crate::format::exact_integer(*value)
                .map(Some)
                .ok_or_else(|| FieldIssue::field(key, format!("invalid integer `{value}`"))),
            Some(other) => {
                let raw = other.to_plain_text();
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                trimmed
                    .parse::<i64>()
                    .map(Some)
                    .map_err(|_| FieldIssue::field(key, format!("invalid integer `{trimmed}`")))
            }
        }
    }

    pub fn parse_f64(&self, key: &str) -> Result<Option<f64>, FieldIssue> {
        match self.get(key) {
            None | Some(CellValue::Empty) => Ok(None),
            Some(CellValue::Integer(value)) => Ok(Some(*value as f64)),
            Some(CellValue::Float(value)) if value.is_finite() => Ok(Some(*value)),
            Some(other) => {
                let raw = other.to_plain_text();
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .map(Some)
                    .ok_or_else(|| FieldIssue::field(key, format!("invalid number `{trimmed}`")))
            }
        }
    }

    pub fn parse_bool(&self, key: &str) -> Result<Option<bool>, FieldIssue> {
        match self.get(key) {
            None | Some(CellValue::Empty) => Ok(None),
            Some(CellValue::Bool(flag)) => Ok(Some(*flag)),
            Some(other) => {
                let raw = other.to_plain_text();
                match raw.trim().to_ascii_lowercase().as_str() {
                    "" => Ok(None),
                    "true" | "1" | "yes" | "y" | "是" => Ok(Some(true)),
                    "false" | "0" | "no" | "n" | "否" => Ok(Some(false)),
                    other => Err(FieldIssue::field(key, format!("invalid boolean `{other}`"))),
                }
            }
        }
    }
}

/// 将规范化行流映射为强类型业务模型的统一 trait。
pub trait RowMapper<T> {
    fn map_row(&self, row: &MappedRow<'_>) -> Result<T, Vec<FieldIssue>>;
}

impl<T, F> RowMapper<T> for F
where
    F: Fn(&MappedRow<'_>) -> Result<T, Vec<FieldIssue>>,
{
    fn map_row(&self, row: &MappedRow<'_>) -> Result<T, Vec<FieldIssue>> {
        self(row)
    }
}
