//! Code：行内代码与代码块。块形态可选复制按钮，与 `CodeEntry`/表格列复制按钮同样用 runtime 的 `data-livecell-copy`，不实现语法高亮。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::{push_style, RenderSink, RenderSsr, RenderSsrExt};

pub struct Code {
    text: Closure<String>,
    block: bool,
    syntax: Option<Closure<String>>,
    copyable: bool,
    copy_label: Closure<String>,
}

impl Code {
    pub fn inline(text: impl IntoClosure<String>) -> Self {
        Self::new(text, false)
    }

    pub fn block(text: impl IntoClosure<String>) -> Self {
        Self::new(text, true)
    }

    fn new(text: impl IntoClosure<String>, block: bool) -> Self {
        Self {
            text: text.into_closure(),
            block,
            syntax: None,
            copyable: false,
            copy_label: crate::sdui::i18n::msg("sdui-copy"),
        }
    }

    /// 代码语法名写成 `data-language`（高亮器的通行属性），只在块形态生效，schema 层不自带高亮。
    pub fn syntax(mut self, syntax: impl IntoClosure<String>) -> Self {
        self.syntax = Some(syntax.into_closure());
        self
    }

    /// 复制按钮，只在块形态渲染。
    pub fn copyable(mut self) -> Self {
        self.copyable = true;
        self
    }

    pub fn copy_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.copy_label = label.into_closure();
        self
    }

    pub fn render(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }

    pub fn render_to_string(&self) -> String {
        RenderSsrExt::render_to_string(self)
    }

    fn copy_button(&self, text: &str, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<button type=\"button\" class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::COPY_BUTTON.default_classes());
        sink.buf.push_static("\" data-livecell-copy=\"");
        sink.buf.push_attr_escaped(text);
        sink.buf.push_static("\">");
        sink.buf.push_escaped(&self.copy_label.get(ctx));
        sink.buf.push_static("</button>");
    }
}

impl RenderSsr for Code {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.render_schema(&ClosureCtx::empty(), sink);
    }
}

impl SchemaComponent for Code {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let text = self.text.get(ctx);
        if !self.block {
            sink.buf.push_static("<code class=\"kxed-code\">");
            sink.buf.push_escaped(&text);
            sink.buf.push_static("</code>");
            push_style(sink, display_style());
            return;
        }
        sink.buf
            .push_static("<div class=\"kxed-code-block\"><pre class=\"kxed-code-pre\"");
        if let Some(syntax) = &self.syntax {
            let syntax = syntax.get(ctx);
            if !syntax.is_empty() {
                sink.buf.push_static(" data-language=\"");
                sink.buf.push_attr_escaped(&syntax);
                sink.buf.push_static("\"");
            }
        }
        sink.buf.push_static("><code>");
        sink.buf.push_escaped(&text);
        sink.buf.push_static("</code></pre>");
        if self.copyable && !text.is_empty() {
            self.copy_button(&text, ctx, sink);
        }
        sink.buf.push_static("</div>");
        push_style(sink, display_style());
    }
}
