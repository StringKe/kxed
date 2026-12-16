//! 复制键的唯一渲染入口：subtle gray 的 ActionIcon 加悬停说明。
//! 两枚图标同时写出，客户端复制成功后给按钮写 `data-kxed-copied`，由 CSS 换图标与颜色，说明文字换成 `copied`。

use super::Button;
use crate::sdui::{icons, ActionIcon, ClosureCtx, Color, PreEscaped, RenderSink, Size};

/// 点一下把 `text` 写进剪贴板的图标键，可直接 `ctx.render(CopyButton::make("..."))`。
pub struct CopyButton {
    text: String,
    label: Option<String>,
    aria_label: Option<String>,
    copied: Option<String>,
    size: Option<Size>,
    tooltip: bool,
}

impl CopyButton {
    /// `text` 是写进剪贴板的原文。
    pub fn make(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            label: None,
            aria_label: None,
            copied: None,
            size: None,
            tooltip: true,
        }
    }

    /// 悬停说明，同时是可访问名；默认取 i18n `sdui-copy`。
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// 没有所在位置的档位可继承时显式指定；默认取 ActionIcon 默认档。
    pub fn size(mut self, size: Size) -> Self {
        self.size = Some(size);
        self
    }

    /// 可访问名；需要带上被复制对象时与悬停说明不同。
    pub(crate) fn aria_label(mut self, aria_label: impl Into<String>) -> Self {
        self.aria_label = Some(aria_label.into());
        self
    }

    /// 复制成功后的悬停说明；默认取 i18n `sdui-copied`。
    pub(crate) fn copied(mut self, copied: impl Into<String>) -> Self {
        self.copied = Some(copied.into());
        self
    }

    /// 关掉时悬停说明改写进 `title`，不挂 Tooltip 部件：JsonView 每个节点一枚复制键，逐个挂面板会让 DOM 过重。
    pub(crate) fn tooltip(mut self, tooltip: bool) -> Self {
        self.tooltip = tooltip;
        self
    }

    /// 默认文案「Copy」在同页会重名，可访问名补上复制的对象；作者自定的 `copy_label` 原样用。
    pub(crate) fn named(ctx: &ClosureCtx<'_>, label: &str, target: &str) -> String {
        if label == ctx.sdui("sdui-copy") && !target.is_empty() {
            format!("{label}: {target}")
        } else {
            label.to_owned()
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_ui_extras(sink);
        let label = self
            .label
            .clone()
            .unwrap_or_else(|| ctx.sdui("sdui-copy").to_string());
        let aria_label = self.aria_label.clone().unwrap_or_else(|| label.clone());
        let copied = self
            .copied
            .clone()
            .unwrap_or_else(|| ctx.sdui("sdui-copied").to_string());
        let icon = PreEscaped(format!("{}{}", icons::copy().0, icons::check().0));
        let mut button: Button = ActionIcon::make(aria_label, icon)
            .subtle()
            .color(Color::Gray)
            .extra_attribute("data-livecell-copy", self.text.clone())
            .extra_attribute("data-kxed-copy-button", String::new())
            .extra_attribute("data-kxed-copy-done", copied);
        button = if self.tooltip {
            button.tooltip(label)
        } else {
            button.extra_attribute("title", label)
        };
        if let Some(size) = self.size {
            button = button.size(size);
        }
        button.render_with_context(ctx, sink);
    }
}
