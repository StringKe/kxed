//! 线程安全的内存版本历史实现 `InMemoryVersionHistory`：支持多资源隔离、分页、快照、结构化字段+文本 Diff、脱敏字段保护、乐观锁回滚、发布切版与运行时权限调整。

use super::contract::{
    PublishRequest, RollbackOutcome, RollbackRequest, VersionActor, VersionDiffPayload, VersionId,
    VersionPage, VersionSnapshot, VersionSummary,
};
use super::memory_record::{InMemoryVersionRecord, build_snapshot_fields, current_id};
use super::source::{VersionActionPermission, VersionHistorySource};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::versioning::{FieldDiffRow, VersionStatus};
use crate::sdui::{ComponentFuture, Viewer};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

struct HistoryState {
    resources: BTreeMap<String, Vec<InMemoryVersionRecord>>,
    field_labels: BTreeMap<String, String>,
    permissions: VersionActionPermission,
}

/// 线程安全的内存版本历史数据源。
pub struct InMemoryVersionHistory {
    state: Mutex<HistoryState>,
}

impl Default for InMemoryVersionHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryVersionHistory {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(HistoryState {
                resources: BTreeMap::new(),
                field_labels: BTreeMap::new(),
                permissions: VersionActionPermission::all(),
            }),
        }
    }

    pub fn with_permissions(self, permissions: VersionActionPermission) -> Self {
        self.set_permissions(permissions);
        self
    }

    pub fn set_permissions(&self, permissions: VersionActionPermission) {
        self.state.lock().expect("history lock").permissions = permissions;
    }

    pub fn set_field_label(&self, field: impl Into<String>, label: impl Into<String>) {
        self.state
            .lock()
            .expect("history lock")
            .field_labels
            .insert(field.into(), label.into());
    }

    /// 按从旧到新顺序追加版本；内部存储始终保持最新在前。
    pub fn push_version(&self, resource_id: impl Into<String>, record: InMemoryVersionRecord) {
        let mut guard = self.state.lock().expect("history lock");
        let list = guard.resources.entry(resource_id.into()).or_default();
        if record.status.is_current() {
            for existing in list.iter_mut() {
                if existing.status.is_current() {
                    existing.status = VersionStatus::Published;
                }
            }
        }
        list.insert(0, record);
    }

    pub fn current_version(&self, resource_id: &str) -> Option<VersionId> {
        let guard = self.state.lock().expect("history lock");
        current_id(guard.resources.get(resource_id)?)
    }
}

