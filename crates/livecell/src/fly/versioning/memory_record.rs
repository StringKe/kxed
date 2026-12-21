//! 内存版本历史条目的构造与快照字段组装辅助。

use super::contract::{VersionActor, VersionId, VersionSnapshotField, VersionSummary};
use crate::sdui::versioning::VersionStatus;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// 写入 `InMemoryVersionHistory` 的一条完整版本记录。
#[derive(Clone, Debug)]
pub struct InMemoryVersionRecord {
    pub id: VersionId,
    pub version_number: u64,
    pub version_label: String,
    pub status: VersionStatus,
    pub summary: String,
    pub author: Option<VersionActor>,
    pub created_at: String,
    pub relative_hint: Option<String>,
    pub tags: Vec<String>,
    pub fields: Map<String, Value>,
    pub redacted_fields: Vec<String>,
    pub raw_text: Option<String>,
    pub raw_language: Option<String>,
}

impl InMemoryVersionRecord {
    pub fn new(
        id: impl Into<VersionId>,
        version_number: u64,
        status: VersionStatus,
        summary: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            version_number,
            version_label: format!("v{version_number}"),
            status,
            summary: summary.into(),
            author: None,
            created_at: "2026-12-21T00:00:00Z".to_owned(),
            relative_hint: None,
            tags: Vec::new(),
            fields: Map::new(),
            redacted_fields: Vec::new(),
            raw_text: None,
            raw_language: None,
        }
    }

    pub fn with_author(mut self, author: VersionActor) -> Self {
        self.author = Some(author);
        self
    }

    pub fn with_created_at(mut self, iso: impl Into<String>) -> Self {
        self.created_at = iso.into();
        self
    }

    pub fn with_relative_hint(mut self, hint: impl Into<String>) -> Self {
        self.relative_hint = Some(hint.into());
        self
    }

    pub fn with_tags(mut self, tags: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_fields(mut self, fields: Map<String, Value>) -> Self {
        self.fields = fields;
        self
    }

    pub fn with_redacted(mut self, fields: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.redacted_fields = fields.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_raw_text(mut self, text: impl Into<String>, language: impl Into<String>) -> Self {
        self.raw_text = Some(text.into());
        self.raw_language = Some(language.into());
        self
    }

    pub(super) fn to_summary(&self) -> VersionSummary {
        VersionSummary {
            id: self.id.clone(),
            version_number: self.version_number,
            version_label: self.version_label.clone(),
            status: self.status,
            summary: self.summary.clone(),
            author: self.author.clone(),
            created_at: self.created_at.clone(),
            relative_hint: self.relative_hint.clone(),
            tags: self.tags.clone(),
        }
    }
}

pub(super) fn current_id(list: &[InMemoryVersionRecord]) -> Option<VersionId> {
    list.iter()
        .find(|item| item.status.is_current())
        .or_else(|| list.first())
        .map(|item| item.id.clone())
}

pub(super) fn build_snapshot_fields(
    record: &InMemoryVersionRecord,
    labels: &BTreeMap<String, String>,
) -> Vec<VersionSnapshotField> {
    let redacted_set: BTreeSet<&str> = record.redacted_fields.iter().map(String::as_str).collect();
    let mut keys: BTreeSet<&str> = record.fields.keys().map(String::as_str).collect();
    keys.extend(redacted_set.iter().copied());
    keys.into_iter()
        .map(|key| {
            let label = labels.get(key).cloned().unwrap_or_else(|| key.to_owned());
            if redacted_set.contains(key) {
                return VersionSnapshotField::redacted(key, label);
            }
            match record.fields.get(key) {
                Some(Value::String(text)) => VersionSnapshotField::text(key, label, text.clone()),
                Some(other) => VersionSnapshotField::json(key, label, other.clone()),
                None => VersionSnapshotField::text(key, label, String::new()),
            }
        })
        .collect()
}
