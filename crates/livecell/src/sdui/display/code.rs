//! Code：行内代码与代码块。块形态可选复制键，与 `CodeEntry`/表格列复制键同用 `CopyButton`，不实现语法高亮。

use super::display_style;
use crate::sdui::actions::CopyButton;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{PreEscaped, RenderSink, RenderSsr, stylesheet, view};

pub struct Code {
    text: Closure<String>,
    block: bool,
    syntax: Option<Closure<String>>,
    copyable: bool,
    copy_label: Closure<String>,
    weight: Option<super::TextWeight>,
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
            weight: None,
        }
    }

    /// 行内代码的字重，取 `TextBlock` 同一组字重档；块形态不生效。
    pub fn weight(mut self, weight: super::TextWeight) -> Self {
        self.weight = Some(weight);
        self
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

    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let text = self.text.get(ctx);
        let block = self.block;
        let syntax = self
            .syntax
            .as_ref()
            .filter(|_| block)
            .map(|syntax| syntax.get(ctx))
            .filter(|syntax| !syntax.is_empty());
        let copy = (block && self.copyable && !text.is_empty())
            .then(|| (self.copy_label.get(ctx), ctx.sdui("sdui-copied")));
        let (inline, code) = if block {
            // 复制键要经 sink 渲染才会带上说明浮层的样式与脚本，所以整块延迟到渲染时写出。
            let code = crate::Lazy::new(move |sink: &mut RenderSink<'_>| {
                let button = copy.as_ref().map(|(label, copied)| {
                    PreEscaped(sink.capture(|sink| {
                        CopyButton::make(text.as_str())
                            .label(label.as_str())
                            .copied_label(copied.as_str())
                            .render_with_context(ctx, sink)
                    }))
                });
                let (text, syntax) = (&text, syntax.as_deref());
                sink.render(view! {
                    <div class="kxed-code-block">
                        <pre class="kxed-code-pre" tabindex="0" data-language={syntax}>
                            <code>{text.as_str()}</code>
                        </pre>
                        @if let Some(button) = &button {
                            {button}
                        }
                    </div>
                });
            });
            (None, Some(code))
        } else {
            let weight = self.weight.map(super::TextWeight::token);
            (
                Some(view! { <code class="kxed-code" data-kxed-weight={weight}>{&text}</code> }),
                None,
            )
        };
        (inline, code, stylesheet(display_style()))
    }
}
