//! Tag：独立展示型标签。纯展示时只是一枚语义色标签；可关闭时移除键通过 `data-livecell-click` 回传一次动作，wire 约定与 `Action`、`Button` 共用同一套。

use super::display_style;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IntoClosure, Size};
use crate::sdui::{AttrBag, AttrBagExt, RenderSsr, stylesheet, view};
use serde_json::Value;

pub struct Tag {
    content: Closure<String>,
    color: Closure<Color>,
    size: Closure<Size>,
    close_action: Option<Closure<String>>,
    close_arguments: Closure<Vec<Value>>,
    close_label: Option<Closure<String>>,
}

impl Tag {
    pub fn make(content: impl IntoClosure<String>) -> Self {
        Self {
            content: content.into_closure(),
            color: Closure::value(Color::Gray),
            size: Closure::value(Size::Sm),
            close_action: None,
            close_arguments: Closure::value(Vec::new()),
            close_label: None,
        }
    }

    closure_builders! {
        color(color: Color);
        size(size: Size);
        /// 关闭按钮回传的动作名。不设置时不渲染关闭按钮，Tag 保持纯展示。
        close_action(action: String) => Some;
    }

    pub fn close_arguments(mut self, arguments: impl IntoIterator<Item = Value>) -> Self {
        self.close_arguments = Closure::value(arguments.into_iter().collect());
        self
    }

    pub fn close_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.close_label = Some(label.into_closure());
        self
    }

    /// 移除键几何照 Mantine Pill，但保持可 Tab 聚焦：独立 Tag 不在输入框里，没有 Backspace 这类键盘替代操作。
    fn close_button(&self, action: &str, content: &str, ctx: &ClosureCtx<'_>) -> impl RenderSsr {
        let mut extra = AttrBag::new()
            .class(ElementKind::TAG_CLOSE.default_classes())
            .data("livecell-click", action);
        let arguments = self.close_arguments.get(ctx);
        if !arguments.is_empty() {
            let params = serde_json::to_string(&arguments).expect("tag close arguments serialize");
            extra = extra.data("livecell-params", params);
        }
        let aria_label = match &self.close_label {
            Some(label) => label.get(ctx),
            None => {
                let base = ctx.sdui("sdui-remove-tag");
                if content.is_empty() {
                    base
                } else {
                    format!("{base}: {content}")
                }
            }
        };
        crate::sdui::close_button(
            aria_label,
            Size::Md,
            crate::sdui::CloseVariant::Transparent,
            extra,
        )
    }
    pub(super) fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let color = self.color.get(ctx);
        let class = format!("{} {}", ElementKind::TAG.default_classes(), color.class());
        let size = self.size.get(ctx).data_value();
        let content = self.content.get(ctx);
        let action = self.close_action.as_ref().map(|a| a.get(ctx));
        let body = view! {
            <span class={&class} data-kxed-size={size}>
                {&content}
                @if let Some(action) = &action {
                    {self.close_button(action, &content, ctx)}
                }
            </span>
        };
        (body, stylesheet(display_style()))
    }
}
