//! Tag：独立展示型标签。纯展示时只是一枚语义色标签；可关闭时移除键通过 `data-livecell-click` 回传一次动作，wire 约定与 `Action`、`Button` 共用同一套。

use super::display_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent, Size,
};
use crate::sdui::{push_style, RenderSink, RenderSsr, RenderSsrExt};
use serde_json::Value;

pub struct Tag {
    content: Closure<String>,
    color: Closure<Color>,
    size: Closure<Size>,
    close_action: Option<Closure<String>>,
    close_arguments: Closure<Vec<Value>>,
    close_label: Closure<String>,
}

impl Tag {
    pub fn make(content: impl IntoClosure<String>) -> Self {
        Self {
            content: content.into_closure(),
            color: Closure::value(Color::Gray),
            size: Closure::value(Size::Md),
            close_action: None,
            close_arguments: Closure::value(Vec::new()),
            close_label: crate::sdui::i18n::msg("sdui-remove-tag"),
        }
    }

    pub fn color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.color = color.into_closure();
        self
    }

    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    /// 关闭按钮回传的动作名。不设置时不渲染关闭按钮，Tag 保持纯展示。
    pub fn close_action(mut self, action: impl IntoClosure<String>) -> Self {
        self.close_action = Some(action.into_closure());
        self
    }

    pub fn close_arguments(mut self, arguments: impl IntoIterator<Item = Value>) -> Self {
        self.close_arguments = Closure::value(arguments.into_iter().collect());
        self
    }

    pub fn close_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.close_label = label.into_closure();
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }

    fn close_button(&self, action: &str, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<button type=\"button\" class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TAG_CLOSE.default_classes());
        sink.buf.push_static("\" aria-label=\"");
        sink.buf.push_attr_escaped(&self.close_label.get(ctx));
        sink.buf.push_static("\" data-livecell-click=\"");
        sink.buf.push_attr_escaped(action);
        sink.buf.push_static("\"");
        let arguments = self.close_arguments.get(ctx);
        if !arguments.is_empty() {
            let params =
                serde_json::to_string(&arguments).expect("tag close arguments serialize");
            sink.buf.push_static(" data-livecell-params=\"");
            sink.buf.push_attr_escaped(&params);
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");
        crate::sdui::close_icon().render_to(sink);
        sink.buf.push_static("</button>");
    }
}

impl RenderSsr for Tag {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Tag {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let color = self.color.get(ctx);
        sink.buf.push_static("<span class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TAG.default_classes());
        sink.buf.push_static(" ");
        sink.buf.push_attr_escaped(color.class());
        sink.buf.push_static("\"");
        if let Some(size) = self.size.get(ctx).data_value() {
            sink.buf.push_static(" data-kxed-size=\"");
            sink.buf.push_attr_escaped(size);
            sink.buf.push_static("\"");
        }
        sink.buf.push_static(">");
        sink.buf.push_escaped(&self.content.get(ctx));
        if let Some(action) = &self.close_action {
            self.close_button(&action.get(ctx), ctx, sink);
        }
        sink.buf.push_static("</span>");
        push_style(sink, display_style());
    }
}
