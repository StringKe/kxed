//! 新建与编辑页共用的表单外壳：字段、服务错误、提交区自上而下排列，服务错误因此贴着提交按钮常驻。
//! 外壳声明离开前确认，浏览器 runtime 据此在离开未保存的表单前提示一次；提示文案来自 page root，只有提交超限的说明换成提到明细行的后台版本。

use crate::fly::parts::form::confirm::{
    ACTION_SAVE_CANCEL_CONFIRM, ACTION_SAVE_CONFIRM, FormConfirm, FormConfirmView,
};
use crate::fly::parts::form::shell::{FormShell, render_form_shell};
use crate::fly::resource::{ResourceContract, ResourceError};
use crate::sdui::{
    Button, ComponentEvent, EventCtx, FormState, Link, MountReason, PageLanguage, RenderCtx,
    Schema, Viewer,
};
use kxed_view::RenderSsr;
use std::collections::BTreeMap;

/// 新建页装载初始表单并并发预加载 `Select::options_async` 选项。
pub(super) async fn mount_create_form<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    reason: MountReason,
    page: &impl PageLanguage,
    form: &mut FormState,
) -> Result<(), ResourceError> {
    let blank = resource.blank_form_for(viewer);
    let schema = resource.form_for(crate::fly::resource::FormScope::Create);
    let (prepared, options) = tokio::join!(
        resource.mount_form(viewer, reason, blank),
        crate::sdui::fields::select::async_options::load_schema_options(
            &schema, None, viewer, page
        ),
    );
    form.fill(prepared?);
    form.set_async_options(options?);
    Ok(())
}

/// 认领字段更新；值真正变化时等 `ResourceContract::form_change` 写完再返回。钩子报错只标在该字段上，表单照常保留。
pub(super) async fn apply_change<R: ResourceContract>(
    resource: &R,
    form: &mut FormState,
    event: &ComponentEvent,
    ctx: &mut EventCtx<'_>,
) -> bool {
    let Some(change) = form.handle_event(event, ctx) else {
        return false;
    };
    if !change.is_changed() {
        return true;
    }
    let Some(handler) = resource.form_change() else {
        return true;
    };
    let viewer = ctx.viewer().clone();
    let mut pending = BTreeMap::new();
    let outcome = {
        let mut change_ctx = form.change_ctx(ctx, &mut pending);
        handler
            .on_form_change(&viewer, &change, &mut change_ctx)
            .await
    };
    form.settle_change(ctx, &pending);
    if let Err(error) = outcome {
        let message = error.localized_message(&*ctx);
        ctx.add_error(change.field(), message);
    }
    true
}

/// 一次渲染所需的表单内容。`error` 是非字段的服务错误，`unsaved` 是服务端已收到、尚未保存的改动。
pub(super) struct FormView<'a> {
    pub schema: Schema,
    pub key: Option<String>,
    pub submit: Button,
    pub cancel: Link,
    pub error: Option<&'a str>,
    pub pending_confirm: Option<&'a FormConfirm>,
    pub unsaved: bool,
    pub local_choices: bool,
    /// 分步表单在最后一步之前也能提交：编辑页能在任一步保存，新建页要走完全部步骤。
    pub submit_any_step: bool,
}

pub(super) fn render<'a>(ctx: RenderCtx<'a>, view: FormView<'a>) -> impl RenderSsr + 'a {
    render_with_validation(ctx, view, true)
}

