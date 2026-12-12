//! MarkdownEditor：源文本用 textarea 编辑，预览由服务端渲染。
//! 每次 live 往返都会重渲染整棵组件树，预览因此天然跟随输入，浏览器不需要 Markdown 库，也不存在两套解析规则不一致的问题。

mod alpine;
#[cfg(test)]
mod tests;
mod toolbar;

pub use toolbar::MarkdownButton;

use crate::sdui::markdown::markdown_body;
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure, LiveBinding, PreparedField,
};
use crate::sdui::{
    render_to_string, view, AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr,
};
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
        field.assets = std::mem::take(&mut field.assets)
            .styles([crate::sdui::style!(file: "assets/markdown.css")]);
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

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let control = {
            let ctx = prepared.ctx();
            let locked = !prepared.field().is_interactive(&ctx);
            let show_preview = self.preview.get(&ctx);
            let wrap_class = ElementKind::MARKDOWN_WRAP.default_classes();
            let preview_class = ElementKind::MARKDOWN_PREVIEW.default_classes();
            let editor_attrs = self.editor_attributes(&prepared, &ctx);
            let field_name = prepared.name.as_str();
            let value_ref = value.as_str();
            let ctx_ref = &ctx;
            render_to_string(|s| {
                s.render(view! {
                    <div class=wrap_class>
                        @if !self.buttons.is_empty() {
                            {Lazy::new(|s2: &mut RenderSink<'_>| {
                                toolbar::render(&self.buttons, locked, field_name, ctx_ref, s2);
                            })}
                        }
                        <textarea ..editor_attrs>{value_ref}</textarea>
                        @if show_preview {
                            <div class=preview_class>
                                {Lazy::new(|s2: &mut RenderSink<'_>| markdown_body(value_ref).render_to(s2))}
                            </div>
                        }
                    </div>
                });
            })
        };
        prepared.wrap(PreEscaped(control), FieldChrome::Group, None, sink);
    }

    fn editor_attributes(&self, prepared: &PreparedField<'_>, ctx: &ClosureCtx<'_>) -> AttrBag {
        prepared
            .control_attributes()
            .id(&prepared.name)
            .name(&prepared.name)
            .attr("rows", self.rows.get(ctx).max(1).to_string())
            .attr("x-ref", EDITOR_REF)
    }
}

field_builders!(MarkdownEditor);
