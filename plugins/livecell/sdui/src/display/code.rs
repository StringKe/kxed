//! Code：行内代码与代码块，对标 Ant `Typography.Text code` 与 Mantine Code。块形态可选复制
//! 按钮，复用 `CodeEntry`/表格列复制按钮同款的纯客户端脚本，不实现语法高亮。

use super::display_style;
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::{Html, HtmlButton, HtmlCode, HtmlDiv, HtmlPre, ToHtml};

/// 复制按钮读自己的 `data-copy`，与 `CodeEntry`/表格列复制按钮共用同一段脚本。
const COPY_SCRIPT: &str = "navigator.clipboard?.writeText($el.dataset.copy)";

pub struct Code {
    text: Closure<String>,
    block: bool,
    language: Option<Closure<String>>,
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
            language: None,
            copyable: false,
            copy_label: Closure::value("Copy".to_string()),
        }
    }

    /// 语言标记写成 `data-language`，只在块形态生效，schema 层不自带高亮。
    pub fn language(mut self, language: impl IntoClosure<String>) -> Self {
        self.language = Some(language.into_closure());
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

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    fn copy_button(&self, text: &str, context: &ClosureCtx<'_>) -> Html {
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::COPY_BUTTON.default_classes())
            .attr("x-data", "{}")
            .attr("x-on:click", COPY_SCRIPT)
            .data("copy", text)
            .child(Html::text(&self.copy_label.get(context)))
            .to_html()
    }
}

impl SchemaComponent for Code {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let text = self.text.get(context);
        if !self.block {
            return HtmlCode::new()
                .class("kxed-code")
                .child(Html::text(&text))
                .to_html()
                .style(display_style());
        }
        let mut pre = HtmlPre::new().class("kxed-code-pre");
        if let Some(language) = &self.language {
            let language = language.get(context);
            if !language.is_empty() {
                pre = pre.data("language", language);
            }
        }
        let body = pre.child(HtmlCode::new().child(Html::text(&text)).to_html());
        let mut wrapper = HtmlDiv::new()
            .class("kxed-code-block")
            .child(body.to_html());
        if self.copyable && !text.is_empty() {
            wrapper = wrapper.child(self.copy_button(&text, context));
        }
        wrapper.to_html().style(display_style())
    }
}
