//! `PageActions` 的事件分派：提供无借用冲突的两步拆包接口与一步便捷 `dispatch`。

use super::PageActions;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::actions::{apply_action_call_error, apply_preset_values};
use crate::fly::resource::feedback::notify_error;
use crate::fly::resource::OperationPreview;
use crate::fly::{ResourceAction, ResourceError, ResourceErrorKind};
use crate::sdui::actions::modal_open_field;
use crate::sdui::{
    modal_field, modal_scope, ClosureCtx, ComponentEvent, ComponentOperation, EventCtx, FormState,
    RenderOperation,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;

/// 页面动作两步预览阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageActionPhase {
    Execute,
    Preview,
    PreviewBack,
}

/// 页面动作分派结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageActionOutcome {
    /// 动作执行成功并已发送完成通知。
    Succeeded { action: String },
    /// 预览摘要已生成并挂起等待二次确认。
    PreviewPending { action: String },
    /// 已返回预览第 1 步，保留表单输入。
    PreviewCancelled { action: String },
    /// 当前 viewer 无权执行或动作当前不可见，已发送拒绝通知。
    Denied,
    /// Modal 表单校验未通过，字段错误已写入事件上下文。
    ValidationFailed,
    /// 业务执行或后端调用返回错误，错误已落回 Modal 或弹出通知。
    Failed,
}

/// 第一步匹配出的待执行动作，供宿主在不双重借用的前提下自行完成异步鉴权。
#[derive(Clone, Debug)]
pub struct PendingPageAction {
    name: String,
    key: String,
    procedure: Option<&'static str>,
    phase: PageActionPhase,
    has_preview: bool,
}

impl PendingPageAction {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn bound_procedure(&self) -> Option<&'static str> {
        self.procedure
    }

    pub const fn phase(&self) -> PageActionPhase {
        self.phase
    }

    pub const fn has_preview(&self) -> bool {
        self.has_preview
    }
}

/// 第二步通过鉴权与 Modal 表单校验后的载荷，供宿主直接执行业务逻辑。
#[derive(Clone, Debug)]
pub struct ValidatedPageAction {
    name: String,
    key: String,
    data: Value,
    success_message: String,
    procedure: Option<&'static str>,
}

impl ValidatedPageAction {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn data(&self) -> &Value {
        &self.data
    }

    pub fn into_data(self) -> Value {
        self.data
    }

    pub const fn bound_procedure(&self) -> Option<&'static str> {
        self.procedure
    }
}

impl PageActions {
    /// 两步分派第 1 步：识别事件是否命中本控制器的某个页面动作（含 `.preview` / `.preview_back`）。
    pub fn match_call(&self, event: &ComponentEvent) -> Option<PendingPageAction> {
        let ComponentOperation::Call { params, .. } = &event.operation else {
            return None;
        };
        if !params.is_empty() {
            return None;
        }
        for action in &self.actions {
            let method = self.method_for(action.name());
            let phase = if event.target == method {
                PageActionPhase::Execute
            } else if action.has_preview()
                && event.target == ResourceAction::preview_method(&method)
            {
                PageActionPhase::Preview
            } else if action.has_preview()
                && event.target == ResourceAction::preview_back_method(&method)
            {
                PageActionPhase::PreviewBack
            } else {
                continue;
            };
            return Some(PendingPageAction {
                name: action.name().to_owned(),
                key: self.action_key(action.name()),
                procedure: action.bound_procedure(),
                phase,
                has_preview: action.has_preview(),
            });
        }
        None
    }

    /// 挂起两步预览结果并写入 `$confirm`，保持弹窗打开。
    pub fn store_preview(
        &mut self,
        validated: ValidatedPageAction,
        preview: &OperationPreview,
        ctx: &mut EventCtx<'_>,
    ) -> PageActionOutcome {
        let key = validated.key.clone();
        let name = validated.name.clone();
        self.previews.insert(key.clone(), validated);
        ctx.write_field(modal_field(&key, "$confirm"), preview.to_confirm_json());
        PageActionOutcome::PreviewPending { action: name }
    }

    /// 取消预览返回第 1 步，清空 `$confirm` 但保留表单输入。
    pub fn cancel_preview(
        &mut self,
        pending: &PendingPageAction,
        ctx: &mut EventCtx<'_>,
    ) -> PageActionOutcome {
        self.previews.remove(&pending.key);
        ctx.write_field(modal_field(&pending.key, "$confirm"), Value::Null);
        PageActionOutcome::PreviewCancelled {
            action: pending.name.clone(),
        }
    }

    /// 取回第 1 步缓存的预览载荷；未经过预览直接伪造第 2 步时拒绝执行。
    pub fn take_preview(
        &self,
        pending: &PendingPageAction,
        allowed: bool,
        ctx: &mut EventCtx<'_>,
    ) -> Result<ValidatedPageAction, PageActionOutcome> {
        let permitted = match pending.procedure {
            Some(_) => self.allowed.contains(&pending.name),
            None => allowed,
        };
        if !permitted {
            notify_error(ctx, &denied_error());
            return Err(PageActionOutcome::Denied);
        }
        let Some(validated) = self.previews.get(&pending.key).cloned() else {
            let error = denied_error();
            if let Some(action) = self.actions.iter().find(|a| a.name() == pending.name) {
                apply_action_call_error(action, &pending.key, &error, ctx, true);
            } else {
                notify_error(ctx, &error);
            }
            return Err(PageActionOutcome::Denied);
        };
        Ok(validated)
    }

