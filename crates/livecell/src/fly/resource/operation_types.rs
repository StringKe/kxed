//! 业务操作契约组合器的数据类型：预览影响摘要、审计事件、请求、上下文与执行结果。

use crate::fly::audit::AuditStamp;
use crate::fly::resource::{ActionScope, ActionTarget, ResourceError};
use crate::sdui::Viewer;
use serde_json::Value;

/// R2 干跑影响摘要：用于高影响操作执行前的二次确认。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationPreview {
    pub summary: String,
    pub affected_count: Option<usize>,
    pub details: Vec<String>,
    pub confirm_token: Option<String>,
}

impl OperationPreview {
    pub fn new(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            affected_count: None,
            details: Vec::new(),
            confirm_token: None,
        }
    }

    pub fn affected_count(mut self, count: usize) -> Self {
        self.affected_count = Some(count);
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.details.push(detail.into());
        self
    }

    pub fn details(mut self, details: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.details.extend(details.into_iter().map(Into::into));
        self
    }

    pub fn confirm_token(mut self, token: impl Into<String>) -> Self {
        self.confirm_token = Some(token.into());
        self
    }
}

/// 业务操作完成后的自动审计事件，携带 `RecordAudit` 换算出的可信操作者。
#[derive(Clone, Debug)]
pub struct OperationAuditEvent<I> {
    pub action: String,
    pub scope: ActionScope,
    pub target: ActionTarget<I>,
    pub actor: AuditStamp,
    pub idempotency_key: Option<String>,
    pub succeeded: bool,
    pub error: Option<String>,
}

/// 单次操作执行请求。`confirmed` 为假且声明了 `preview` 时只返回影响摘要，不执行写入。
#[derive(Clone, Debug)]
pub struct OperationRequest<I> {
    pub viewer: Viewer,
    pub target: ActionTarget<I>,
    pub data: Value,
    pub idempotency_key: Option<String>,
    pub confirmed: bool,
    pub confirm_token: Option<String>,
    pub modal_key: Option<String>,
}

impl<I> OperationRequest<I> {
    pub fn page(viewer: Viewer, data: Value) -> Self {
        Self::new(viewer, ActionTarget::Page, data)
    }

    pub fn record(viewer: Viewer, id: I, data: Value) -> Self {
        Self::new(viewer, ActionTarget::Record(id), data)
    }

    pub fn bulk(viewer: Viewer, ids: Vec<I>, data: Value) -> Self {
        Self::new(viewer, ActionTarget::Bulk(ids), data)
    }

    fn new(viewer: Viewer, target: ActionTarget<I>, data: Value) -> Self {
        Self {
            viewer,
            target,
            data,
            idempotency_key: None,
            confirmed: false,
            confirm_token: None,
            modal_key: None,
        }
    }

    pub fn idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    pub fn confirmed(mut self) -> Self {
        self.confirmed = true;
        self
    }

    pub fn confirm_token(mut self, token: impl Into<String>) -> Self {
        self.confirm_token = Some(token.into());
        self
    }

    pub fn modal_key(mut self, key: impl Into<String>) -> Self {
        self.modal_key = Some(key.into());
        self
    }
}

/// 传给权限校验、预览与执行回调的只读上下文。
pub struct OperationCtx<'a, I> {
    pub(crate) viewer: &'a Viewer,
    pub(crate) target: &'a ActionTarget<I>,
    pub(crate) data: &'a Value,
    pub(crate) idempotency_key: Option<&'a str>,
    pub(crate) confirm_token: Option<&'a str>,
    pub(crate) actor: Option<&'a AuditStamp>,
}

impl<'a, I> OperationCtx<'a, I> {
    pub fn viewer(&self) -> &'a Viewer {
        self.viewer
    }

    pub fn target(&self) -> &'a ActionTarget<I> {
        self.target
    }

    pub fn data(&self) -> &'a Value {
        self.data
    }

    pub fn idempotency_key(&self) -> Option<&'a str> {
        self.idempotency_key
    }

    pub fn confirm_token(&self) -> Option<&'a str> {
        self.confirm_token
    }

    pub fn actor(&self) -> Option<&'a AuditStamp> {
        self.actor
    }
}

/// 操作执行结果：已成功、需二次确认或失败。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperationOutcome {
    Succeeded,
    NeedsConfirmation(OperationPreview),
    Failed(ResourceError),
}

pub(super) fn resolve_confirmed_request<I: Clone>(
    request: &OperationRequest<I>,
    field_store: &Value,
    confirm_path: &str,
) -> OperationRequest<I> {
    let mut resolved = request.clone();
    if resolved.confirmed {
        return resolved;
    }
    let pending = confirm_path
        .split('.')
        .try_fold(field_store, |cur, seg| cur.get(seg));
    let pending_token = pending
        .filter(|v| v.get("pending").and_then(Value::as_bool) == Some(true))
        .and_then(|v| v.get("confirm_token"))
        .and_then(Value::as_str);
    let data_token = resolved
        .data
        .get("confirm_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_token = resolved.confirm_token.as_deref().or(data_token);
    if resolved.data.get("confirmed").and_then(Value::as_bool) == Some(true) {
        resolved.confirmed = true;
        if resolved.confirm_token.is_none() {
            resolved.confirm_token = data_token.or(pending_token).map(str::to_owned);
        }
    } else if let (Some(given), Some(expected)) = (req_token, pending_token) {
        if given == expected {
            resolved.confirmed = true;
            resolved.confirm_token = Some(given.to_owned());
        }
    }
    resolved
}

pub(super) fn format_preview_message(preview: &OperationPreview) -> String {
    let mut parts = vec![preview.summary.clone()];
    if let Some(count) = preview.affected_count {
        parts.push(format!("({count})"));
    }
    if !preview.details.is_empty() {
        parts.push(preview.details.join("; "));
    }
    parts.join(" ")
}
