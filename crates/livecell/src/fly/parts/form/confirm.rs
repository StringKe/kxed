//! 表单保存前条件确认：`EditPage`、`CreatePage` 与 `FlyForm` 共用的确认描述、挂起状态与受控弹窗渲染。

use super::{FlyForm, FlyFormOutcome};
use crate::fly::ResourceError;
use crate::fly::i18n;
use crate::sdui::schema::{Color, ElementKind};
use crate::sdui::{
    AttrBag, AttrBagExt, Button, ComponentEvent, ComponentOperation, Dehydrator, EventCtx,
    FieldChange, RenderCtx, RenderSink, RenderSsr, Schema, SchemaRender, Validator,
};
use serde_json::Value;
use std::future::Future;

/// 资源表单确认保存事件。
pub const ACTION_SAVE_CONFIRM: &str = "$resource.save.confirm";
/// 资源表单取消保存确认事件。
pub const ACTION_SAVE_CANCEL_CONFIRM: &str = "$resource.save.cancel_confirm";

/// 表单校验与脱水通过后、真正写库前弹出的条件确认描述。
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
            color: Color::Warning,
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

/// 挂起的表单保存确认态：保留待落库载荷与确认弹窗内容，字段变化或取消时清空。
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
        if self.refresh_pending {
            self.form_error = Some(i18n::text(&ctx, "fly-saved-reload-failed", &[]));
            return FlyFormOutcome::Failed;
        }
        if self.version.requires_reload() {
            self.apply_save_error(ctx, &ResourceError::version_conflict());
            return FlyFormOutcome::Failed;
        }
        let dehydrator = Dehydrator::from_schema(schema.clone());
        self.commit_save_and_reload(&dehydrator, pending.data, ctx, save, reload)
            .await
    }
}

/// 传给 `FormShell` 渲染受控确认弹窗的视图参数。
pub(crate) struct FormConfirmView<'a> {
    pub confirm: &'a FormConfirm,
    pub confirm_action: String,
    pub cancel_action: String,
}

/// 渲染由服务端状态控制的确认弹窗，复用 `kxed-modal` 样式与 Livecell 动作派发。
pub(crate) fn render_confirm_modal(
    ctx: &RenderCtx<'_>,
    view: &FormConfirmView<'_>,
    sink: &mut RenderSink<'_>,
) {
    let eval_ctx = crate::sdui::resource::closure_ctx(ctx).with_render_ctx(ctx);
    let cancel_label = view
        .confirm
        .cancel_label
        .clone()
        .unwrap_or_else(|| eval_ctx.sdui("sdui-cancel"));
    let confirm_label = view
        .confirm
        .confirm_label
        .clone()
        .unwrap_or_else(|| eval_ctx.sdui("sdui-confirm"));

    let cancel_btn = Button::make(cancel_label)
        .variant_default()
        .action(view.cancel_action.clone())
        .alpine("x-ref", "formConfirmCancel");
    let confirm_btn = Button::make(confirm_label)
        .color(view.confirm.color)
        .action(view.confirm_action.clone());

    let details = &view.confirm.details;
    let body = crate::view! {
        @if !details.is_empty() {
            <div class="kxed-modal-body">
                <ul class="kxed-form-confirm-details">
                    @for item in details {
                        <li>{item.as_str()}</li>
                    }
                </ul>
            </div>
        }
    };
    let footer_actions = crate::sdui::Lazy::new(|s: &mut RenderSink<'_>| {
        s.render(ctx.render_ref(&cancel_btn));
        s.render(ctx.render_ref(&confirm_btn));
    });
    render_confirm_shell(
        ctx,
        view.confirm.title.as_str(),
        view.confirm.description.as_deref(),
        body,
        footer_actions,
        sink,
    );
}

/// 受控确认弹窗的外壳。`footer` 里的取消按钮要带 `x-ref="formConfirmCancel"`，Escape、关闭键与点遮罩都点它。
pub(crate) fn render_confirm_shell(
    ctx: &RenderCtx<'_>,
    title: &str,
    description: Option<&str>,
    body: impl RenderSsr,
    footer: impl RenderSsr,
    sink: &mut RenderSink<'_>,
) {
    crate::sdui::bundles::push_sdui_components(sink);
    crate::sdui::bundles::push_ui_extras(sink);
    let close_label = crate::sdui::resource::closure_ctx(ctx)
        .with_render_ctx(ctx)
        .sdui("sdui-close");
    let heading_id = "kxed-form-confirm-heading";
    let description_id = "kxed-form-confirm-description";
    let mut panel_attrs = AttrBag::new()
        .class("kxed-modal-panel")
        .role("dialog")
        .aria("modal", "true")
        .aria("labelledby", heading_id)
        .tabindex(-1);
    if description.is_some() {
        panel_attrs = panel_attrs.aria("describedby", description_id);
    }
    crate::view! {
        <div
            class="kxed-modal"
            data-kxed-open="true"
            data-kxed-form-confirm="true"
            x-data="kxedFormConfirm()"
            x-on:keydown.escape.window="escape($event)"
            x-on:keydown.tab.window="trap($event)"
        >
            <div class="kxed-modal-backdrop" x-on:click="cancel()"></div>
            <div ..panel_attrs>
                <div class={ElementKind::MODAL_HEADER.default_classes()}>
                    <h2 id={heading_id} class="kxed-modal-heading">{title}</h2>
                    {crate::sdui::close_button(
                        close_label.as_str(),
                        crate::sdui::Size::Md,
                        crate::sdui::CloseVariant::Subtle,
                        AttrBag::new()
                            .class(ElementKind::MODAL_CLOSE.default_classes())
                            .attr("x-on:click", "cancel()"),
                    )}
                </div>
                @if let Some(description) = description {
                    <p id={description_id} class="kxed-modal-description">{description}</p>
                }
                {body}
                <div class={ElementKind::MODAL_FOOTER.default_classes()}>
                    {footer}
                </div>
            </div>
        </div>
    }
    .render_to(sink);
}
