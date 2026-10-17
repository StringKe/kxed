//! Tag：独立展示型标签，对标 Ant Design Tag。纯展示时只是一枚语义色药丸；可关闭时关闭按钮
//! 通过 `data-livecell-click` 回传一次动作，wire 约定与 `Action`、`Button` 共用同一套。

use super::display_style;
use crate::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent, Size};
use crate::{Html, HtmlButton, HtmlSpan, ToHtml};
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
            close_label: crate::i18n::msg("sdui-remove-tag"),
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
    pub fn closable(mut self, action: impl IntoClosure<String>) -> Self {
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

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    fn close_button(&self, action: &str, context: &ClosureCtx<'_>) -> Html {
        let mut button = HtmlButton::new()
            .r#type("button")
            .class("kxed-tag-close")
            .aria("label", self.close_label.get(context))
            .data("livecell-click", action);
        let arguments = self.close_arguments.get(context);
        if !arguments.is_empty() {
            button = button.data(
                "livecell-params",
                serde_json::to_string(&arguments).expect("tag close arguments serialize"),
            );
        }
        button.child(Html::text("\u{d7}")).to_html()
    }
}

impl SchemaComponent for Tag {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let color = self.color.get(context);
        let mut tag = HtmlSpan::new()
            .class(ElementKind::TAG.default_classes())
            .class(color.class());
        if let Some(size) = self.size.get(context).data_value() {
            tag = tag.data("kxed-size", size);
        }
        tag = tag.child(Html::text(&self.content.get(context)));
        if let Some(action) = &self.close_action {
            tag = tag.child(self.close_button(&action.get(context), context));
        }
        tag.to_html().style(display_style())
    }
}
