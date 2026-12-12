//! 新建与编辑页共用的表单外壳：字段、服务错误、提交区自上而下排列，服务错误因此贴着提交按钮常驻。
//! 外壳声明离开前确认，浏览器 runtime 据此在离开未保存的表单前提示一次；提示文案来自 page root，只有提交超限的说明换成提到明细行的后台版本。

use crate::fly::i18n;
use crate::fly::resource::{ResourceContract, ResourceError};
use crate::hooks::{FormHook, HookPayload, HookResourcePageKind};
use crate::sdui::{
    observe_wizard, render_with_assets, Alert, Button, ElementKind, FormState, Link, MountReason,
    PageLanguage, RenderCtx, RenderSink, Schema, SchemaRender, Viewer,
};
use kxed_view::{view, Lazy, PreEscaped};
use std::cell::RefCell;

/// 新建页装载初始表单并并发预加载 `Select::options_async` 选项。
pub(super) async fn mount_create_form<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    reason: MountReason,
    page: &impl PageLanguage,
    form: &mut FormState,
) -> Result<(), ResourceError> {
    let blank = resource.blank_form_for(viewer);
    let schema = resource.create_form();
    let (prepared, options) = tokio::join!(
        resource.mount_form(viewer, reason, blank),
        crate::sdui::fields::select::async_options::load_schema_options(&schema, viewer, page),
    );
    form.fill(prepared?);
    form.set_async_options(options?);
    Ok(())
}

/// 一次渲染所需的表单内容。`error` 是非字段的服务错误，`unsaved` 是服务端已收到、尚未保存的改动。
pub(super) struct FormView<'a> {
    pub schema: Schema,
    pub key: Option<String>,
    pub submit: Button,
    pub cancel: Link,
    pub error: Option<&'a str>,
    pub unsaved: bool,
    /// 分步表单在最后一步之前也能提交：编辑页能在任一步保存，新建页要走完全部步骤。
    pub submit_any_step: bool,
}

pub(super) fn render(ctx: &RenderCtx<'_>, view: FormView<'_>, sink: &mut RenderSink<'_>) {
    let ((fields_html, fields_assets), wizard) =
        observe_wizard(|| render_with_assets(|s| ctx.render(view.schema, s)));
    // 未到最后一步时「下一步」是这一屏唯一的主按钮。
    let submit = match wizard {
        Some(position) if !position.is_last() => {
            view.submit_any_step.then(|| view.submit.outlined())
        }
        _ => Some(view.submit),
    };
    let actions = submit
        .into_iter()
        .map(|button| button.extra_attribute("data-livecell-validate", "true"))
        .fold(Schema::new(), Schema::component)
        .component(view.cancel.button());
    let limit_message = i18n::text(ctx, "fly-form-limit", &[]);
    let kind = ctx
        .hook_runtime()
        .and_then(|rt| rt.ambient().resource_page_kind);
    let operation = match kind {
        Some(HookResourcePageKind::Create) => "create",
        Some(HookResourcePageKind::Edit) => "edit",
        Some(HookResourcePageKind::View) => "view",
        Some(HookResourcePageKind::List) => "list",
        None if view.submit_any_step => "edit",
        None => "create",
    };
    let payload = HookPayload::Form {
        operation,
        is_dirty: view.unsaved,
    };

    let form_classes = ElementKind::RESOURCE_FORM.default_classes();
    let actions_classes = ElementKind::RESOURCE_FORM_ACTIONS.default_classes();
    let unsaved_attr = view.unsaved.then_some("");
    let actions_cell = RefCell::new(Some(actions));
    let error = view.error;
    let fields_html = fields_html.as_str();

    sink.assets.extend_assets(&fields_assets);
    sink.render(view! {
        <div
            class=form_classes
            data-livecell-confirm-leave=""
            data-livecell-validate-scope="true"
            data-livecell-limit-message=&limit_message
            data-livecell-key=view.key.as_deref()
            data-kxed-unsaved=unsaved_attr
        >
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render_hook_to(FormHook::FieldsBefore, payload, s);
            })}
            @if !fields_html.is_empty() {
                {PreEscaped(fields_html)}
            }
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render_hook_to(FormHook::FieldsAfter, payload, s);
                if let Some(error) = error {
                    ctx.render(Alert::error(error.to_string()), s);
                }
                ctx.render_hook_to(FormHook::ActionsBefore, payload, s);
            })}
            <div class=actions_classes>
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    ctx.render_hook_to(FormHook::ActionsStart, payload, s);
                    if let Some(actions) = actions_cell.borrow_mut().take() {
                        ctx.render(actions, s);
                    }
                    ctx.render_hook_to(FormHook::ActionsEnd, payload, s);
                })}
            </div>
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render_hook_to(FormHook::ActionsAfter, payload, s);
            })}
        </div>
    });
}

#[cfg(test)]
mod tests {
    use super::{render, FormView};
    use crate::hooks::{
        FormHook, HookAmbient, HookPayload, HookResourcePageKind, HookScope,
        RenderHookRegistration, RenderHookRegistry, RenderHookRuntime,
    };
    use crate::sdui::fields::TextInput;
    use crate::sdui::{render_to_string, Button, Link, RenderCtx, RenderSink, Schema};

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
            unsaved: true,
            submit_any_step: true,
        }
    }

    #[test]
    fn fly_form_mounts_all_six_hooks_with_dirty_payload_and_scope() {
        let base_ctx = RenderCtx::new("fly-form", 0);
        let baseline = render_to_string(|sink| render(&base_ctx, build_view(), sink));

        let empty_registry = RenderHookRegistry::new();
        let empty_rt = RenderHookRuntime::new(&empty_registry, HookAmbient::new());
        let empty_ctx = RenderCtx::new("fly-form", 0).with_hook_runtime(empty_rt);
        assert_eq!(
            baseline,
            render_to_string(|sink| render(&empty_ctx, build_view(), sink))
        );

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
        let html = render_to_string(|sink| render(&ctx, build_view(), sink));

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