pub(super) fn render_with_validation<'a>(
    ctx: RenderCtx<'a>,
    view: FormView<'a>,
    validate_submit: bool,
) -> impl RenderSsr + 'a {
    let fallback_operation = if view.submit_any_step {
        "edit"
    } else {
        "create"
    };
    render_form_shell(
        ctx,
        FormShell {
            schema: view.schema,
            scope: None,
            key: view.key,
            submit: Some(view.submit),
            cancel: Some(view.cancel),
            extra_actions: Vec::new(),
            error: view.error,
            unsaved: view.unsaved,
            local_choices: view.local_choices,
            confirm_leave: true,
            validate_submit,
            submit_any_step: view.submit_any_step,
            fallback_operation,
            pending_confirm: view.pending_confirm.map(|confirm| FormConfirmView {
                confirm,
                confirm_action: ACTION_SAVE_CONFIRM.to_owned(),
                cancel_action: ACTION_SAVE_CANCEL_CONFIRM.to_owned(),
            }),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{FormView, render};
    use crate::hooks::{
        FormHook, HookAmbient, HookPayload, HookResourcePageKind, HookScope,
        RenderHookRegistration, RenderHookRegistry, RenderHookRuntime,
    };
    use crate::sdui::fields::TextInput;
    use crate::sdui::{Button, Link, RenderCtx, RenderSink, RenderSsrExt, Schema};

    fn write_marker(tag: &'static str, sink: &mut RenderSink<'_>) {
        sink.render(kxed_view::view! {
            <span data-hook=tag></span>
        });
    }

    fn build_view() -> FormView<'static> {
        FormView {
            schema: Schema::new().component(TextInput::make("title")),
            key: Some("edit-form".to_string()),
            submit: Button::make("Save"),
            cancel: Link::make("Cancel", "/users"),
            error: Some("save failed"),
            pending_confirm: None,
            unsaved: true,
            local_choices: false,
            submit_any_step: true,
        }
    }

    #[test]
    fn fly_form_mounts_all_six_hooks_with_dirty_payload_and_scope() {
        let base_ctx = RenderCtx::new("fly-form", 0);
        let baseline = render(base_ctx, build_view()).render_to_string();

        let empty_registry = RenderHookRegistry::new();
        let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
        let empty_ctx = RenderCtx::new("fly-form", 0).with_hook_runtime(empty_rt);
        assert_eq!(baseline, render(empty_ctx, build_view()).render_to_string());

        let mut registry = RenderHookRegistry::new();
        for (slot, tag) in [
            (FormHook::FieldsBefore, "fields-before"),
            (FormHook::FieldsAfter, "fields-after"),
            (FormHook::ActionsBefore, "actions-before"),
            (FormHook::ActionsStart, "actions-start"),
            (FormHook::ActionsEnd, "actions-end"),
            (FormHook::ActionsAfter, "actions-after"),
        ] {
            registry.add(RenderHookRegistration::new(slot, move |ctx, sink| {
                assert!(matches!(
                    ctx.payload,
                    HookPayload::Form {
                        operation: "edit",
                        is_dirty: true,
                    }
                ));
                write_marker(tag, sink);
            }));
        }
        registry.add(
            RenderHookRegistration::new(FormHook::ActionsAfter, |_, sink| {
                write_marker("wrong-resource", sink)
            })
            .scope(HookScope::resource("orders")),
        );

        let ambient = HookAmbient::new().with_resource("users", HookResourcePageKind::Edit, None);
        let runtime = RenderHookRuntime::new(&registry, ambient);
        let ctx = RenderCtx::new("fly-form", 0).with_hook_runtime(runtime);
        let html = render(ctx, build_view()).render_to_string();

        assert!(!html.contains("data-hook=\"wrong-resource\""));
        let ordered = [
            "data-hook=\"fields-before\"",
            "name=\"title\"",
            "data-hook=\"fields-after\"",
            "save failed",
            "data-hook=\"actions-before\"",
            "class=\"kxed-resource-form-actions\"",
            "data-hook=\"actions-start\"",
            "Save",
            "Cancel",
            "data-hook=\"actions-end\"",
            "data-hook=\"actions-after\"",
        ];
        let mut last = 0usize;
        for needle in ordered {
            let pos = html
                .find(needle)
                .unwrap_or_else(|| panic!("missing `{needle}` in rendered fly form:\n{html}"));
            assert!(pos >= last, "expected `{needle}` after previous marker");
            last = pos;
        }
    }
}
