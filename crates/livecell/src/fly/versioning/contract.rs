//! Fly 资源级版本管理契约数据结构：定义版本标识、操作者、版本摘要、只读快照字段（含不可泄漏明文的 `Redacted` 变体）、差异载荷、分页结构与乐观锁回滚/发布请求。

use crate::sdui::versioning::{FieldDiffRow, VersionStatus, format_json_value};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// 资源的版本唯一标识（例如审计日志行号、UUID 或语义版本号）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VersionId(String);

impl VersionId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VersionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for VersionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for VersionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl AsRef<str> for VersionId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// 产生某版本的执行主体摘要。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionActor {
    pub id: String,
    pub display_name: String,
}

impl VersionActor {
    pub fn new(id: impl Into<String>, display_name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            display_name: display_name.into(),
        }
    }
}

/// 版本时间线上的轻量条目摘要。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionSummary {
    pub id: VersionId,
    pub version_number: u64,
    pub version_label: String,
    pub status: VersionStatus,
    pub summary: String,
    pub author: Option<VersionActor>,
    /// RFC 3339 UTC 时间字符串，由 `TimeDisplay` 按查看者时区展示。
    pub created_at: String,
    pub relative_hint: Option<String>,
    pub tags: Vec<String>,
}

/// 快照中单个字段的值；敏感字段用 `Redacted` 表达，绝不携带明文。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum VersionFieldValue {
    Text(String),
    Json(Value),
    Redacted,
}

impl VersionFieldValue {
    pub const fn is_redacted(&self) -> bool {
        matches!(self, Self::Redacted)
    }

    pub fn display_text(&self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text.clone()),
            Self::Json(value) => Some(format_json_value(value)),
            Self::Redacted => None,
        }
    }
}

/// 历史快照中的一条只读字段。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VersionSnapshotField {
    pub key: String,
    pub label: String,
    pub value: VersionFieldValue,
}

impl VersionSnapshotField {
    pub fn text(
        key: impl Into<String>,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value: VersionFieldValue::Text(value.into()),
        }
    }

    pub fn json(key: impl Into<String>, label: impl Into<String>, value: Value) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value: VersionFieldValue::Json(value),
        }
    }

    pub fn redacted(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            value: VersionFieldValue::Redacted,
        }
    }
}

/// 某一历史版本的完整只读快照。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VersionSnapshot {
    pub summary: VersionSummary,
    pub fields: Vec<VersionSnapshotField>,
    pub raw_text: Option<String>,
    pub raw_language: Option<String>,
    pub current_version: VersionId,
}

impl VersionSnapshot {
    /// 当前快照是否为历史版本（与现行生效版本不同）。
    pub fn is_historical(&self) -> bool {
        self.summary.id != self.current_version && !self.summary.status.is_current()
    }
}

/// 两个版本之间的结构化字段及可选文本行级差异载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionDiffPayload {
    pub base: VersionSummary,
    pub target: VersionSummary,
    pub fields: Vec<FieldDiffRow>,
    pub before_text: Option<String>,
    pub after_text: Option<String>,
    pub text_language: Option<String>,
}

/// 版本列表的分页返回。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionPage {
    pub items: Vec<VersionSummary>,
    pub next_cursor: Option<String>,
    pub current_version: Option<VersionId>,
    pub total: Option<u64>,
}

/// 回滚请求：携带 `expected_version` 乐观锁防止并发写覆盖，以及可选或必填的变更原因。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackRequest {
    pub target_version: VersionId,
    pub expected_version: VersionId,
    pub reason: Option<String>,
}

/// 回滚成功后的结果摘要。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackOutcome {
    pub new_version: VersionSummary,
    pub rolled_back_from: VersionId,
    pub restored_from: VersionId,
}

/// 发布指定版本（例如将草稿或定时版本切为现行生效版本）的请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishRequest {
    pub target_version: VersionId,
    pub expected_version: VersionId,
    pub reason: Option<String>,
}
