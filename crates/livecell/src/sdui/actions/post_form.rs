//! 表单提交动作项：渲染为 `<form method="post">` 包裹的提交按钮与隐藏字段，用于菜单内一键提交带 CSRF 令牌的原生 POST 操作（如退出登录）。

use super::builders::action_chrome_builders;
use super::chrome::ActionChrome;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{Html, HtmlButton, HtmlForm, HtmlInput, ToHtml};

pub struct PostForm {
    chrome: ActionChrome,
    action: Closure<String>,
    fields: Vec<(String, Closure<String>)>,
    form_class: Option<String>,
}

impl PostForm {
    pub fn make(label: impl IntoClosure<String>, action: impl IntoClosure<String>) -> Self {
        Self {
            chrome: ActionChrome::new(label),
            action: action.into_closure(),
            fields: Vec::new(),
            form_class: None,
        }
    }

    /// 追加一个随表单提交的隐藏字段（`<input type="hidden">`）。
    pub fn field(mut self, name: impl Into<String>, value: impl IntoClosure<String>) -> Self {
        self.fields.push((name.into(), value.into_closure()));
        self
    }

    /// 追加账户/会话表单标准的 `csrf` 隐藏字段。
    pub fn csrf(self, token: impl IntoClosure<String>) -> Self {
        self.field("csrf", token)
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.chrome.disabled = disabled.into_closure();
        self
    }

    pub fn form_class(mut self, class: impl Into<String>) -> Self {
        self.form_class = Some(class.into());
        self
    }

    pub(crate) fn is_danger(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome.color.get(ctx) == crate::sdui::schema::Color::Danger
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
        }
        let action = self.action.get(ctx);
        let submittable = !self.chrome.disabled.get(ctx) && crate::sdui::url::is_safe_href(&action);
        let attributes = self.chrome.attributes(ctx, ElementKind::BUTTON);
        let mut button = HtmlButton::new()
            .with_attributes(attributes)
            .r#type("submit")
            .child(self.chrome.content(ctx));
        if !submittable {
            button = button
                .disabled()
                .attr("aria-disabled", "true")
                .data("kxed-disabled", "");
        }
        let mut form = HtmlForm::new().method("post").role("none");
        if let Some(class) = &self.form_class {
            form = form.class(class);
        }
        if submittable {
            form = form.action(action);
        }
        for (name, value) in &self.fields {
            form = form.child(
                HtmlInput::new()
                    .r#type("hidden")
                    .name(name)
                    .value(value.get(ctx)),
            );
        }
        form = form.child(button);
        self.chrome
            .wrap_tooltip(ctx, form.to_html().with_assets(&self.chrome.assets))
    }
}

action_chrome_builders!(PostForm);
