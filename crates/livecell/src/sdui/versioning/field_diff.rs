//! 结构化字段级 Diff 数据模型：区分新增、修改、删除、未变与脱敏五态；脱敏行的取值渲染成掩码，不输出 `before`/`after`。

use super::line_diff::DiffSummary;
use crate::sdui::Color;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// 结构化字段变更类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldDiffKind {
    Added,
    Changed,
    Removed,
    Unchanged,
    Redacted,
}

impl FieldDiffKind {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Removed => "removed",
            Self::Unchanged => "unchanged",
            Self::Redacted => "redacted",
        }
    }

    pub const fn color(self) -> Color {
        match self {
            Self::Added => Color::Success,
            Self::Changed => Color::Warning,
            Self::Removed => Color::Danger,
            Self::Unchanged | Self::Redacted => Color::Gray,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        match self {
            Self::Added => "sdui-versioning-diff-added",
            Self::Changed => "sdui-versioning-diff-changed",
            Self::Removed => "sdui-versioning-diff-removed",
            Self::Unchanged => "sdui-versioning-diff-unchanged",
            Self::Redacted => "sdui-versioning-diff-redacted-short",
        }
    }

    pub const fn is_change(self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

/// 单行结构化字段差异。脱敏字段只保留字段名与标签，`before`/`after` 始终为空。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDiffRow {
    pub field: String,
    pub label: String,
    pub kind: FieldDiffKind,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl FieldDiffRow {
    pub fn added(
        field: impl Into<String>,
        label: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            label: label.into(),
            kind: FieldDiffKind::Added,
            before: None,
            after: Some(after.into()),
        }
    }

    pub fn changed(
        field: impl Into<String>,
        label: impl Into<String>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            label: label.into(),
            kind: FieldDiffKind::Changed,
            before: Some(before.into()),
            after: Some(after.into()),
        }
    }

    pub fn removed(
        field: impl Into<String>,
        label: impl Into<String>,
        before: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            label: label.into(),
            kind: FieldDiffKind::Removed,
            before: Some(before.into()),
            after: None,
        }
    }

    pub fn unchanged(
        field: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        let value = value.into();
        Self {
            field: field.into(),
            label: label.into(),
            kind: FieldDiffKind::Unchanged,
            before: Some(value.clone()),
            after: Some(value),
        }
    }

    /// 构造脱敏字段行：不接收原始值，`before` 与 `after` 留空。
    pub fn redacted(field: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            label: label.into(),
            kind: FieldDiffKind::Redacted,
            before: None,
            after: None,
        }
    }

    /// 从两个 JSON 对象与脱敏字段清单生成有序字段差异列表；凡出现在 `redacted` 的键强制落为 `Redacted`。
    pub fn from_json_objects(
        before: &Map<String, Value>,
        after: &Map<String, Value>,
        redacted: &[String],
        labels: &BTreeMap<String, String>,
    ) -> Vec<Self> {
        let redacted_set: BTreeSet<&str> = redacted.iter().map(String::as_str).collect();
        let mut keys: BTreeSet<&str> = BTreeSet::new();
        for key in before.keys() {
            keys.insert(key.as_str());
        }
        for key in after.keys() {
            keys.insert(key.as_str());
        }
        for key in &redacted_set {
            keys.insert(*key);
        }

        keys.into_iter()
            .map(|key| {
                let label = labels.get(key).cloned().unwrap_or_else(|| key.to_owned());
                if redacted_set.contains(key) {
                    return Self::redacted(key, label);
                }
                match (before.get(key), after.get(key)) {
                    (None, Some(after_val)) => {
                        Self::added(key, label, format_json_value(after_val))
                    }
                    (Some(before_val), None) => {
                        Self::removed(key, label, format_json_value(before_val))
                    }
                    (Some(before_val), Some(after_val)) if before_val == after_val => {
                        Self::unchanged(key, label, format_json_value(after_val))
                    }
                    (Some(before_val), Some(after_val)) => Self::changed(
                        key,
                        label,
                        format_json_value(before_val),
                        format_json_value(after_val),
                    ),
                    (None, None) => Self::unchanged(key, label, String::new()),
                }
            })
            .collect()
    }
}

/// 结构化字段差异集合。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldDiff {
    rows: Vec<FieldDiffRow>,
}

impl FieldDiff {
    pub fn new(rows: impl IntoIterator<Item = FieldDiffRow>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
        }
    }

    pub fn from_json_objects(
        before: &Map<String, Value>,
        after: &Map<String, Value>,
        redacted: &[String],
        labels: &BTreeMap<String, String>,
    ) -> Self {
        Self {
            rows: FieldDiffRow::from_json_objects(before, after, redacted, labels),
        }
    }

    pub fn row(mut self, row: FieldDiffRow) -> Self {
        self.rows.push(row);
        self
    }

    pub fn rows(&self) -> &[FieldDiffRow] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 统计本次字段差异的新增、修改、删除、未变与脱敏数量。
    pub fn stats(&self) -> DiffSummary {
        let mut stats = DiffSummary::default();
        for row in &self.rows {
            match row.kind {
                FieldDiffKind::Added => stats.added += 1,
                FieldDiffKind::Changed => stats.changed += 1,
                FieldDiffKind::Removed => stats.removed += 1,
                FieldDiffKind::Unchanged => stats.unchanged += 1,
                FieldDiffKind::Redacted => stats.redacted += 1,
            }
        }
        stats
    }
}

/// 将 JSON 值规整为可读的单行或紧凑文本，供字段差异单元格展示。
pub fn format_json_value(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(num) => num.to_string(),
        Value::String(text) => text.clone(),
        Value::Array(_) | Value::Object(_) => {
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
        }
    }
}
