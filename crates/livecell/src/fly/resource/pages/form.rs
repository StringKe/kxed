//! 新建与编辑页共用的表单外壳：字段、服务错误、提交区自上而下排列，服务错误因此贴着提交按钮常驻。
//! 外壳声明离开前确认，浏览器 runtime 据此在离开未保存的表单前提示一次；提示文案来自 page root，只有提交超限的说明换成提到明细行的后台版本。

use crate::fly::i18n;
use crate::fly::resource::{ResourceContract, ResourceError};
use crate::sdui::elements::{HtmlDiv, ToHtml};
use crate::sdui::{
    observe_wizard, Alert, Button, ElementKind, FormState, Html, Link, MountReason, PageLanguage,
    RenderCtx, Schema, SchemaRender, Viewer,
};

/// 并发加载表单中全部 `Select::options_async` 字段并缓存到 `FormState`。
pub(super) async fn load_async_options(
    schema: &Schema,
    viewer: &Viewer,
    page: &impl PageLanguage,
    form: &mut FormState,
) -> Result<(), ResourceError> {
    let options =
        crate::sdui::fields::select::async_options::load_schema_options(schema, viewer, page)
            .await?;
    form.set_async_options(options);
    Ok(())
}

/// 新建页装载初始表单并并发预加载 `Select::options_async` 选项。
pub(super) async fn mount_create_form<R: ResourceContract>(
    resource: &R,
    viewer: &Viewer,
    reason: MountReason,
    page: &impl PageLanguage,
    form: &mut FormState,
) -> Result<(), ResourceError> {
    let blank = resource.blank_form_for(viewer);
    let prepared = resource.mount_form(viewer, reason, blank).await?;
    form.fill(prepared);
    let schema = resource.create_form();
    load_async_options(&schema, viewer, page, form).await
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

pub(super) fn render(ctx: &RenderCtx<'_>, view: FormView<'_>) -> Html {
    let (fields, wizard) = observe_wizard(|| ctx.render(view.schema));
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
    let mut form = HtmlDiv::new()
        .class(ElementKind::RESOURCE_FORM.default_classes())
        .data("livecell-confirm-leave", "")
        .data("livecell-validate-scope", "true")
        .data(
            "livecell-limit-message",
            i18n::text(ctx, "fly-form-limit", &[]),
        )
        .child(fields);
    if let Some(key) = view.key {
        form = form.data("livecell-key", key);
    }
    if view.unsaved {
        form = form.data("kxed-unsaved", "");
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
