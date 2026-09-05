//! 编辑器域槽位：富文本、代码与 Markdown。三者的输入控件都是 `input_control`，
//! 工具栏、高亮层与预览区是它的兄弟节点。

use super::kind::ElementKind;

/// 富文本槽位：Trix 的 `<trix-editor>` 是 textarea 等价的输入控件，工具栏与编辑区是它的两个兄弟节点，
/// 外观全部由仓库自写样式提供，不加载 Trix 默认样式表。
impl ElementKind {
    pub const RICH_TEXT: Self = Self::input_control("kxed-rich-text");
    pub const RICH_TEXT_TOOLBAR: Self = Self::new("kxed-rich-text-toolbar");
    pub const RICH_TEXT_BUTTON: Self = Self::new("kxed-rich-text-button");
    pub const RICH_TEXT_EDITOR: Self = Self::new("kxed-rich-text-editor");
}

/// 代码编辑器槽位：textarea 是真实输入控件，高亮层与行号槽在 wrap 内与它逐像素对齐，
/// 三者字体、字号、行高和 padding 必须同源，否则光标与高亮错位。
impl ElementKind {
    pub const CODE_EDITOR: Self = Self::input_control("kxed-code-editor");
    pub const CODE_EDITOR_WRAP: Self = Self::new("kxed-code-editor-wrap");
    pub const CODE_EDITOR_HIGHLIGHT: Self = Self::new("kxed-code-editor-highlight");
    pub const CODE_EDITOR_GUTTER: Self = Self::new("kxed-code-editor-gutter");
}

/// Markdown 槽位：editor 是源文本输入控件，preview 是服务端渲染结果的容器，
/// body 单独成槽以便只读展示复用同一套排版而不带编辑器 chrome。
impl ElementKind {
    pub const MARKDOWN_EDITOR: Self = Self::input_control("kxed-markdown-editor");
    pub const MARKDOWN_WRAP: Self = Self::new("kxed-markdown-wrap");
    pub const MARKDOWN_TOOLBAR: Self = Self::new("kxed-markdown-toolbar");
    pub const MARKDOWN_PREVIEW: Self = Self::new("kxed-markdown-preview");
    pub const MARKDOWN_BODY: Self = Self::new("kxed-markdown-body");
}
