//! Code：行内代码与代码块。块形态可选复制按钮，与 `CodeEntry`/表格列复制按钮同样用 runtime 的 `data-livecell-copy`，不实现语法高亮。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::{push_style, view, RenderSink, RenderSsr, RenderSsrExt};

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
        let classes = ElementKind::COPY_BUTTON.default_classes();
        let label = self.copy_label.get(ctx);
        view! {
            <button type="button" class={classes} data-livecell-copy={text}>
                {&label}
            </button>
        }
        .render_to(sink);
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
            view! {
                <code class="kxed-code">{&text}</code>
            }
            .render_to(sink);
            push_style(sink, display_style());
            return;
        }
        let syntax = self
            .syntax
            .as_ref()
            .map(|syntax| syntax.get(ctx))
            .filter(|syntax| !syntax.is_empty());
        let show_copy = self.copyable && !text.is_empty();
        let text_ref = text.as_str();
        view! {
            <div class="kxed-code-block">
                <pre class="kxed-code-pre" data-language={syntax.as_deref()}>
                    <code>{text_ref}</code>
                </pre>
                @if show_copy {
                    {crate::sdui::Lazy::new(|s| self.copy_button(text_ref, ctx, s))}
                }
            </div>
        }
        .render_to(sink);
        push_style(sink, display_style());
    }
}
