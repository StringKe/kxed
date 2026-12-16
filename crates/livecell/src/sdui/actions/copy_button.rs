//! 复制键的唯一渲染入口：subtle gray 的 ActionIcon 加悬停说明。
//! 两枚图标同时写出，客户端复制成功后给按钮写 `data-kxed-copied`，由 CSS 换图标与颜色，说明文字换成 `copied`。

use super::Button;
use crate::sdui::{icons, ActionIcon, ClosureCtx, Color, PreEscaped, RenderSink, Size};

pub(crate) struct CopyButton<'a> {
    /// 写进剪贴板的原文。
    pub text: &'a str,
    /// 未复制时的悬停说明。
    pub label: &'a str,
    /// 可访问名；需要带上被复制对象时与 `label` 不同。
    pub aria_label: &'a str,
    /// 复制成功后的悬停说明。
    pub copied: &'a str,
    /// 没有所在位置的档位可继承时显式指定；`None` 取 ActionIcon 默认档。
    pub size: Option<Size>,
    /// 关掉时悬停说明改写进 `title`，不挂 Tooltip 部件：JsonView 每个节点一枚复制键，逐个挂面板会让 DOM 过重。
    pub tooltip: bool,
}

impl CopyButton<'_> {
    /// 默认文案「Copy」在同页会重名，可访问名补上复制的对象；作者自定的 `copy_label` 原样用。
    pub(crate) fn named(ctx: &ClosureCtx<'_>, label: &str, target: &str) -> String {
        if label == ctx.sdui("sdui-copy") && !target.is_empty() {
            format!("{label}: {target}")
        } else {
            label.to_owned()
        }
    }

    pub(crate) fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_ui_extras(sink);
        let icon = PreEscaped(format!("{}{}", icons::copy().0, icons::check().0));
        let mut button: Button = ActionIcon::make(self.aria_label.to_owned(), icon)
            .subtle()
            .color(Color::Gray)
            .extra_attribute("data-livecell-copy", self.text.to_owned())
            .extra_attribute("data-kxed-copy-button", String::new())
            .extra_attribute("data-kxed-copy-done", self.copied.to_owned());
        button = if self.tooltip {
            button.tooltip(self.label.to_owned())
        } else {
            button.extra_attribute("title", self.label.to_owned())
        };
        if let Some(size) = self.size {
            button = button.size(size);
        }
        button.render_with_context(ctx, sink);
    }
}
