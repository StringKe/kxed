use super::AuditLogRecord;
use crate::sdui::Color;
use serde_json::Value;
use std::sync::Arc;

/// 从单条 [`AuditLogRecord`]（含 `changes` JSON 载荷）抽取扩展列文本值的回调。
pub type AuditExtraColumnExtractor = Arc<dyn Fn(&AuditLogRecord) -> Option<String> + Send + Sync>;

/// 审计日志扩展列的展示形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditExtraColumnKind {
    Text,
    Badge,
}

/// 声明一条从审计日志 `changes` 载荷抽取并展示在 `AuditLogResource` 列表中的扩展列（如 `result`、`reason`）。
#[derive(Clone)]
pub struct AuditLogExtraColumn {
    key: String,
    label: String,
    kind: AuditExtraColumnKind,
    path: String,
    placeholder: Option<String>,
    labels: Vec<(String, String)>,
    colors: Vec<(String, Color)>,
    extractor: Option<AuditExtraColumnExtractor>,
}

impl std::fmt::Debug for AuditLogExtraColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditLogExtraColumn")
            .field("key", &self.key)
            .field("label", &self.label)
            .field("kind", &self.kind)
            .field("path", &self.path)
            .field("placeholder", &self.placeholder)
            .field("has_extractor", &self.extractor.is_some())
            .finish()
    }
}

impl AuditLogExtraColumn {
    /// 声明一条普通文本扩展列，默认读取 `changes` 中与 `key` 同名的顶层字段（可用 [`Self::path`] 改为点分路径）。
    pub fn text(key: impl Into<String>, label: impl Into<String>) -> Self {
        let key = key.into();
        Self {
            path: key.clone(),
            key,
            label: label.into(),
            kind: AuditExtraColumnKind::Text,
            placeholder: None,
            labels: Vec::new(),
            colors: Vec::new(),
            extractor: None,
        }
    }

    /// 声明一条徽章扩展列，支持配合 [`Self::labels`] 与 [`Self::colors`] 映射展示名与颜色。
    pub fn badge(key: impl Into<String>, label: impl Into<String>) -> Self {
        let key = key.into();
        Self {
            path: key.clone(),
            key,
            label: label.into(),
            kind: AuditExtraColumnKind::Badge,
            placeholder: None,
            labels: Vec::new(),
            colors: Vec::new(),
            extractor: None,
        }
    }

    /// 指定从 `changes` 中读取的点分路径（如 `"meta.reason"`），默认与 `key` 相同。
    #[must_use]
    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// 指定自定义抽取器，返回 `None` 时显示占位符。
    #[must_use]
    pub fn extract<F>(mut self, extractor: F) -> Self
    where
        F: Fn(&AuditLogRecord) -> Option<String> + Send + Sync + 'static,
    {
        self.extractor = Some(Arc::new(extractor));
        self
    }

    /// 指定空值占位文本（默认「—」，与表格和详情的默认占位一致）。
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// 徽章列值到展示文案的映射。
    #[must_use]
    pub fn labels<K, V>(mut self, pairs: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        self.labels = pairs
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        self
    }

    /// 徽章列值到颜色的映射。
    #[must_use]
    pub fn colors<K>(mut self, pairs: impl IntoIterator<Item = (K, Color)>) -> Self
    where
        K: Into<String>,
    {
        self.colors = pairs.into_iter().map(|(k, c)| (k.into(), c)).collect();
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn kind(&self) -> AuditExtraColumnKind {
        self.kind
    }

    pub fn placeholder_text(&self) -> Option<&str> {
        self.placeholder.as_deref()
    }

    pub fn value_labels(&self) -> &[(String, String)] {
        &self.labels
    }

    pub fn value_colors(&self) -> &[(String, Color)] {
        &self.colors
    }

    /// 按自定义抽取器或点分路径从审计记录提取文本值。
    pub fn extract_value(&self, record: &AuditLogRecord) -> Option<String> {
        if let Some(extractor) = &self.extractor {
            return extractor(record).filter(|text| !text.is_empty());
        }
        extract_json_path(&record.changes, &self.path)
    }
}

pub(crate) fn extract_json_path(root: &Value, path: &str) -> Option<String> {
    let mut current = root;
    for segment in path.split('.') {
        if segment.is_empty() {
            return None;
        }
        current = current.get(segment)?;
    }
    match current {
        Value::Null => None,
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(num) => Some(num.to_string()),
        other => Some(other.to_string()),
    }
}
