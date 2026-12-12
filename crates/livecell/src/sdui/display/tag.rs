//! Tag：独立展示型标签。纯展示时只是一枚语义色标签；可关闭时移除键通过 `data-livecell-click` 回传一次动作，wire 约定与 `Action`、`Button` 共用同一套。

use super::display_style;
use crate::sdui::schema::{
    Closure, ClosureCtx, Color, ElementKind, IntoClosure, SchemaComponent, Size,
};
use crate::sdui::{push_style, view, Lazy, RenderSink, RenderSsr, RenderSsrExt};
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
        let classes = ElementKind::TAG_CLOSE.default_classes();
        let label = self.close_label.get(ctx);
        let arguments = self.close_arguments.get(ctx);
        let params = (!arguments.is_empty()).then(|| {
            serde_json::to_string(&arguments).expect("tag close arguments serialize")
        });
        view! {
            <button
                type="button"
                class={classes}
                aria-label={&label}
                data-livecell-click={action}
                data-livecell-params={params.as_deref()}
            >
                {crate::sdui::close_icon()}
            </button>
        }
        .render_to(sink);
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
        let class = format!("{} {}", ElementKind::TAG.default_classes(), color.class());
        let size = self.size.get(ctx).data_value();
        let content = self.content.get(ctx);
        let action = self.close_action.as_ref().map(|a| a.get(ctx));
        view! {
            <span class={&class} data-kxed-size={size}>
                {&content}
                @if let Some(action) = &action {
                    {Lazy::new(|s| self.close_button(action, ctx, s))}
                }
            </span>
        }
        .render_to(sink);
        push_style(sink, display_style());
    }
}
