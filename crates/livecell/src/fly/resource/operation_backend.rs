//! `OperationAction<I>` 的内部执行后端实现：解析强类型 ID、幂等键、授权、预览、执行与审计。

use super::operation_types::{
    AuditHook, AuthFn, HandlerFn, OperationAuditEvent, OperationCtx, OperationOutcome,
    OperationPreview, OperationRequest, OperationTargetCtx, PreviewFn, TargetAuthFn,
};
use crate::fly::audit::RecordAudit;
use crate::fly::resource::actions::{ActionBackend, RawActionTarget, RawOperationRequest};
use crate::fly::resource::{ActionScope, ActionTarget, ResourceError, ResourceErrorKind};
use crate::sdui::{ComponentFuture, Viewer};
use serde_json::Value;
use std::fmt::Display;
use std::str::FromStr;
use std::sync::Arc;

pub(super) struct OperationBackend<I> {
    pub(super) name: String,
    pub(super) scope: ActionScope,
    pub(super) require_idempotency: bool,
    pub(super) authorize_target: Option<TargetAuthFn<I>>,
    pub(super) authorize: Option<AuthFn<I>>,
    pub(super) preview: Option<PreviewFn<I>>,
    pub(super) handler: Option<HandlerFn<I>>,
    pub(super) audit_stamper: Option<Arc<dyn RecordAudit>>,
    pub(super) audit_hook: Option<AuditHook<I>>,
}

impl<I> Clone for OperationBackend<I> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            scope: self.scope,
            require_idempotency: self.require_idempotency,
            authorize_target: self.authorize_target.clone(),
            authorize: self.authorize.clone(),
            preview: self.preview.clone(),
            handler: self.handler.clone(),
            audit_stamper: self.audit_stamper.clone(),
            audit_hook: self.audit_hook.clone(),
        }
    }
}

