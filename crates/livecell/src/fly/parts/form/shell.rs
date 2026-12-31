//! 统一表单外壳：`FlyForm`、`CreatePage` 与 `EditPage` 共用同一套字段、错误条、操作区与渲染钩子编排。

use super::confirm_view::{ConfirmBubble, FormConfirmView, render_confirm_modal};
use crate::fly::i18n;
use crate::hooks::{FormHook, HookPayload, HookResourcePageKind};
use crate::sdui::{
    Alert, Button, ElementKind, Link, RenderCtx, RenderSink, Schema, SchemaComponent, SchemaNode,
    SchemaRender,
};
use kxed_view::{Lazy, PreEscaped, RenderSsr, view};

/// 一次表单渲染所需的完整外壳配置，支持可选取消链接、自定义附加按钮、作用域与开关离开确认。
pub(crate) struct FormShell<'a> {
    pub schema: Schema,
    pub scope: Option<&'a str>,
    pub key: Option<String>,
    pub submit: Option<Button>,
    pub cancel: Option<Link>,
    pub extra_actions: Vec<SchemaNode>,
    pub error: Option<&'a str>,
    pub unsaved: bool,
    /// 表单没有服务端变化回调：没有联动的选择类字段只在浏览器里改值，提交时一并送达。
    pub local_choices: bool,
    pub confirm_leave: bool,
    /// 提交按钮是否触发客户端表单校验；回读失败后的只读刷新按钮不校验，避免必填项拦住刷新。
    pub validate_submit: bool,
    /// 分步表单在最后一步之前是否允许提前提交：编辑与设置页通常允许，新建页走完最后一步再提交。
    pub submit_any_step: bool,
    pub fallback_operation: &'static str,
    pub pending_confirm: Option<FormConfirmView<'a>>,
}

