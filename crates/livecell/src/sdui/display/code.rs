//! Code：行内代码与代码块。块形态可选复制按钮，与 `CodeEntry`/表格列复制按钮同样用 runtime 的 `data-livecell-copy`，不实现语法高亮。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{stylesheet, view, RenderSsr};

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

    pub(super) fn view(&self, ctx: &ClosureCtx<'_>) -> impl RenderSsr {
        let text = self.text.get(ctx);
        let block = self.block;
        let syntax = self
            .syntax
            .as_ref()
            .filter(|_| block)
            .map(|syntax| syntax.get(ctx))
            .filter(|syntax| !syntax.is_empty());
        let copy = (block && self.copyable && !text.is_empty()).then(|| self.copy_label.get(ctx));
        let script = copy
            .as_ref()
            .map(|_| crate::Lazy::new(crate::sdui::bundles::push_ui_extras));
        let classes = ElementKind::COPY_BUTTON.default_classes();
        let (inline, code) = if block {
            let code = view! {
                <div class="kxed-code-block">
                    <pre class="kxed-code-pre" data-language={syntax.as_deref()}>
                        <code>{text.as_str()}</code>
                    </pre>
                    @if let Some(label) = &copy {
                        <button type="button" class={classes} data-livecell-copy={text.as_str()}>{label}</button>
                    }
                </div>
            };
            (None, Some(code))
        } else {
            (Some(view! { <code class="kxed-code">{&text}</code> }), None)
        };
        (inline, code, script, stylesheet(display_style()))
    }
}
