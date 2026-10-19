//! MarkdownEditor：源文本用 textarea 编辑，预览由服务端渲染。每次 live 往返都会重渲染整棵
//! 组件树，预览因此天然跟随输入，浏览器不需要 Markdown 库，也不存在两套解析规则不一致的问题。

mod alpine;
#[cfg(test)]
mod tests;
mod toolbar;

pub use toolbar::MarkdownButton;

use crate::markdown::markdown_body;
use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure, LiveBinding, PreparedField,
};
use crate::{Html, HtmlDiv, HtmlTextarea, ToHtml};
use alpine::{EDITOR_REF, TOOLBAR_SCOPE};
use std::time::Duration;

/// 预览跟随输入：debounce 太小会把每次按键打成一次往返，太大预览看起来像卡住。
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(400);

pub struct MarkdownEditor {
    pub(super) field: Field,
    value: Closure<String>,
    rows: Closure<u16>,
    buttons: Vec<MarkdownButton>,
    preview: Closure<bool>,
}

impl MarkdownEditor {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::MARKDOWN_EDITOR);
        // 预览是服务端渲染的，没有 live 绑定就永远停在 mount 时那一版。
        field.live = Some(LiveBinding::input().debounce(PREVIEW_DEBOUNCE));
        field.debounce = Closure::value(PREVIEW_DEBOUNCE);
        field.wrapper_data = Closure::value(TOOLBAR_SCOPE.to_string());
        field.assets =
            std::mem::take(&mut field.assets).styles([crate::style!(file: "assets/markdown.css")]);
        Self {
            field,
            value: Closure::value(String::new()),
            rows: Closure::value(8),
            buttons: MarkdownButton::defaults(),
            preview: Closure::value(true),
        }
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn rows(mut self, rows: impl IntoClosure<u16>) -> Self {
        self.rows = rows.into_closure();
        self
    }

    /// 用给定按钮整体替换默认工具栏。
    pub fn toolbar_buttons(mut self, buttons: impl IntoIterator<Item = MarkdownButton>) -> Self {
        self.buttons = buttons.into_iter().collect();
        self
    }

    /// 在当前工具栏末尾追加一个按钮。
    pub fn toolbar_button(mut self, button: MarkdownButton) -> Self {
        self.buttons.push(button);
        self
    }

    pub fn without_toolbar(mut self) -> Self {
        self.buttons.clear();
        self
    }

    pub fn without_preview(self) -> Self {
        self.without_preview_if(true)
    }

    pub fn without_preview_if(mut self, off: impl IntoClosure<bool>) -> Self {
        let off = off.into_closure();
        self.preview = Closure::new(move |ctx| !off.get(ctx));
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let ctx = prepared.ctx();
        let locked = prepared.field().disabled.get(&ctx) || prepared.field().readonly.get(&ctx);
        let mut container = HtmlDiv::new().class(ElementKind::MARKDOWN_WRAP.default_classes());
        if !self.buttons.is_empty() {
            container =
                container.child(toolbar::render(&self.buttons, locked, &prepared.name, &ctx));
        }
        container = container.child(self.editor(&prepared, &value, &ctx));
        if self.preview.get(&ctx) {
            container = container.child(
                HtmlDiv::new()
                    .class(ElementKind::MARKDOWN_PREVIEW.default_classes())
                    .child(markdown_body(&value)),
            );
        }
        prepared.wrap(container.to_html(), FieldChrome::Group, None)
    }

    fn editor(&self, prepared: &PreparedField<'_>, value: &str, ctx: &ClosureCtx<'_>) -> Html {
        HtmlTextarea::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .name(&prepared.name)
            .rows(self.rows.get(ctx).max(1))
            .attr("x-ref", EDITOR_REF)
            .child(Html::text(value))
            .to_html()
    }
}

field_builders!(MarkdownEditor);
