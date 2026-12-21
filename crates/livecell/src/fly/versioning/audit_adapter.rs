//! 审计日志版本适配器：直接将 `kxed_audit_log` 结构的 `changes`（`{"before":{..},"after":{..},"redacted":[..]}`）映射为版本时间线、只读快照与字段级 Diff（含脱敏保护）。

use super::audit_mapping::{
    extract_before_state, extract_snapshot_state, sanitized_pretty_json, snapshot_fields,
    summary_from_record,
};
use super::contract::{
    PublishRequest, RollbackOutcome, RollbackRequest, VersionDiffPayload, VersionId, VersionPage,
    VersionSnapshot, VersionSummary,
};
use super::source::{VersionActionPermission, VersionHistorySource};
use crate::fly::i18n;
use crate::fly::ops::{AuditLogFilter, AuditLogRecord, AuditLogSource};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::i18n::BuiltinMessage;
use crate::sdui::versioning::FieldDiffRow;
use crate::sdui::{ComponentFuture, Viewer};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 按当前查看者与资源 ID 计算只读版本权限的回调。
pub type AuditPermissionResolver = Arc<
    dyn Fn(&Viewer, &str) -> Result<VersionActionPermission, ResourceError> + Send + Sync + 'static,
>;

/// 基于 `kxed_audit_log` 只读查询面的版本历史适配器。
#[derive(Clone)]
pub struct AuditVersionHistory {
    audit: Arc<dyn AuditLogSource>,
    entity: String,
    field_labels: BTreeMap<String, String>,
    permission_resolver: Option<AuditPermissionResolver>,
}

/// 兼容约定别名：与 `VersionHistorySource` 适配语义一致。
pub type AuditHistoryVersionSource = AuditVersionHistory;

impl AuditVersionHistory {
    pub fn new(audit: Arc<dyn AuditLogSource>, entity: impl Into<String>) -> Self {
        Self {
            audit,
            entity: entity.into(),
            field_labels: BTreeMap::new(),
            permission_resolver: None,
        }
    }

    pub fn with_field_label(mut self, field: impl Into<String>, label: impl Into<String>) -> Self {
        self.field_labels.insert(field.into(), label.into());
        self
    }

    pub fn with_field_labels(mut self, labels: BTreeMap<String, String>) -> Self {
        self.field_labels.extend(labels);
        self
    }

    pub fn with_permission_resolver(mut self, resolver: AuditPermissionResolver) -> Self {
        self.permission_resolver = Some(resolver);
        self
    }

    fn resolve_permissions(
        &self,
        viewer: &Viewer,
        resource_id: &str,
    ) -> Result<VersionActionPermission, ResourceError> {
        let perms = match &self.permission_resolver {
            Some(resolver) => resolver(viewer, resource_id)?,
            None => VersionActionPermission::read_only(),
        };
        Ok(perms.with_rollback(false).with_publish(false))
    }

    fn filter_for(&self, resource_id: &str) -> AuditLogFilter {
        AuditLogFilter {
            entities: vec![self.entity.clone()],
            subject_id: Some(resource_id.to_owned()),
            ..AuditLogFilter::default()
        }
    }

    async fn load_record(
        &self,
        resource_id: &str,
        version_id: &VersionId,
    ) -> Result<AuditLogRecord, ResourceError> {
        let id = version_id
            .as_str()
            .parse::<i64>()
            .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?;
        let record = self
            .audit
            .entry(id)
            .await?
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        if record.entity != self.entity || record.subject_id != resource_id {
            return Err(ResourceError::operation(ResourceErrorKind::NotFound));
        }
        Ok(record)
    }
}