pub(crate) fn render_form_shell<'a>(
    ctx: RenderCtx<'a>,
    shell: FormShell<'a>,
) -> impl RenderSsr + 'a {
    let fields = crate::sdui::resource::render_fields(shell.scope.unwrap_or_default(), |sink| {
        let base = crate::sdui::resource::closure_ctx(&ctx)
            .with_render_ctx(&ctx)
            .with_local_choices(shell.local_choices);
        match shell.scope {
            Some(scope) => shell.schema.render_schema(&base.for_scope(scope), sink),
            None => shell.schema.render_schema(&base, sink),
        }
    });
    let (wizard, split) = (fields.wizard, fields.split);
    let (fields_html, fields_assets) = (fields.html, fields.assets);
    // 未到最后一步时「下一步」是这一屏唯一的主按钮。
    let submit = match (shell.submit, wizard) {
        (Some(button), Some(position)) if !position.is_last() => {
            shell.submit_any_step.then(|| button.outline())
        }
        (submit, _) => submit,
    };
    let has_actions = submit.is_some() || shell.cancel.is_some() || !shell.extra_actions.is_empty();
    let submit = submit.map(|button| {
        SchemaNode::component(if shell.validate_submit {
            button.extra_attribute("data-livecell-validate", "true")
        } else {
            button
        })
    });
    // 气泡挂在提交按钮上，这一步没有提交按钮时退回弹窗。
    let bubble = shell
        .pending_confirm
        .as_ref()
        .filter(|_| submit.is_some())
        .and_then(|view| ConfirmBubble::new(&ctx, view));
    let has_bubble = bubble.is_some();
    let submit = submit
        .into_iter()
        .chain(bubble.map(SchemaNode::component))
        .collect::<Vec<_>>();
    let cancel = shell
        .cancel
        .map(|cancel| SchemaNode::component(cancel.variant_default()));
    // 分步表单的底栏接在「上一步」「下一步」后面，提交在前；其余表单主按钮在最右。
    let (first, last) = if wizard.is_some() {
        (submit, Vec::new())
    } else {
        (Vec::new(), submit)
    };
    let actions = first
        .into_iter()
        .chain(cancel)
        .chain(shell.extra_actions)
        .chain(last)
        .fold(Schema::new(), Schema::node);
    let limit_message = i18n::text(&ctx, "fly-form-limit", &[]);
    let kind = ctx
        .hook_runtime()
        .and_then(|rt| rt.ambient().resource_page_kind);
    let operation = match kind {
        Some(HookResourcePageKind::Create) => "create",
        Some(HookResourcePageKind::Edit) => "edit",
        Some(HookResourcePageKind::View) => "view",
        Some(HookResourcePageKind::List) => "list",
        None => shell.fallback_operation,
    };
    let payload = HookPayload::Form {
        operation,
        is_dirty: shell.unsaved,
    };
    let form_classes = ElementKind::RESOURCE_FORM.default_classes();
    let footer_classes = ElementKind::RESOURCE_FORM_FOOTER.default_classes();
    let actions_classes = ElementKind::RESOURCE_FORM_ACTIONS.default_classes();
    let confirm_leave_attr = shell.confirm_leave.then_some("");
    let unsaved_attr = (shell.confirm_leave && shell.unsaved).then_some("");
    let blocks_attr = split.then_some("");
    let columns = shell.schema.columns_style();
    let error = shell.error;
    let show_actions =
        has_actions || ctx.has_hook(FormHook::ActionsStart) || ctx.has_hook(FormHook::ActionsEnd);
    // 贴底的保存栏离改动可能隔着几屏，按钮左边说明还有修改没保存；浏览器里未回执的输入由 runtime 改它的 hidden。
    let unsaved_note =
        (split && shell.confirm_leave).then(|| i18n::text(&ctx, "fly-form-unsaved", &[]));
    let saved = !shell.unsaved;
    let alert = move |s: &mut RenderSink<'_>| {
        if let Some(error) = error {
            s.render(ctx.render(Alert::error(error.to_string())));
        }
    };
    let bar = move |s: &mut RenderSink<'_>| {
        if !show_actions {
            return;
        }
        let (note, actions) = (unsaved_note.as_deref(), &actions);
        s.render(view! {
            <div class=actions_classes>
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    ctx.render_hook_to(FormHook::ActionsStart, payload, s);
                })}
                @if let Some(note) = note {
                    <span class="kxed-resource-form-unsaved" hidden=saved>{note}</span>
                }
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    s.render(ctx.render_ref(actions));
                    ctx.render_hook_to(FormHook::ActionsEnd, payload, s);
                })}
            </div>
        });
    };
    let form = view! {
        <div
            class=form_classes
            style=columns.as_deref()
            data-livecell-confirm-leave=confirm_leave_attr
            data-livecell-validate-scope="true"
            data-livecell-limit-message=&limit_message
            data-livecell-key=shell.key.as_deref()
            data-kxed-unsaved=unsaved_attr
            data-kxed-blocks=blocks_attr
        >
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render_hook_to(FormHook::FieldsBefore, payload, s);
            })}
            @if !fields_html.is_empty() {
                {PreEscaped(fields_html.as_str())}
            }
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render_hook_to(FormHook::FieldsAfter, payload, s);
                if split {
                    ctx.render_hook_to(FormHook::ActionsBefore, payload, s);
                } else {
                    alert(s);
                    ctx.render_hook_to(FormHook::ActionsBefore, payload, s);
                    bar(s);
                }
            })}
            @if split && (show_actions || error.is_some()) {
                <div class=footer_classes>
                    {Lazy::new(|s: &mut RenderSink<'_>| {
                        alert(s);
                        bar(s);
                    })}
                </div>
            }
            {Lazy::new(|s: &mut RenderSink<'_>| {
                ctx.render_hook_to(FormHook::ActionsAfter, payload, s);
                if let Some(ref confirm) = shell.pending_confirm
                    && !has_bubble
                {
                    render_confirm_modal(&ctx, confirm, s);
                }
            })}
        </div>
    };
    (
        Lazy::new(move |sink| sink.merge_assets(&fields_assets)),
        form,
    )
}
