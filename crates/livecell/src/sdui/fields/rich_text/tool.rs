//! 工具栏控件的呈现：文案、图标、分组与控件形态。工具放开哪些节点、标记与属性由 `crate::sdui::rich_text` 决定。

use super::RichTextTool;
use crate::sdui::rich_text::{COLORS, LINE_HEIGHTS, SIZES};
use crate::sdui::{icons, PreEscaped};

/// 工具栏分组，写成 `data-kxed-richtext-group`。分组只影响排版：相邻同组控件共用一个圆角边框，history 组前面还会插入一段弹性留白。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RichTextToolGroup {
    Heading,
    Text,
    Color,
    Size,
    Clear,
    Align,
    List,
    Quote,
    Link,
    Image,
    Table,
    History,
}

impl RichTextToolGroup {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Heading => "heading-tools",
            Self::Text => "text-tools",
            Self::Color => "color-tools",
            Self::Size => "size-tools",
            Self::Clear => "clear-tools",
            Self::Align => "align-tools",
            Self::List => "list-tools",
            Self::Quote => "quote-tools",
            Self::Link => "link-tools",
            Self::Image => "image-tools",
            Self::Table => "table-tools",
            Self::History => "history-tools",
        }
    }
}

/// 控件形态。
#[derive(Clone, Copy)]
pub(super) enum Control {
    /// 切换键，带 `aria-pressed`。
    Toggle(Icon),
    /// 执行一次命令。
    Command(Icon),
    /// 标题级别，合进同一个「正文与标题」下拉，触发键显示文字。
    Heading,
    /// 从一组档位里选一个的下拉。
    Presets(Icon, &'static [&'static str]),
}

type Icon = fn() -> PreEscaped<String>;

/// 单个控件渲染需要的全部取值，集中成一张表，新增工具时文案、图标与分组不会各写各的。
#[derive(Clone, Copy)]
pub(super) struct ToolSpec {
    pub label: &'static str,
    pub group: RichTextToolGroup,
    pub control: Control,
}

const fn spec(label: &'static str, group: RichTextToolGroup, control: Control) -> ToolSpec {
    ToolSpec {
        label,
        group,
        control,
    }
}

impl RichTextTool {
    /// 工具名称的目录 key；按钮的名称同时写进 `aria-label` 与 Tooltip。
    pub const fn label_key(self) -> &'static str {
        self.spec().label
    }

    pub const fn group(self) -> RichTextToolGroup {
        self.spec().group
    }

    #[rustfmt::skip]
    pub(super) const fn spec(self) -> ToolSpec {
        use Control::{Command, Presets, Toggle};
        use RichTextToolGroup as Group;
        match self {
            Self::Heading2 => spec("sdui-richtext-heading2", Group::Heading, Control::Heading),
            Self::Heading3 => spec("sdui-richtext-heading3", Group::Heading, Control::Heading),
            Self::Bold => spec("sdui-richtext-bold", Group::Text, Toggle(icons::bold)),
            Self::Italic => spec("sdui-richtext-italic", Group::Text, Toggle(icons::italic)),
            Self::Underline => spec("sdui-richtext-underline", Group::Text, Toggle(icons::underline)),
            Self::Strike => spec("sdui-richtext-strike", Group::Text, Toggle(icons::strikethrough)),
            Self::TextColor => spec("sdui-richtext-text-color", Group::Color, Presets(icons::baseline, COLORS)),
            Self::Highlight => spec("sdui-richtext-highlight", Group::Color, Presets(icons::highlighter, COLORS)),
            Self::FontSize => spec("sdui-richtext-font-size", Group::Size, Presets(icons::a_large_small, SIZES)),
            Self::LineHeight => spec("sdui-richtext-line-height", Group::Size, Presets(icons::list_chevrons_up_down, LINE_HEIGHTS)),
            Self::ClearFormat => spec("sdui-richtext-clear-format", Group::Clear, Command(icons::remove_formatting)),
            Self::AlignLeft => spec("sdui-richtext-align-left", Group::Align, Toggle(icons::align_left)),
            Self::AlignCenter => spec("sdui-richtext-align-center", Group::Align, Toggle(icons::align_center)),
            Self::AlignRight => spec("sdui-richtext-align-right", Group::Align, Toggle(icons::align_right)),
            Self::AlignJustify => spec("sdui-richtext-align-justify", Group::Align, Toggle(icons::align_justify)),
            Self::BulletList => spec("sdui-richtext-bullet", Group::List, Toggle(icons::list)),
            Self::NumberList => spec("sdui-richtext-number", Group::List, Toggle(icons::list_ordered)),
            Self::Outdent => spec("sdui-richtext-outdent", Group::List, Command(icons::indent_decrease)),
            Self::Indent => spec("sdui-richtext-indent", Group::List, Command(icons::indent_increase)),
            Self::Quote => spec("sdui-richtext-quote", Group::Quote, Toggle(icons::quote)),
            Self::Code => spec("sdui-richtext-code", Group::Quote, Toggle(icons::code)),
            Self::Link => spec("sdui-richtext-link", Group::Link, Toggle(icons::link)),
            Self::Image => spec("sdui-richtext-image", Group::Image, Command(icons::image)),
            Self::Table => spec("sdui-richtext-table", Group::Table, Command(icons::table)),
            Self::Undo => spec("sdui-richtext-undo", Group::History, Command(icons::undo)),
            Self::Redo => spec("sdui-richtext-redo", Group::History, Command(icons::redo)),
        }
    }
}
