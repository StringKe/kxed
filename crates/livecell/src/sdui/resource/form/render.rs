use crate::hooks::{FormHook, HookPayload, HookResourcePageKind};
use crate::sdui::actions::{Button, Link};
use crate::sdui::schema::{ElementKind, Schema};
use crate::sdui::{view, Lazy, RenderCtx, RenderSink, RenderSsr, SchemaRender};

/// 动作由应用层提供，使通用表单不依赖 Resource 的事件名称与保存流程。
pub fn render_form(
    ctx: &RenderCtx<'_>,
    schema: Schema,
    submit: Button,
    cancel: Option<Link>,
    sink: &mut RenderSink<'_>,
) {
    let mut actions =
        Schema::new().component(submit.extra_attribute("data-livecell-validate", "true"));
    // 与 Fly 新建、编辑页的提交区同形：取消是默认按钮，不是文字链接。
    if let Some(cancel) = cancel {
        actions = actions.component(cancel.button());
    }
    render_form_shell(ctx, schema, actions, "form", false, sink);
}

fn render_form_shell(
    ctx: &RenderCtx<'_>,
    fields: Schema,
    actions: Schema,
    fallback_op: &'static str,
    is_dirty: bool,
    sink: &mut RenderSink<'_>,
) {
    let operation = match ctx
        .hook_runtime()
        .and_then(|r| r.ambient().resource_page_kind)
    {
        Some(HookResourcePageKind::Create) => "create",
        Some(HookResourcePageKind::Edit) => "edit",
        Some(HookResourcePageKind::View) => "view",
        Some(HookResourcePageKind::List) => "list",
        None => fallback_op,
    };
    let payload = HookPayload::Form {
        operation,
        is_dirty,
    };
    let form_class = ElementKind::RESOURCE_FORM.default_classes();
    let actions_class = ElementKind::RESOURCE_FORM_ACTIONS.default_classes();
    let fields_ref = &fields;
    let actions_ref = &actions;
    view! {
        <div class={form_class} data-livecell-validate-scope="true">
            {Lazy::new(|s| {
                ctx.render_hook_to(FormHook::FieldsBefore, payload, s);
                ctx.render_ref(fields_ref, s);
                ctx.render_hook_to(FormHook::FieldsAfter, payload, s);
                ctx.render_hook_to(FormHook::ActionsBefore, payload, s);
            })}
            <div class={actions_class}>
                {Lazy::new(|s| {
                    ctx.render_hook_to(FormHook::ActionsStart, payload, s);
                    ctx.render_ref(actions_ref, s);
                    ctx.render_hook_to(FormHook::ActionsEnd, payload, s);
                })}
            </div>
            {Lazy::new(|s| {
                ctx.render_hook_to(FormHook::ActionsAfter, payload, s);
            })}
        </div>
    }
    .render_to(sink);
}
