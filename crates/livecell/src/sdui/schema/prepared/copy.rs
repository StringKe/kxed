//! 字段复制键：带输入外壳时画成右侧 section 里的图标键，其余外壳跟在控件后面。

use super::PreparedField;
use crate::sdui::actions::CopyButton;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Lazy, RenderSink};

impl PreparedField<'_> {
    /// 字段开了 `copyable()` 且有值时返回要复制的文本。
    pub(super) fn copy_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        let text = self.field.state.clone().unwrap_or_default();
        (self.field.copyable.get(ctx) && !text.is_empty()).then_some(text)
    }

    pub(super) fn render_copy_section(
        &self,
        text: &str,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let class = format!("{} kxed-affix-action", ElementKind::AFFIX.default_classes());
        let button = Lazy::new(|s: &mut RenderSink<'_>| self.render_copy_button(text, ctx, s));
        sink.render(crate::view! { <span class=class>{button}</span> });
    }

    pub(super) fn render_copy_button(
        &self,
        text: &str,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let label = self.field.copy_label.get(ctx);
        let aria_label = match self.label_text(ctx) {
            Some((field, _)) => CopyButton::named(ctx, &label, &field),
            None => label.clone(),
        };
        CopyButton {
            text,
            label: &label,
            aria_label: &aria_label,
            copied: &ctx.sdui("sdui-copied"),
            size: None,
            tooltip: true,
        }
        .render(ctx, sink);
    }
}
