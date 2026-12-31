use crate::hooks::{FormHook, HookPayload, HookResourcePageKind};
use crate::sdui::actions::{Button, Link};
use crate::sdui::schema::{ElementKind, Schema, shape};
use crate::sdui::{
    Lazy, PreEscaped, RenderCtx, RenderSink, SchemaRender, View, WizardPosition, observe_wizard,
    render_with_assets, view,
};

/// 预先渲染的表单内容。底栏怎么排取决于里面有几个带标题的区块、向导停在哪一步，两者都要等内容渲染完才知道。
pub(crate) struct FormFields {
    pub html: String,
    pub assets: kxed_view::Assets,
    pub wizard: Option<WizardPosition>,
    /// 带标题的区块有两个及以上：各自成块，底栏贴在内容区底部。分步表单不拆。
    pub split: bool,
}

pub(crate) fn render_fields(scope: &str, render: impl FnOnce(&mut RenderSink<'_>)) -> FormFields {
    let (((html, assets), titled), wizard) =
        observe_wizard(|| shape::observe_titled_blocks(scope, || render_with_assets(render)));
    FormFields {
        html,
        assets,
        wizard,
        split: wizard.is_none() && titled >= 2,
    }
}

/// 动作由应用层提供，使通用表单不依赖 Resource 的事件名称与保存流程。
pub fn render_form(
    ctx: RenderCtx<'_>,
    schema: Schema,
    submit: Button,
    cancel: Option<Link>,
) -> impl View + '_ {
    let columns = schema.columns_style();
    let fields = render_fields("", |sink| sink.render(ctx.render_ref(&schema)));
    let submit = submit.extra_attribute("data-livecell-validate", "true");
    // 与 Fly 新建、编辑页的提交区同形：取消是默认按钮，不是文字链接。
    let cancel = cancel.map(Link::variant_default);
    let actions = match (cancel, fields.wizard) {
        (Some(cancel), Some(_)) => Schema::new().component(submit).component(cancel),
        (Some(cancel), None) => Schema::new().component(cancel).component(submit),
        (None, _) => Schema::new().component(submit),
    };
    render_form_shell(ctx, fields, columns, actions, "form", false)
}

fn render_form_shell<'a>(
    ctx: RenderCtx<'a>,
    fields: FormFields,
    columns: Option<String>,
    actions: Schema,
    fallback_op: &'static str,
    is_dirty: bool,
) -> impl View + 'a {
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
    let footer_class = ElementKind::RESOURCE_FORM_FOOTER.default_classes();
    let actions_class = ElementKind::RESOURCE_FORM_ACTIONS.default_classes();
    let blocks = fields.split.then_some("");
    let bar = move |sink: &mut RenderSink<'_>| {
        let actions = &actions;
        sink.render(view! {
            <div class={actions_class}>
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    ctx.render_hook_to(FormHook::ActionsStart, payload, s);
                    s.render(ctx.render_ref(actions));
                    ctx.render_hook_to(FormHook::ActionsEnd, payload, s);
                })}
            </div>
        });
    };
    view! {
        <div
            class={form_class}
            style=columns.as_deref()
            data-livecell-validate-scope="true"
            data-kxed-blocks=blocks
        >
            {Lazy::new(|s: &mut RenderSink<'_>| {
                s.merge_assets(&fields.assets);
                ctx.render_hook_to(FormHook::FieldsBefore, payload, s);
                s.render(PreEscaped(fields.html.as_str()));
                ctx.render_hook_to(FormHook::FieldsAfter, payload, s);
                ctx.render_hook_to(FormHook::ActionsBefore, payload, s);
            })}
            @if fields.split {
                <div class={footer_class}>{Lazy::new(|s: &mut RenderSink<'_>| bar(s))}</div>
            } else {
                {Lazy::new(|s: &mut RenderSink<'_>| bar(s))}
            }
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render_hook_to(FormHook::ActionsAfter, payload, s);
            })}
        </div>
    }
}
