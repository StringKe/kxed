//! 表单保存前条件确认：`EditPage`、`CreatePage` 与 `FlyForm` 共用的确认描述与挂起状态，外观在 `confirm_view`。

use super::{FlyForm, FlyFormOutcome};
use crate::fly::ResourceError;
use crate::fly::i18n;
use crate::sdui::schema::Color;
use crate::sdui::{
    ComponentEvent, ComponentOperation, Dehydrator, EventCtx, FieldChange, Schema, Validator,
};
use serde_json::Value;
use std::future::Future;

/// 资源表单确认保存事件。
pub const ACTION_SAVE_CONFIRM: &str = "$resource.save.confirm";
/// 资源表单取消保存确认事件。
pub const ACTION_SAVE_CANCEL_CONFIRM: &str = "$resource.save.cancel_confirm";

/// 表单校验与脱水通过后、真正写库前弹出的条件确认描述。
/// 只有标题和说明时是提交按钮旁的气泡，写了 `detail(s)` 或 `danger()` 时是居中弹窗。确认键默认主色。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormConfirm {
    pub title: String,
    pub description: Option<String>,
    pub details: Vec<String>,
    pub color: Color,
    pub confirm_label: Option<String>,
    pub cancel_label: Option<String>,
}

impl FormConfirm {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: None,
            details: Vec::new(),
            color: Color::Primary,
            confirm_label: None,
            cancel_label: None,
        }
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.details.push(detail.into());
        self
    }

    #[must_use]
    pub fn details(mut self, details: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.details.extend(details.into_iter().map(Into::into));
        self
    }

    #[must_use]
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    #[must_use]
    pub fn danger(mut self) -> Self {
        self.color = Color::Danger;
        self
    }

    #[must_use]
    pub fn warning(mut self) -> Self {
        self.color = Color::Warning;
        self
    }

    #[must_use]
    pub fn confirm_label(mut self, label: impl Into<String>) -> Self {
        self.confirm_label = Some(label.into());
        self
    }

    #[must_use]
    pub fn cancel_label(mut self, label: impl Into<String>) -> Self {
        self.cancel_label = Some(label.into());
        self
    }
}

/// 挂起的表单保存确认态：保留待落库载荷与确认内容，字段变化或取消时清空。
#[derive(Clone, Debug, PartialEq)]
pub struct PendingSaveConfirm {
    pub confirm: FormConfirm,
    pub data: Value,
}

impl PendingSaveConfirm {
    pub fn new(confirm: FormConfirm, data: Value) -> Self {
        Self { confirm, data }
    }

    pub fn confirm(&self) -> &FormConfirm {
        &self.confirm
    }

    pub fn data(&self) -> &Value {
        &self.data
    }
}

/// 只有字段值真的变了，挂起的确认才作废；浏览器随确认事件重发的未变字段与远程选项搜索不算变化。
pub(crate) fn discard_stale_confirm(
    pending: &mut Option<PendingSaveConfirm>,
    change: Option<&FieldChange>,
) {
    if change.is_some_and(FieldChange::is_changed) {
        *pending = None;
    }
}

/// 确认事件到达时已没有挂起内容的提示，避免弹窗关闭后什么都不发生。
pub(crate) fn expired_confirm_message(ctx: &EventCtx<'_>) -> String {
    i18n::text(&ctx, "fly-confirm-expired", &[])
}

impl FlyForm {
    pub fn is_confirm_event(&self, event: &ComponentEvent) -> bool {
        matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == self.confirm_action_name()
    }

    pub fn is_cancel_confirm_event(&self, event: &ComponentEvent) -> bool {
        matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == self.cancel_confirm_action_name()
    }

    pub fn confirm_action_name(&self) -> String {
        format!("{}.confirm", self.submit_action)
    }

    pub fn cancel_confirm_action_name(&self) -> String {
        format!("{}.cancel_confirm", self.submit_action)
    }

    pub fn pending_confirm(&self) -> Option<&PendingSaveConfirm> {
        self.pending_confirm.as_ref()
    }

    pub fn request_confirm(&mut self, confirm: FormConfirm, data: Value) {
        self.pending_confirm = Some(PendingSaveConfirm::new(confirm, data));
    }

    pub fn cancel_confirm(&mut self) {
        self.pending_confirm = None;
    }

    pub fn take_pending_confirm(&mut self) -> Option<PendingSaveConfirm> {
        self.pending_confirm.take()
    }

    /// 带条件确认的一步保存流程：`confirm` 返回 `Some` 时挂起确认弹窗不写库，返回 `None` 直接保存。
    pub async fn save_and_reload_with_confirm<C, CFut, S, SFut, R, RFut>(
        &mut self,
        schema: &Schema,
        ctx: &mut EventCtx<'_>,
        confirm: C,
        save: S,
        reload: R,
    ) -> FlyFormOutcome
    where
        C: FnOnce(&Value) -> CFut,
        CFut: Future<Output = Result<Option<FormConfirm>, ResourceError>>,
        S: FnOnce(Value) -> SFut,
        SFut: Future<Output = Result<(), ResourceError>>,
        R: FnOnce() -> RFut,
        RFut: Future<Output = Result<Value, ResourceError>>,
    {
        let validator = Validator::from_schema(schema.clone());
        let dehydrator = Dehydrator::from_schema(schema.clone());
        let Ok(data) = self.prepare_submit(&validator, &dehydrator, ctx) else {
            return FlyFormOutcome::Failed;
        };
        self.pending_confirm = None;
        match confirm(&data).await {
            Ok(Some(prompt)) => {
                self.request_confirm(prompt, data);
                FlyFormOutcome::PendingConfirm
            }
            Ok(None) => {
                self.commit_save_and_reload(&dehydrator, data, ctx, save, reload)
                    .await
            }
            Err(error) => {
                self.apply_save_error(ctx, &error);
                FlyFormOutcome::Failed
            }
        }
    }

    /// 确认挂起的保存弹窗并真正执行落库与回读（仍受刷新保护与乐观锁版本约束）。
    pub async fn confirm_save_and_reload<S, SFut, R, RFut>(
        &mut self,
        schema: &Schema,
        ctx: &mut EventCtx<'_>,
        save: S,
        reload: R,
    ) -> FlyFormOutcome
    where
        S: FnOnce(Value) -> SFut,
        SFut: Future<Output = Result<(), ResourceError>>,
        R: FnOnce() -> RFut,
        RFut: Future<Output = Result<Value, ResourceError>>,
    {
        let Some(pending) = self.take_pending_confirm() else {
            self.form_error = Some(expired_confirm_message(ctx));
            return FlyFormOutcome::Failed;
        };
        let validator = Validator::from_schema(schema.clone());
        let dehydrator = Dehydrator::from_schema(schema.clone());
        // 确认开着时规则的结论可能已经变了，例如选项下架、时间过期。
        if self.prepare_submit(&validator, &dehydrator, ctx).is_err() {
            return FlyFormOutcome::Failed;
        }
        self.commit_save_and_reload(&dehydrator, pending.data, ctx, save, reload)
            .await
    }
}
