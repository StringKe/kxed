//! 工具栏按钮的呈现：文案、图标、分组与是否为切换键。工具放开哪些节点与标记由 `crate::sdui::rich_text` 决定。

use super::RichTextTool;
use crate::sdui::{icons, PreEscaped};

/// 工具栏分组，写成 `data-kxed-richtext-group`。分组只影响排版：相邻同组按钮共用一个圆角边框，history 组前面还会插入一段弹性留白。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RichTextToolGroup {
    Text,
    Block,
    History,
}

impl RichTextToolGroup {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Text => "text-tools",
            Self::Block => "block-tools",
            Self::History => "history-tools",
        }
    }
}

/// 单个按钮渲染需要的全部取值，集中成一张表，新增按钮时文案、图标与分组不会各写各的。
#[derive(Clone, Copy)]
pub(super) struct ToolSpec {
    pub label: &'static str,
    pub icon: fn() -> PreEscaped<String>,
    pub group: RichTextToolGroup,
    /// 切换键带 `aria-pressed`，其余按钮执行一次命令。
    pub toggle: bool,
}

impl ToolSpec {
    const fn command(
        label: &'static str,
        icon: fn() -> PreEscaped<String>,
        group: RichTextToolGroup,
    ) -> Self {
        Self {
            label,
            icon,
            group,
            toggle: false,
        }
    }

    const fn toggle(
        label: &'static str,
        icon: fn() -> PreEscaped<String>,
        group: RichTextToolGroup,
    ) -> Self {
        Self {
            toggle: true,
            ..Self::command(label, icon, group)
        }
    }
}

impl RichTextTool {
    /// 按钮无障碍名称的目录 key，名称同时写进 `aria-label` 与 Tooltip。
    pub const fn label_key(self) -> &'static str {
        self.spec().label
    }

    pub const fn group(self) -> RichTextToolGroup {
        self.spec().group
    }

    pub(super) const fn spec(self) -> ToolSpec {
        use RichTextToolGroup::{Block, History, Text};
        match self {
            Self::Bold => ToolSpec::toggle("sdui-richtext-bold", icons::bold, Text),
            Self::Italic => ToolSpec::toggle("sdui-richtext-italic", icons::italic, Text),
            Self::Strike => ToolSpec::toggle("sdui-richtext-strike", icons::strikethrough, Text),
            Self::Link => ToolSpec::toggle("sdui-richtext-link", icons::link, Text),
            Self::Heading2 => ToolSpec::toggle("sdui-richtext-heading2", icons::heading_2, Block),
            Self::Heading3 => ToolSpec::toggle("sdui-richtext-heading3", icons::heading_3, Block),
            Self::Quote => ToolSpec::toggle("sdui-richtext-quote", icons::quote, Block),
            Self::Code => ToolSpec::toggle("sdui-richtext-code", icons::code, Block),
            Self::BulletList => ToolSpec::toggle("sdui-richtext-bullet", icons::list, Block),
            Self::NumberList => {
                ToolSpec::toggle("sdui-richtext-number", icons::list_ordered, Block)
            }
            Self::Outdent => {
                ToolSpec::command("sdui-richtext-outdent", icons::indent_decrease, Block)
            }
            Self::Indent => {
                ToolSpec::command("sdui-richtext-indent", icons::indent_increase, Block)
            }
            Self::Image => ToolSpec::command("sdui-richtext-image", icons::image, Block),
            Self::Undo => ToolSpec::command("sdui-richtext-undo", icons::undo, History),
            Self::Redo => ToolSpec::command("sdui-richtext-redo", icons::redo, History),
        }
    }
}
