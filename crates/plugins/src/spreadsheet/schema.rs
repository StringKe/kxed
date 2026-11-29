use crate::spreadsheet::SpreadsheetError;
use kxed_utils::text::normalize_nfkc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 列展示与 Excel 数字格式声明。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColumnFormat {
    #[default]
    General,
    Text,
    Integer,
    Decimal(u8),
    Currency(String),
    Percent(u8),
    Date,
    DateTime,
    Custom(String),
}

impl ColumnFormat {
    /// 生成 Excel `num_format` 字符串；`General` 返回 `None`。
    pub fn excel_num_format(&self) -> Option<String> {
        match self {
            Self::General => None,
            Self::Text => Some("@".to_owned()),
            Self::Integer => Some("#,##0".to_owned()),
            Self::Decimal(scale) => Some(decimal_pattern(*scale)),
            Self::Currency(symbol) => Some(format!("{symbol}#,##0.00")),
            Self::Percent(scale) => Some(percent_pattern(*scale)),
            Self::Date => Some("yyyy-mm-dd".to_owned()),
            Self::DateTime => Some("yyyy-mm-dd hh:mm:ss".to_owned()),
            Self::Custom(pattern) => Some(pattern.clone()),
        }
    }
}

fn decimal_pattern(scale: u8) -> String {
    if scale == 0 {
        return "#,##0".to_owned();
    }
    format!("#,##0.{}", "0".repeat(usize::from(scale.min(8))))
}

fn percent_pattern(scale: u8) -> String {
    if scale == 0 {
        return "0%".to_owned();
    }
    format!("0.{}%", "0".repeat(usize::from(scale.min(8))))
}

/// 单列元信息：统一驱动 CSV/XLSX 导出、模板生成与导入表头别名匹配。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub key: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub format: ColumnFormat,
    pub width: Option<f64>,
    pub required: bool,
    pub sensitive: bool,
    pub example: Option<String>,
    pub description: Option<String>,
    pub allowed_values: Vec<String>,
}

impl ColumnSpec {
    pub fn new(key: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            aliases: Vec::new(),
            format: ColumnFormat::General,
            width: None,
            required: false,
            sensitive: false,
            example: None,
            description: None,
            allowed_values: Vec::new(),
        }
    }

    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.aliases.push(alias.into());
        self
    }

    pub fn aliases<I, S>(mut self, aliases: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.aliases.extend(aliases.into_iter().map(Into::into));
        self
    }

    pub fn format(mut self, format: ColumnFormat) -> Self {
        self.format = format;
        self
    }

    pub fn width(mut self, width: f64) -> Self {
        self.width = Some(width);
        self
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn sensitive(mut self) -> Self {
        self.sensitive = true;
        self
    }

    pub fn example(mut self, example: impl Into<String>) -> Self {
        self.example = Some(example.into());
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn allowed_values<I, S>(mut self, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowed_values = values.into_iter().map(Into::into).collect();
        self
    }
}

/// 一次表头规范化与别名映射的解析结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderResolution {
    /// 与原始表头等长：命中 schema 列时给出规范 `ColumnSpec::key`，未知列为 `None`。
    pub mapped: Vec<Option<String>>,
    /// 规范键到原始列下标的快速查找表。
    pub key_indices: BTreeMap<String, usize>,
    /// 未命中任何 schema 列而被忽略的原始列名。
    pub ignored: Vec<String>,
}

/// 统一表格模式声明：一次声明复用于导出、模板生成与导入解析。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabularSchema {
    pub name: String,
    pub columns: Vec<ColumnSpec>,
    pub notes: Vec<String>,
}

impl TabularSchema {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            columns: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn column(mut self, column: ColumnSpec) -> Self {
        self.columns.push(column);
        self
    }

    pub fn columns(mut self, columns: impl IntoIterator<Item = ColumnSpec>) -> Self {
        self.columns.extend(columns);
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// 规范化原始表头（去 BOM、NFKC、忽略大小写与必填标记 `*`）并映射至 schema 列键；拦截空列名、重复列与缺失必填列。
    pub fn resolve_headers(
        &self,
        raw_headers: &[String],
    ) -> Result<HeaderResolution, SpreadsheetError> {
        if raw_headers.is_empty() {
            return Err(SpreadsheetError::EmptyHeader);
        }
        let mut lookup: BTreeMap<String, String> = BTreeMap::new();
        for column in &self.columns {
            lookup.insert(normalize_header_token(&column.key), column.key.clone());
            lookup.insert(normalize_header_token(&column.title), column.key.clone());
            for alias in &column.aliases {
                lookup.insert(normalize_header_token(alias), column.key.clone());
            }
        }
        let mut seen_raw = BTreeSet::new();
        let mut seen_keys = BTreeSet::new();
        let mut mapped = Vec::with_capacity(raw_headers.len());
        let mut key_indices = BTreeMap::new();
        let mut ignored = Vec::new();
        for (index, raw) in raw_headers.iter().enumerate() {
            let trimmed = raw.trim_start_matches('\u{feff}').trim();
            if trimmed.is_empty() {
                return Err(SpreadsheetError::BlankHeaderColumn { index: index + 1 });
            }
            let normalized = normalize_header_token(trimmed);
            if !seen_raw.insert(normalized.clone()) {
                return Err(SpreadsheetError::DuplicateHeaderColumn {
                    name: trimmed.to_owned(),
                });
            }
            match lookup.get(&normalized) {
                Some(key) => {
                    if !seen_keys.insert(key.clone()) {
                        return Err(SpreadsheetError::DuplicateHeaderColumn { name: key.clone() });
                    }
                    key_indices.insert(key.clone(), index);
                    mapped.push(Some(key.clone()));
                }
                None => {
                    ignored.push(trimmed.to_owned());
                    mapped.push(None);
                }
            }
        }
        let missing: Vec<String> = self
            .columns
            .iter()
            .filter(|column| column.required && !key_indices.contains_key(&column.key))
            .map(|column| column.title.clone())
            .collect();
        if !missing.is_empty() {
            return Err(SpreadsheetError::MissingRequiredHeaders { missing });
        }
        Ok(HeaderResolution {
            mapped,
            key_indices,
            ignored,
        })
    }
}

/// 规范化表头名称：去 BOM、NFKC、去首尾空白、去常见必填后缀标注，并转为小写。
pub fn normalize_header_token(raw: &str) -> String {
    let cleaned = normalize_nfkc(raw.trim_start_matches('\u{feff}').trim());
    let mut text = cleaned.trim().to_owned();
    for suffix in ["(必填)", "(required)", "（必填）", "*"] {
        if let Some(stripped) = text.strip_suffix(suffix) {
            text = stripped.trim().to_owned();
        }
    }
    text.to_lowercase()
}
