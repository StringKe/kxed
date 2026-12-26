//! 业务操作契约组合器的数据类型：预览影响摘要、审计事件、请求、上下文与执行结果。

use crate::fly::audit::AuditStamp;
use crate::fly::resource::{ActionScope, ActionTarget, ResourceError};
use crate::sdui::{Color, ComponentFuture, Viewer};
use serde_json::Value;
use std::sync::Arc;

pub(super) type TargetAuthFn<I> = Arc<
    dyn for<'a> Fn(
            &'a OperationTargetCtx<'a, I>,
        ) -> ComponentFuture<'a, Result<bool, ResourceError>>
        + Send
        + Sync,
>;
pub(super) type AuthFn<I> = Arc<
    dyn for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<bool, ResourceError>>
        + Send
        + Sync,
>;
pub(super) type PreviewFn<I> = Arc<
    dyn for<'a> Fn(
            &'a OperationCtx<'a, I>,
        ) -> ComponentFuture<'a, Result<OperationPreview, ResourceError>>
        + Send
        + Sync,
>;
pub(super) type HandlerFn<I> = Arc<
    dyn for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<(), ResourceError>>
        + Send
        + Sync,
>;
pub(super) type AuditHook<I> =
    Arc<dyn Fn(OperationAuditEvent<I>) -> ComponentFuture<'static, ()> + Send + Sync>;

/// R2 干跑影响摘要：用于高影响操作执行前的二次确认。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationPreview {
    pub title: Option<String>,
    pub summary: String,
    pub affected_count: Option<usize>,
    pub details: Vec<String>,
    pub color: Option<Color>,
    pub confirm_label: Option<String>,
    pub confirm_token: Option<String>,
}

impl OperationPreview {
    pub fn new(summary: impl Into<String>) -> Self {
        Self {
            title: None,
            summary: summary.into(),
            affected_count: None,
            details: Vec::new(),
            color: None,
            confirm_label: None,
            confirm_token: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn confirm_label(mut self, label: impl Into<String>) -> Self {
        self.confirm_label = Some(label.into());
        self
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

    pub(crate) fn to_confirm_json(&self) -> Value {
        let color = self.color.map(|c| match c {
            Color::Primary => "primary",
            Color::Gray => "gray",
            Color::Success => "success",
            Color::Warning => "warning",
            Color::Danger => "danger",
            Color::Info => "info",
            _ => "primary",
        });
        serde_json::json!({
            "pending": true,
            "title": self.title,
            "summary": self.summary,
            "affected_count": self.affected_count,
            "details": self.details,
            "color": color,
            "confirm_label": self.confirm_label,
            "confirm_token": self.confirm_token,
        })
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
        }
    }

    value_builders! {
        idempotency_key(key: impl Into<String>) => idempotency_key = Some(key.into());
        confirmed() => confirmed = true;
        confirm_token(token: impl Into<String>) => confirm_token = Some(token.into());
    }
}

/// 传给展示期目标授权回调的只读上下文（不含尚未提交的表单数据）。
pub struct OperationTargetCtx<'a, I> {
    pub(crate) viewer: &'a Viewer,
    pub(crate) target: &'a ActionTarget<I>,
}

impl<'a, I> OperationTargetCtx<'a, I> {
    pub fn viewer(&self) -> &'a Viewer {
        self.viewer
    }

    pub fn target(&self) -> &'a ActionTarget<I> {
        self.target
    }
}

/// 传给提交期权限校验、预览与执行回调的只读上下文。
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