impl<I> OperationBackend<I>
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    fn parse_target(&self, raw: &RawActionTarget) -> Result<ActionTarget<I>, ResourceError> {
        let target = match raw {
            RawActionTarget::Page => ActionTarget::Page,
            RawActionTarget::Record(id) => {
                let parsed = id.parse::<I>().map_err(|_| denied())?;
                if parsed.to_string() != *id {
                    return Err(denied());
                }
                ActionTarget::Record(parsed)
            }
            RawActionTarget::Bulk(ids) => {
                let mut parsed = Vec::with_capacity(ids.len());
                for id in ids {
                    let value = id.parse::<I>().map_err(|_| denied())?;
                    if value.to_string() != *id {
                        return Err(denied());
                    }
                    parsed.push(value);
                }
                ActionTarget::Bulk(parsed)
            }
        };
        self.validate_target(&target)?;
        Ok(target)
    }

    fn validate_target(&self, target: &ActionTarget<I>) -> Result<(), ResourceError> {
        match (self.scope, target) {
            (ActionScope::Page, ActionTarget::Page) => Ok(()),
            (ActionScope::Record, ActionTarget::Record(_)) => Ok(()),
            (ActionScope::Bulk, ActionTarget::Bulk(ids)) if !ids.is_empty() => Ok(()),
            (ActionScope::Bulk, ActionTarget::Bulk(_)) => Err(ResourceError::builtin(
                ResourceErrorKind::Invalid,
                "fly-bulk-reselect",
            )),
            _ => Err(denied()),
        }
    }

    fn resolve_idempotency_key(
        &self,
        explicit: Option<&str>,
        data: &Value,
    ) -> Result<Option<String>, ResourceError> {
        let key = explicit
            .map(str::to_owned)
            .or_else(|| {
                data.get("idempotency_key")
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

    async fn check_authorize_target(
        &self,
        viewer: &Viewer,
        target: &ActionTarget<I>,
    ) -> Result<bool, ResourceError> {
        let Some(authorize_target) = &self.authorize_target else {
            return Ok(true);
        };
        let ctx = OperationTargetCtx { viewer, target };
        authorize_target(&ctx).await
    }

    async fn check_authorize(
        &self,
        viewer: &Viewer,
        target: &ActionTarget<I>,
        data: &Value,
        idempotency_key: Option<&str>,
        confirm_token: Option<&str>,
    ) -> Result<bool, ResourceError> {
        if !self.check_authorize_target(viewer, target).await? {
            return Ok(false);
        }
        let Some(authorize) = &self.authorize else {
            return Ok(true);
        };
        let ctx = OperationCtx {
            viewer,
            target,
            data,
            idempotency_key,
            confirm_token,
            actor: None,
        };
        authorize(&ctx).await
    }

    async fn run_handler_with_audit(
        &self,
        viewer: &Viewer,
        target: &ActionTarget<I>,
        data: &Value,
        idempotency_key: Option<String>,
        confirm_token: Option<&str>,
    ) -> Result<(), ResourceError> {
        let actor = match &self.audit_stamper {
            Some(stamper) => Some(stamper.stamp(viewer)?),
            None => None,
        };
        let exec_ctx = OperationCtx {
            viewer,
            target,
            data,
            idempotency_key: idempotency_key.as_deref(),
            confirm_token,
            actor: actor.as_ref(),
        };
        let result = match &self.handler {
            Some(handler) => handler(&exec_ctx).await,
            None => Err(ResourceError::operation(ResourceErrorKind::Failed)),
        };
        if let (Some(actor), Some(hook)) = (actor, &self.audit_hook) {
            hook(OperationAuditEvent {
                action: self.name.clone(),
                scope: self.scope,
                target: target.clone(),
                actor,
                idempotency_key,
                succeeded: result.is_ok(),
                error: result.as_ref().err().map(|err| err.message().to_owned()),
            })
            .await;
        }
        result
    }

    pub(super) async fn execute_request(&self, request: &OperationRequest<I>) -> OperationOutcome {
        if let Err(error) = self.validate_target(&request.target) {
            return OperationOutcome::Failed(error);
        }
        let idempotency_key =
            match self.resolve_idempotency_key(request.idempotency_key.as_deref(), &request.data) {
                Ok(key) => key,
                Err(error) => return OperationOutcome::Failed(error),
            };
        match self
            .check_authorize(
                &request.viewer,
                &request.target,
                &request.data,
                idempotency_key.as_deref(),
                request.confirm_token.as_deref(),
            )
            .await
        {
            Ok(true) => {}
            Ok(false) => return OperationOutcome::Failed(denied()),
            Err(error) => return OperationOutcome::Failed(error),
        }
        if let Some(preview) = &self.preview
            && !request.confirmed
        {
            let ctx = OperationCtx {
                viewer: &request.viewer,
                target: &request.target,
                data: &request.data,
                idempotency_key: idempotency_key.as_deref(),
                confirm_token: request.confirm_token.as_deref(),
                actor: None,
            };
            return match preview(&ctx).await {
                Ok(summary) => OperationOutcome::NeedsConfirmation(summary),
                Err(error) => OperationOutcome::Failed(error),
            };
        }
        match self
            .run_handler_with_audit(
                &request.viewer,
                &request.target,
                &request.data,
                idempotency_key,
                request.confirm_token.as_deref(),
            )
            .await
        {
            Ok(()) => OperationOutcome::Succeeded,
            Err(error) => OperationOutcome::Failed(error),
        }
    }
}

impl<I> ActionBackend for OperationBackend<I>
where
    I: Clone + Send + Sync + Display + FromStr + 'static,
{
    fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    fn has_audit(&self) -> bool {
        self.audit_hook.is_some()
    }

    fn authorize<'a>(
        &'a self,
        viewer: &'a Viewer,
        target: &'a RawActionTarget,
    ) -> ComponentFuture<'a, Result<bool, ResourceError>> {
        Box::pin(async move {
            let parsed = match self.parse_target(target) {
                Ok(parsed) => parsed,
                Err(err) if err.kind() == ResourceErrorKind::Denied => return Ok(false),
                Err(err) => return Err(err),
            };
            if self.authorize_target.is_some() {
                return self.check_authorize_target(viewer, &parsed).await;
            }
            let empty = Value::Object(Default::default());
            self.check_authorize(viewer, &parsed, &empty, None, None)
                .await
        })
    }

    fn authorize_submission<'a>(
        &'a self,
        request: &'a RawOperationRequest,
    ) -> ComponentFuture<'a, Result<bool, ResourceError>> {
        Box::pin(async move {
            let parsed = match self.parse_target(&request.target) {
                Ok(parsed) => parsed,
                Err(err) if err.kind() == ResourceErrorKind::Denied => return Ok(false),
                Err(err) => return Err(err),
            };
            let idempotency_key =
                self.resolve_idempotency_key(request.idempotency_key.as_deref(), &request.data)?;
            self.check_authorize(
                &request.viewer,
                &parsed,
                &request.data,
                idempotency_key.as_deref(),
                request.confirm_token.as_deref(),
            )
            .await
        })
    }

    fn preview<'a>(
        &'a self,
        request: &'a RawOperationRequest,
    ) -> ComponentFuture<'a, Result<Option<OperationPreview>, ResourceError>> {
        Box::pin(async move {
            let Some(preview) = &self.preview else {
                return Ok(None);
            };
            let target = self.parse_target(&request.target)?;
            let idempotency_key =
                self.resolve_idempotency_key(request.idempotency_key.as_deref(), &request.data)?;
            let ctx = OperationCtx {
                viewer: &request.viewer,
                target: &target,
                data: &request.data,
                idempotency_key: idempotency_key.as_deref(),
                confirm_token: request.confirm_token.as_deref(),
                actor: None,
            };
            preview(&ctx).await.map(Some)
        })
    }

    fn execute<'a>(
        &'a self,
        request: &'a RawOperationRequest,
    ) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move {
            let target = self.parse_target(&request.target)?;
            let idempotency_key =
                self.resolve_idempotency_key(request.idempotency_key.as_deref(), &request.data)?;
            self.run_handler_with_audit(
                &request.viewer,
                &target,
                &request.data,
                idempotency_key,
                request.confirm_token.as_deref(),
            )
            .await
        })
    }
}

fn denied() -> ResourceError {
    ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied")
}
