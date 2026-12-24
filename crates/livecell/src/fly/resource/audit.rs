//! Fly Resource 写操作自动审计收口：仅当资源显式声明 `audit_entity()` 且写操作成功返回 `Ok` 后触发。

use crate::fly::ResourceContract;
use crate::live::{current_procedures, ResourceMutation, Viewer};
use serde_json::Value;

/// 记录一次成功的 Fly Resource 写操作；未声明 `audit_entity()` 或无活跃 `ProcedureRunner` 时静默跳过。
pub(crate) async fn record_mutation<R: ResourceContract + ?Sized>(
    _viewer: &Viewer,
    operation: &str,
    subject_ids: impl IntoIterator<Item = String>,
    data: &Value,
) {
    let Some(entity) = R::audit_entity() else {
        return;
    };
    let Some(page) = current_procedures() else {
        return;
    };
    let payload = R::audit_payload(operation, data);
    page.resource_mutated(ResourceMutation::new(
        entity,
        operation,
        subject_ids,
        payload,
    ))
    .await;
}
