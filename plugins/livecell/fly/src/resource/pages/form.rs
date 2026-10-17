//! 新建与编辑页共用的表单外壳：字段、服务错误、提交区自上而下排列，服务错误因此贴着提交按钮常驻。
//! 外壳声明离开守卫，浏览器 runtime 据此在离开未保存的表单前提示一次；提示文案来自 page root，
//! 只有提交超限的说明换成提到明细行的后台版本。

use crate::i18n;
use kxed_livecell_sdui::elements::{HtmlDiv, ToHtml};
use kxed_livecell_sdui::{Alert, Button, ElementKind, Html, Link, RenderCtx, Schema, SchemaRender};

/// 一次渲染所需的表单内容。`error` 是非字段的服务错误，`unsaved` 是服务端已收到、尚未保存的改动。
pub(super) struct FormView<'a> {
    pub schema: Schema,
    pub submit: Button,
    pub cancel: Link,
    pub error: Option<&'a str>,
    pub unsaved: bool,
}

pub(super) fn render(ctx: &RenderCtx<'_>, view: FormView<'_>) -> Html {
    let actions = Schema::new()
        .component(view.submit)
        .component(view.cancel.button());
    let mut form = HtmlDiv::new()
        .class(ElementKind::RESOURCE_FORM.default_classes())
        .data("livecell-guard-leave", "")
        .data(
            "livecell-limit-message",
            i18n::render_text(ctx, "fly-form-limit", &[]),
        )
        .child(ctx.render(view.schema));
    if view.unsaved {
        form = form.data("livecell-guard-active", "");
    }
    if let Some(error) = view.error {
        form = form.child(ctx.render(Alert::error(error.to_string())));
    }
    form.child(
        HtmlDiv::new()
            .class(ElementKind::RESOURCE_FORM_ACTIONS.default_classes())
            .child(ctx.render(actions)),
    )
    .to_html()
}
