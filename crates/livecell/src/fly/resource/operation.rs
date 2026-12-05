//! 统一业务操作契约组合器：权限校验、可选 R2 干跑影响摘要二次确认、幂等键传递、字段错误回填、Actor 审计回调与 Toast 反馈。

use super::operation_types::{format_preview_message, resolve_confirmed_request};
pub use super::operation_types::{
    OperationAuditEvent, OperationCtx, OperationOutcome, OperationPreview, OperationRequest,
};
use crate::fly::audit::RecordAudit;
use crate::fly::resource::feedback::{add_field_errors, notify_error};
use crate::fly::resource::{
    ActionScope, ActionTarget, ResourceAction, ResourceError, ResourceErrorKind,
};
use crate::sdui::{
    modal_field, modal_scope, Action, ComponentFuture, Dehydrator, EventCtx, FieldErrors, Text,
    Validator,
};
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

type AuthFn<I> = Box<
    dyn for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<bool, ResourceError>>
        + Send
        + Sync,
>;
type PreviewFn<I> = Box<
    dyn for<'a> Fn(
            &'a OperationCtx<'a, I>,
        ) -> ComponentFuture<'a, Result<OperationPreview, ResourceError>>
        + Send
        + Sync,
>;
type HandlerFn<I> = Box<
    dyn for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<(), ResourceError>>
        + Send
        + Sync,
>;
type AuditHook<I> =
    Box<dyn Fn(OperationAuditEvent<I>) -> ComponentFuture<'static, ()> + Send + Sync>;

/// 将业务操作横切契约收口为一层的声明式组合器，支持页头、单条记录与批量三种作用域。
pub struct OperationAction<I: Clone + Send + Sync + 'static> {
    action: ResourceAction,
    require_idempotency: bool,
    authorize: Option<AuthFn<I>>,
    preview: Option<PreviewFn<I>>,
    handler: Option<HandlerFn<I>>,
    audit_stamper: Option<Arc<dyn RecordAudit>>,
    audit_hook: Option<AuditHook<I>>,
}