impl VersionHistorySource for AuditVersionHistory {
    fn permissions<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
    ) -> ComponentFuture<'a, Result<VersionActionPermission, ResourceError>> {
        Box::pin(async move { self.resolve_permissions(viewer, resource_id) })
    }

    fn list_versions<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        cursor: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<VersionPage, ResourceError>> {
        Box::pin(async move {
            let perms = self.resolve_permissions(viewer, resource_id)?;
            if !perms.can_view() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let before = match cursor {
                None => None,
                Some(raw) => Some(
                    raw.parse::<i64>()
                        .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?,
                ),
            };
            let take = limit.max(1);
            let mut rows = self
                .audit
                .entries(
                    &self.filter_for(resource_id),
                    before,
                    take.saturating_add(1),
                )
                .await?;
            let has_more = rows.len() > take;
            if has_more {
                rows.truncate(take);
            }
            let next_cursor = has_more
                .then(|| rows.last().map(|row| row.id.to_string()))
                .flatten();
            let current_version = cursor
                .is_none()
                .then(|| rows.first().map(|row| VersionId::new(row.id.to_string())))
                .flatten();
            let count = rows.len() as u64;
            let items = rows
                .iter()
                .enumerate()
                .map(|(index, record)| {
                    let is_latest = cursor.is_none() && index == 0;
                    let version_number = count.saturating_sub(index as u64).max(1);
                    summary_from_record(record, version_number, is_latest)
                })
                .collect();
            Ok(VersionPage {
                items,
                next_cursor,
                current_version,
                total: None,
            })
        })
    }

    fn snapshot<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        version_id: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionSnapshot, ResourceError>> {
        Box::pin(async move {
            let perms = self.resolve_permissions(viewer, resource_id)?;
            if !perms.can_view() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let record = self.load_record(resource_id, version_id).await?;
            let latest = self
                .audit
                .entries(&self.filter_for(resource_id), None, 1)
                .await?
                .into_iter()
                .next();
            let current_version = latest
                .as_ref()
                .map(|row| VersionId::new(row.id.to_string()))
                .unwrap_or_else(|| version_id.clone());
            let summary = summary_from_record(
                &record,
                record.id.unsigned_abs().max(1),
                current_version == *version_id,
            );
            let (state_map, redacted) = extract_snapshot_state(&record.changes);
            let fields = snapshot_fields(&state_map, &redacted, &self.field_labels);
            let sanitized_json = sanitized_pretty_json(&state_map, &redacted);
            Ok(VersionSnapshot {
                summary,
                fields,
                raw_text: Some(sanitized_json),
                raw_language: Some("json".to_owned()),
                current_version,
            })
        })
    }

    fn diff<'a>(
        &'a self,
        viewer: &'a Viewer,
        resource_id: &'a str,
        base: &'a VersionId,
        target: &'a VersionId,
    ) -> ComponentFuture<'a, Result<VersionDiffPayload, ResourceError>> {
        Box::pin(async move {
            let perms = self.resolve_permissions(viewer, resource_id)?;
            if !perms.can_compare() {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let base_record = self.load_record(resource_id, base).await?;
            let target_record = self.load_record(resource_id, target).await?;
            let (before_map, base_redacted) = if base_record.id == target_record.id {
                extract_before_state(&target_record.changes)
            } else {
                extract_snapshot_state(&base_record.changes)
            };
            let (after_map, target_redacted) = extract_snapshot_state(&target_record.changes);
            let mut redacted_union: BTreeSet<String> = BTreeSet::new();
            redacted_union.extend(base_redacted);
            redacted_union.extend(target_redacted);
            let redacted: Vec<String> = redacted_union.into_iter().collect();
            let fields = FieldDiffRow::from_json_objects(
                &before_map,
                &after_map,
                &redacted,
                &self.field_labels,
            );
            Ok(VersionDiffPayload {
                base: summary_from_record(
                    &base_record,
                    base_record.id.unsigned_abs().max(1),
                    false,
                ),
                target: summary_from_record(
                    &target_record,
                    target_record.id.unsigned_abs().max(1),
                    false,
                ),
                fields,
                before_text: Some(sanitized_pretty_json(&before_map, &redacted)),
                after_text: Some(sanitized_pretty_json(&after_map, &redacted)),
                text_language: Some("json".to_owned()),
            })
        })
    }

    fn rollback<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _resource_id: &'a str,
        _request: RollbackRequest,
    ) -> ComponentFuture<'a, Result<RollbackOutcome, ResourceError>> {
        Box::pin(async {
            Err(ResourceError::translated(
                ResourceErrorKind::Denied,
                BuiltinMessage::new(i18n::builtin(), "fly-versioning-audit-readonly"),
            ))
        })
    }

    fn publish<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _resource_id: &'a str,
        _request: PublishRequest,
    ) -> ComponentFuture<'a, Result<VersionSummary, ResourceError>> {
        Box::pin(async {
            Err(ResourceError::translated(
                ResourceErrorKind::Denied,
                BuiltinMessage::new(i18n::builtin(), "fly-versioning-audit-readonly"),
            ))
        })
    }
}
