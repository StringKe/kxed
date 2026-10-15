//! 工具栏按钮与它到 Trix DOM 契约的映射。Trix 只认 `data-trix-attribute`（切换文本或块属性）
//! 与 `data-trix-action`（执行一次命令）两类按钮，分组与键位沿用 Trix 默认工具栏的约定。

/// 工具栏分组，写成 `data-trix-button-group`。分组只影响排版：
/// 相邻同组按钮共用一个圆角边框，history 组前面还会插入一段弹性留白。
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

/// 单个按钮渲染需要的全部取值。集中成一张表而不是五个并列的 `match`，
/// 是为了让新增按钮时属性、动作、键位、文案和分组不可能各写各的。
#[derive(Clone, Copy)]
pub(super) struct ToolSpec {
    pub attribute: Option<&'static str>,
    pub action: Option<&'static str>,
    pub key: Option<&'static str>,
    pub label: &'static str,
    pub symbol: &'static str,
    pub group: RichTextToolGroup,
}

impl ToolSpec {
    const fn new(label: &'static str, symbol: &'static str, group: RichTextToolGroup) -> Self {
        Self {
            attribute: None,
            action: None,
            key: None,
            label,
            symbol,
            group,
        }
    }

    const fn attribute(mut self, name: &'static str) -> Self {
        self.attribute = Some(name);
        self
    }

    const fn action(mut self, name: &'static str) -> Self {
        self.action = Some(name);
        self
    }

    const fn key(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }
}

/// 一个工具栏按钮。附件按钮不在其中：Trix 的 attachment 上传通道本 crate 没有接。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RichTextTool {
    Bold,
    Italic,
    Strike,
    Link,
    Heading,
    Quote,
    Code,
    BulletList,
    NumberList,
    Outdent,
    Indent,
    Undo,
    Redo,
}

impl RichTextTool {
    /// `RichText::make` 的默认工具栏。顺序即渲染顺序，分组按相邻同组合并。
    pub const DEFAULT: &[Self] = &[
        Self::Bold,
        Self::Italic,
        Self::Strike,
        Self::Link,
        Self::Heading,
        Self::Quote,
        Self::Code,
        Self::BulletList,
        Self::NumberList,
        Self::Outdent,
        Self::Indent,
        Self::Undo,
        Self::Redo,
    ];

    /// 按钮无障碍名称的目录 key，名称同时写进 `aria-label` 与 `title`。
    pub const fn label_key(self) -> &'static str {
        self.spec().label
    }

    /// 按钮上可见短文本的目录 key。工具栏不用图标字体，含义由 label 承担。
    pub const fn symbol_key(self) -> &'static str {
        self.spec().symbol
    }

    pub const fn group(self) -> RichTextToolGroup {
        self.spec().group
    }

    pub(super) const fn spec(self) -> ToolSpec {
        use RichTextToolGroup::{Block, History, Text};
        match self {
            Self::Bold => ToolSpec::new("sdui-richtext-bold", "sdui-richtext-bold-symbol", Text)
                .attribute("bold")
                .key("b"),
            Self::Italic => {
                ToolSpec::new("sdui-richtext-italic", "sdui-richtext-italic-symbol", Text)
                    .attribute("italic")
                    .key("i")
            }
            Self::Strike => {
                ToolSpec::new("sdui-richtext-strike", "sdui-richtext-strike-symbol", Text)
                    .attribute("strike")
            }
            // link 同时是属性与动作：按钮切换 href 属性，动作负责弹出 URL 对话框。
            Self::Link => ToolSpec::new("sdui-richtext-link", "sdui-richtext-link", Text)
                .attribute("href")
                .action("link")
                .key("k"),
            Self::Heading => ToolSpec::new(
                "sdui-richtext-heading",
                "sdui-richtext-heading-symbol",
                Block,
            )
            .attribute("heading1"),
            Self::Quote => ToolSpec::new("sdui-richtext-quote", "sdui-richtext-quote", Block)
                .attribute("quote"),
            Self::Code => {
                ToolSpec::new("sdui-richtext-code", "sdui-richtext-code", Block).attribute("code")
            }
            Self::BulletList => {
                ToolSpec::new("sdui-richtext-bullet", "sdui-richtext-bullet-symbol", Block)
                    .attribute("bullet")
            }
            Self::NumberList => {
                ToolSpec::new("sdui-richtext-number", "sdui-richtext-number-symbol", Block)
                    .attribute("number")
            }
            Self::Outdent => ToolSpec::new(
                "sdui-richtext-outdent",
                "sdui-richtext-outdent-symbol",
                Block,
            )
            .action("decreaseNestingLevel"),
            Self::Indent => {
                ToolSpec::new("sdui-richtext-indent", "sdui-richtext-indent-symbol", Block)
                    .action("increaseNestingLevel")
            }
            Self::Undo => ToolSpec::new("sdui-richtext-undo", "sdui-richtext-undo", History)
                .action("undo")
                .key("z"),
            Self::Redo => ToolSpec::new("sdui-richtext-redo", "sdui-richtext-redo", History)
                .action("redo")
                .key("shift+z"),
        }
    }
}