impl<I: Clone + Send + Sync + 'static> OperationAction<I> {
    pub fn new(name: impl Into<String>, scope: ActionScope) -> Self {
        Self {
            action: ResourceAction::new(name, scope),
            require_idempotency: false,
            authorize: None,
            preview: None,
            handler: None,
            audit_stamper: None,
            audit_hook: None,
        }
    }

    pub fn page(name: impl Into<String>) -> Self {
        Self::new(name, ActionScope::Page)
    }

    pub fn record(name: impl Into<String>) -> Self {
        Self::new(name, ActionScope::Record)
    }

    pub fn bulk(name: impl Into<String>) -> Self {
        Self::new(name, ActionScope::Bulk)
    }

    pub fn configure(mut self, configure: impl FnOnce(Action) -> Action) -> Self {
        self.action = self.action.configure(configure);
        self
    }

    pub fn validator(mut self, validator: Validator) -> Self {
        self.action = self.action.validator(validator);
        self
    }

    pub fn dehydrator(mut self, dehydrator: Dehydrator) -> Self {
        self.action = self.action.dehydrator(dehydrator);
        self
    }

    pub fn success_notification(mut self, text: impl Into<Text>) -> Self {
        self.action = self.action.success_notification(text);
        self
    }

    pub fn require_idempotency_key(mut self) -> Self {
        self.require_idempotency = true;
        self
    }

    pub fn authorize<F>(mut self, authorize: F) -> Self
    where
        F: for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<bool, ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.authorize = Some(Box::new(authorize));
        self
    }

    pub fn preview<F>(mut self, preview: F) -> Self
    where
        F: for<'a> Fn(
                &'a OperationCtx<'a, I>,
            ) -> ComponentFuture<'a, Result<OperationPreview, ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.preview = Some(Box::new(preview));
        self
    }

    pub fn handler<F>(mut self, handler: F) -> Self
    where
        F: for<'a> Fn(&'a OperationCtx<'a, I>) -> ComponentFuture<'a, Result<(), ResourceError>>
            + Send
            + Sync
            + 'static,
    {
        self.handler = Some(Box::new(handler));
        self
    }

    pub fn audit<F, Fut>(mut self, stamper: Arc<dyn RecordAudit>, hook: F) -> Self
    where
        F: Fn(OperationAuditEvent<I>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.audit_stamper = Some(stamper);
        self.audit_hook = Some(Box::new(move |event| Box::pin(hook(event))));
        self
    }

    pub fn name(&self) -> &str {
        self.action.name()
    }

    pub const fn scope(&self) -> ActionScope {
        self.action.scope()
    }

    pub fn resource_action(&self) -> ResourceAction {
        self.action.clone()
    }

    /// 执行操作契约流水线：作用域检查 -> 幂等键解析 -> 权限校验 -> 可选干跑预览 -> Actor 审计定桩 -> 业务执行 -> 审计回调。
    pub async fn execute(&self, request: &OperationRequest<I>) -> OperationOutcome {
        if let Err(error) = self.validate_target(&request.target) {
            return OperationOutcome::Failed(error);
        }
        let idempotency_key = match self.resolve_idempotency_key(request) {
            Ok(key) => key,
            Err(error) => return OperationOutcome::Failed(error),
        };
        let base_ctx = OperationCtx {
            viewer: &request.viewer,
            target: &request.target,
            data: &request.data,
            idempotency_key: idempotency_key.as_deref(),
            confirm_token: request.confirm_token.as_deref(),
            actor: None,
        };
        if let Some(authorize) = &self.authorize {
            match authorize(&base_ctx).await {
                Ok(true) => {}
                Ok(false) => {
                    return OperationOutcome::Failed(ResourceError::builtin(
                        ResourceErrorKind::Denied,
                        "fly-action-denied",
                    ));
                }
                Err(error) => return OperationOutcome::Failed(error),
            }
        }
        if let Some(preview) = &self.preview {
            if !request.confirmed {
                return match preview(&base_ctx).await {
                    Ok(summary) => OperationOutcome::NeedsConfirmation(summary),
                    Err(error) => OperationOutcome::Failed(error),
                };
            }
        }
        let actor = match &self.audit_stamper {
            Some(stamper) => match stamper.stamp(&request.viewer) {
                Ok(stamp) => Some(stamp),
                Err(error) => return OperationOutcome::Failed(error),
            },
            None => None,
        };
        let exec_ctx = OperationCtx {
            actor: actor.as_ref(),
            ..base_ctx
        };
        let result = match &self.handler {
            Some(handler) => handler(&exec_ctx).await,
            None => Err(ResourceError::operation(ResourceErrorKind::Failed)),
        };
        if let (Some(actor), Some(hook)) = (actor, &self.audit_hook) {
            hook(OperationAuditEvent {
                action: self.action.name().to_owned(),
                scope: self.action.scope(),
                target: request.target.clone(),
                actor,
                idempotency_key,
                succeeded: result.is_ok(),
                error: result.as_ref().err().map(|err| err.message().to_owned()),
            })
            .await;
        }
        match result {
            Ok(()) => OperationOutcome::Succeeded,
            Err(error) => OperationOutcome::Failed(error),
        }
    }

    /// 确认预览状态写入 `EventCtx` field store 的路径。
    pub fn confirm_state_path(&self, modal_key: Option<&str>) -> String {
        match modal_key {
            Some(key) => modal_field(key, "$confirm"),
            None => format!("$operation.{}.confirm", self.action.name()),
        }
    }

    /// 在 Livecell 事件上下文中执行操作，自动完成干跑确认态写入、二次确认执行、字段错误回填与 Toast 通知。
    pub async fn execute_in_event(
        &self,
        request: &OperationRequest<I>,
        ctx: &mut EventCtx<'_>,
    ) -> OperationOutcome {
        let confirm_path = self.confirm_state_path(request.modal_key.as_deref());
        let effective = resolve_confirmed_request(request, ctx.field_store(), &confirm_path);
        let outcome = self.execute(&effective).await;
        match &outcome {
            OperationOutcome::Succeeded => {
                ctx.write_field(confirm_path, Value::Null);
                ctx.notify("success", self.action.success_text(&*ctx));
            }
            OperationOutcome::NeedsConfirmation(preview) => {
                let payload = serde_json::json!({
                    "action": self.action.name(),
                    "summary": preview.summary,
                    "affected_count": preview.affected_count,
                    "details": preview.details,
                    "confirm_token": preview.confirm_token,
                    "pending": true,
                });
                ctx.write_field(confirm_path, payload.clone());
                ctx.dispatch("$operation.confirm", [payload]);
                ctx.notify("info", format_preview_message(preview));
            }
            OperationOutcome::Failed(error) => {
                write_error_to_event(ctx, error, request.modal_key.as_deref());
            }
        }
        outcome
    }

    fn validate_target(&self, target: &ActionTarget<I>) -> Result<(), ResourceError> {
        match (self.action.scope(), target) {
            (ActionScope::Page, ActionTarget::Page) => Ok(()),
            (ActionScope::Record, ActionTarget::Record(_)) => Ok(()),
            (ActionScope::Bulk, ActionTarget::Bulk(ids)) if !ids.is_empty() => Ok(()),
            (ActionScope::Bulk, ActionTarget::Bulk(_)) => Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-bulk-reselect",
            )),
            _ => Err(ResourceError::builtin(
                ResourceErrorKind::Denied,
                "fly-action-denied",
            )),
        }
    }

    fn resolve_idempotency_key(
        &self,
        request: &OperationRequest<I>,
    ) -> Result<Option<String>, ResourceError> {
        let key = request
            .idempotency_key
            .clone()
            .or_else(|| {
                request
                    .data
                    .get("idempotency_key")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .filter(|value| !value.trim().is_empty());
        if self.require_idempotency && key.is_none() {
            return Err(
                ResourceError::invalid("Missing idempotency key").on_field("idempotency_key")
            );
        }
        Ok(key)
    }
}

/// 将领域/AppErr 字段错误映射为 `ResourceError`，便于在操作回调中直接回填表单字段。
pub fn field_errors_to_resource_error(
    kind: ResourceErrorKind,
    message: impl Into<String>,
    fields: FieldErrors,
) -> ResourceError {
    ResourceError::from_validation(fields).unwrap_or_else(|| ResourceError::new(kind, message))
}

fn write_error_to_event(ctx: &mut EventCtx<'_>, error: &ResourceError, modal_key: Option<&str>) {
    let message = error.localized_message(&*ctx);
    match error.field() {
        Some(field) => match modal_key {
            Some(key) => {
                add_field_errors(ctx, error, |name| modal_field(key, name), field, message)
            }
            None => add_field_errors(ctx, error, str::to_owned, field, message),
        },
        None => {
            if let Some(key) = modal_key {
                ctx.add_error(modal_scope(key), message);
            }
        }
    }
    notify_error(ctx, error);
}