impl VersionHistorySource for InMemoryVersionHistory {
    fn permissions<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _resource_id: &'a str,
    ) -> ComponentFuture<'a, Result<VersionActionPermission, ResourceError>> {
        Box::pin(async move { Ok(self.state.lock().expect("history lock").permissions) })
    }

    fn list_versions<'a>(
        &'a self,
        _viewer: &'a Viewer,
        resource_id: &'a str,
        cursor: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<VersionPage, ResourceError>> {
        Box::pin(async move {
            let guard = self.state.lock().expect("history lock");
            if !guard.permissions.can_view() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let Some(list) = guard.resources.get(resource_id) else {
                return Ok(VersionPage::default());
            };
            let offset = match cursor {
                None => 0usize,
                Some(raw) => raw
                    .parse::<usize>()
                    .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?,
            };
            let items: Vec<VersionSummary> = list
                .iter()
                .skip(offset)
                .take(limit.max(1))
                .map(InMemoryVersionRecord::to_summary)
                .collect();
            let next_offset = offset + items.len();
            let next_cursor = (next_offset < list.len()).then(|| next_offset.to_string());
            Ok(VersionPage {
                items,
                next_cursor,
                current_version: current_id(list),
                total: Some(list.len() as u64),
            })
        })
    }

    fn snapshot<'a>(
        &'a self,
        _viewer: &'a Viewer,
        resource_id: &'a str,
        version_id: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionSnapshot, ResourceError>> {
        Box::pin(async move {
            let guard = self.state.lock().expect("history lock");
            if !guard.permissions.can_view() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let list = guard
                .resources
                .get(resource_id)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            let record = list
                .iter()
                .find(|item| item.id == *version_id)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            let current_version = current_id(list).unwrap_or_else(|| record.id.clone());
            Ok(VersionSnapshot {
                summary: record.to_summary(),
                fields: build_snapshot_fields(record, &guard.field_labels),
                raw_text: record.raw_text.clone(),
                raw_language: record.raw_language.clone(),
                current_version,
            })
        })
    }

    fn diff<'a>(
        &'a self,
        _viewer: &'a Viewer,
        resource_id: &'a str,
        base: &'a VersionId,
        target: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionDiffPayload, ResourceError>> {
        Box::pin(async move {
            let guard = self.state.lock().expect("history lock");
            if !guard.permissions.can_compare() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let list = guard
                .resources
                .get(resource_id)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            let base_rec = list
                .iter()
                .find(|item| item.id == *base)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            let target_rec = list
                .iter()
                .find(|item| item.id == *target)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            let mut redacted = BTreeSet::new();
            redacted.extend(base_rec.redacted_fields.iter().cloned());
            redacted.extend(target_rec.redacted_fields.iter().cloned());
            let redacted_vec: Vec<String> = redacted.into_iter().collect();
            let fields = FieldDiffRow::from_json_objects(
                &base_rec.fields,
                &target_rec.fields,
                &redacted_vec,
                &guard.field_labels,
            );
            Ok(VersionDiffPayload {
                base: base_rec.to_summary(),
                target: target_rec.to_summary(),
                fields,
                before_text: base_rec.raw_text.clone(),
                after_text: target_rec.raw_text.clone(),
                text_language: target_rec
                    .raw_language
                    .clone()
                    .or_else(|| base_rec.raw_language.clone()),
            })
        })
    }

    fn rollback<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        request: RollbackRequest,
    ) -> ComponentFuture<'a, Result<RollbackOutcome, ResourceError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().expect("history lock");
            if !guard.permissions.can_rollback() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let list = guard
                .resources
                .get_mut(resource_id)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            let current = current_id(list)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            if current != request.expected_version {
                return Err(ResourceError::conflict(
                    "version conflict: current version changed",
                ));
            }
            let target = list
                .iter()
                .find(|item| item.id == request.target_version)
                .cloned()
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            for item in list.iter_mut() {
                if item.status.is_current() {
                    item.status = VersionStatus::RolledBack;
                }
            }
            let next_number = list.iter().map(|i| i.version_number).max().unwrap_or(0) + 1;
            let actor_id = viewer
                .subject()
                .map(str::to_owned)
                .unwrap_or_else(|| "system".to_owned());
            let new_record = InMemoryVersionRecord {
                id: VersionId::new(format!("v{next_number}")),
                version_number: next_number,
                version_label: format!("v{next_number}"),
                status: VersionStatus::Current,
                summary: request
                    .reason
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| format!("Rollback to {}", target.version_label)),
                author: Some(VersionActor::new(actor_id.clone(), actor_id)),
                created_at: target.created_at.clone(),
                relative_hint: None,
                tags: vec!["rollback".to_owned()],
                fields: target.fields,
                redacted_fields: target.redacted_fields,
                raw_text: target.raw_text,
                raw_language: target.raw_language,
            };
            let new_summary = new_record.to_summary();
            list.insert(0, new_record);
            Ok(RollbackOutcome {
                new_version: new_summary,
                rolled_back_from: current,
                restored_from: request.target_version,
            })
        })
    }

    fn publish<'a>(
        &'a self,
        _viewer: &'a Viewer,
        resource_id: &'a str,
        request: PublishRequest,
    ) -> ComponentFuture<'a, Result<VersionSummary, ResourceError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().expect("history lock");
            if !guard.permissions.can_publish() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let list = guard
                .resources
                .get_mut(resource_id)
                .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
            if let Some(current) = current_id(list) {
                if current != request.expected_version {
                    return Err(ResourceError::conflict(
                        "version conflict: current version changed",
                    ));
                }
            }
            if !list.iter().any(|item| item.id == request.target_version) {
                return Err(ResourceError::operation(ResourceErrorKind::NotFound));
            }
            let mut published = None;
            for item in list.iter_mut() {
                if item.id == request.target_version {
                    item.status = VersionStatus::Current;
                    published = Some(item.to_summary());
                } else if item.status.is_current() {
                    item.status = VersionStatus::Published;
                }
            }
            published.ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
        })
    }
}