    /// 两步分派第 2 步：核对放行结果与显隐规则，完成 Modal 表单校验、脱水、文本 trim 与预置值合并。
    pub fn validate_call(
        &self,
        pending: PendingPageAction,
        allowed: bool,
        ctx: &mut EventCtx<'_>,
    ) -> Result<ValidatedPageAction, PageActionOutcome> {
        let Some(action) = self.actions.iter().find(|a| a.name() == pending.name) else {
            notify_error(ctx, &denied_error());
            return Err(PageActionOutcome::Denied);
        };
        let permitted = match pending.procedure {
            Some(_) => self.allowed.contains(&pending.name),
            None => allowed,
        };
        let Some(form) = self.forms.get(&pending.key) else {
            notify_error(ctx, &denied_error());
            return Err(PageActionOutcome::Denied);
        };
        if !permitted {
            notify_error(ctx, &denied_error());
            return Err(PageActionOutcome::Denied);
        }
        let errors = BTreeMap::new();
        let empty = Value::Null;
        let eval_ctx =
            ClosureCtx::for_render(&errors, &empty, ctx.viewer(), RenderOperation::Event, false)
                .with_language(ctx.locale(), ctx.catalog());
        if !action.is_rendered_in(&eval_ctx) {
            notify_error(ctx, &denied_error());
            return Err(PageActionOutcome::Denied);
        }
        let success_message = action.resolve_success_text(&eval_ctx, &*ctx, None);
        let validator = action.submit_validator();
        let dehydrator = action.submit_dehydrator();
        let Some(mut data) = form.submit(&validator, &dehydrator, ctx) else {
            return Err(PageActionOutcome::ValidationFailed);
        };
        PanelDefaults::current().normalize_json_text(&mut data);
        apply_preset_values(&mut data, action.preset_values());
        Ok(ValidatedPageAction {
            name: pending.name,
            key: pending.key,
            data,
            success_message,
            procedure: pending.procedure,
        })
    }

    /// 执行绑定了 `.run(procedure)` 的动作；未绑定 procedure 时返回失败错误。
    pub async fn execute_procedure(
        &self,
        validated: &ValidatedPageAction,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let Some(procedure) = validated.procedure else {
            return Err(ResourceError::failed("page action has no bound procedure"));
        };
        let procedures = ctx
            .procedures()
            .map_err(|_| ResourceError::failed("procedure runner is not installed"))?;
        procedures
            .call(procedure, validated.data.clone())
            .await
            .map(|_| ())
            .map_err(ResourceError::from)
    }

    /// 两步分派第 3 步：收尾执行结果，成功发 toast 并关闭弹窗/清理预览态，失败将字段错/表单错落回 Modal 并在需要时发通知。
    pub fn finish_call(
        &mut self,
        validated: ValidatedPageAction,
        result: Result<(), ResourceError>,
        ctx: &mut EventCtx<'_>,
    ) -> PageActionOutcome {
        match result {
            Ok(()) => {
                self.previews.remove(&validated.key);
                let has_modal = self
                    .actions
                    .iter()
                    .find(|a| a.name() == validated.name)
                    .is_some_and(|a| a.effective_modal().is_some());
                if has_modal {
                    let scope = modal_scope(&validated.key);
                    if let Some(form) = self.forms.get_mut(&validated.key) {
                        *form = FormState::scoped(scope.clone());
                    }
                    ctx.write_field(modal_field(&validated.key, "$confirm"), Value::Null);
                    ctx.write_field(modal_open_field(&validated.key), Value::Bool(false));
                    ctx.write_field(scope, Value::Object(Default::default()));
                }
                ctx.notify("success", validated.success_message);
                PageActionOutcome::Succeeded {
                    action: validated.name,
                }
            }
            Err(error) => {
                if let Some(action) = self.actions.iter().find(|a| a.name() == validated.name) {
                    apply_action_call_error(action, &validated.key, &error, ctx, false);
                } else {
                    notify_error(ctx, &error);
                }
                PageActionOutcome::Failed
            }
        }
    }

    /// 一步分派便捷入口：串接匹配、实时复核鉴权、Modal 校验、执行（或 procedure）与错误/成功反馈。
    pub async fn dispatch<Auth, AuthFut, Run, RunFut>(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
        authorize: Auth,
        run: Run,
    ) -> Option<PageActionOutcome>
    where
        Auth: Fn(&str) -> AuthFut,
        AuthFut: Future<Output = Result<bool, ResourceError>>,
        Run: FnOnce(&str, &Value) -> RunFut,
        RunFut: Future<Output = Result<(), ResourceError>>,
    {
        let pending = self.match_call(event)?;
        let allowed = match pending.bound_procedure() {
            Some(_) => self.allowed.contains(pending.name()),
            None => match authorize(pending.name()).await {
                Ok(allowed) => allowed,
                Err(error) => {
                    notify_error(ctx, &error);
                    return Some(PageActionOutcome::Failed);
                }
            },
        };
        let validated = match self.validate_call(pending, allowed, ctx) {
            Ok(validated) => validated,
            Err(outcome) => return Some(outcome),
        };
        let result = if validated.bound_procedure().is_some() {
            self.execute_procedure(&validated, ctx).await
        } else {
            run(validated.name(), validated.data()).await
        };
        Some(self.finish_call(validated, result, ctx))
    }
}

fn denied_error() -> ResourceError {
    ResourceError::builtin(ResourceErrorKind::Denied, "fly-action-denied")
}
