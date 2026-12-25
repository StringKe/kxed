//! 表单提交动作项：渲染为 `<form method="post">` 包裹的提交按钮与隐藏字段，用于菜单内一键提交带 CSRF 令牌的原生 POST 操作（如退出登录）。

use super::builders::{action_chrome_builders, action_hidden_label_builders};
use super::chrome::ActionChrome;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{push_assets, AttrBag, AttrBagExt, Lazy, RenderSink};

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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        let action = self.action.get(ctx);
        let submittable = !self.chrome.disabled.get(ctx) && crate::sdui::url::is_safe_href(&action);
        let mut button_attrs = self
            .chrome
            .attributes(ctx, ElementKind::BUTTON)
            .attr("type", "submit");
        if !submittable {
            button_attrs = button_attrs
                .boolean("disabled", true)
                .aria("disabled", "true")
                .data("kxed-disabled", "");
        }
        let mut form_attrs = AttrBag::new()
            .attr("method", "post")
            .attr("role", "none")
            .data("kxed-submit-guard", "true");
        if let Some(class) = &self.form_class {
            form_attrs = form_attrs.class(class.clone());
        }
        if submittable {
            form_attrs = form_attrs.attr("action", action);
        }
        self.chrome.wrap_tooltip(
            ctx,
            Lazy(|sink: &mut RenderSink<'_>| {
                sink.buf.push_static("<form");
                form_attrs.write_to(sink.buf);
                sink.buf.push_static(">");
                for (name, value) in &self.fields {
                    sink.buf.push_static("<input type=\"hidden\" name=\"");
                    sink.buf.push_attr_escaped(name);
                    sink.buf.push_static("\" value=\"");
                    sink.buf.push_attr_escaped(&value.get(ctx));
                    sink.buf.push_static("\">");
                }
                sink.buf.push_static("<button");
                button_attrs.write_to(sink.buf);
                sink.buf.push_static(">");
                sink.render(self.chrome.content(ctx));
                sink.buf.push_static("</button></form>");
                push_assets(sink, &self.chrome.assets);
            }),
            sink,
        );
    }
}

action_chrome_builders!(PostForm);
action_hidden_label_builders!(PostForm);
