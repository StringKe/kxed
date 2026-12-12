//! 富文本与编辑器工具栏图标（Lucide 24×24）。

use super::render;
use crate::PreEscaped;

const BOLD_BODY: &str =
    r#"<path d="M6 12h9a4 4 0 0 1 0 8H7a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h7a4 4 0 0 1 0 8"/>"#;
const ITALIC_BODY: &str = r#"<line x1="19" x2="10" y1="4" y2="4"/><line x1="14" x2="5" y1="20" y2="20"/><line x1="15" x2="9" y1="4" y2="20"/>"#;
const STRIKETHROUGH_BODY: &str = r#"<path d="M16 4H9a3 3 0 0 0-2.83 4"/><path d="M14 12a4 4 0 0 1 0 8H6"/><line x1="4" x2="20" y1="12" y2="12"/>"#;
const HEADING_BODY: &str = r#"<path d="M6 12h12"/><path d="M6 20V4"/><path d="M18 20V4"/>"#;
const QUOTE_BODY: &str = r#"<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/><path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>"#;
const CODE_BODY: &str =
    r#"<polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/>"#;
const LIST_ORDERED_BODY: &str = r#"<path d="M10 12h11"/><path d="M10 18h11"/><path d="M10 6h11"/><path d="M4 10h2"/><path d="M4 6h1v4"/><path d="M6 18H4c0-1 2-2 2-3s-1-1.5-2-1"/>"#;
const UNDO_BODY: &str =
    r#"<path d="M3 7v6h6"/><path d="M21 17a9 9 0 0 0-9-9 9 9 0 0 0-6 2.3L3 13"/>"#;
const REDO_BODY: &str =
    r#"<path d="M21 7v6h-6"/><path d="M3 17a9 9 0 0 1 9-9 9 9 0 0 1 6 2.3l3 2.7"/>"#;
const INDENT_INCREASE_BODY: &str =
    r#"<path d="M21 12H11"/><path d="M21 18H11"/><path d="M21 6H11"/><path d="m3 8 4 4-4 4"/>"#;
const INDENT_DECREASE_BODY: &str =
    r#"<path d="M21 12H11"/><path d="M21 18H11"/><path d="M21 6H11"/><path d="m7 8-4 4 4 4"/>"#;
const PAPERCLIP_BODY: &str = r#"<path d="m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551"/>"#;

pub fn bold() -> PreEscaped<String> {
    render(BOLD_BODY)
}
pub fn italic() -> PreEscaped<String> {
    render(ITALIC_BODY)
}
pub fn strikethrough() -> PreEscaped<String> {
    render(STRIKETHROUGH_BODY)
}
pub fn heading() -> PreEscaped<String> {
    render(HEADING_BODY)
}
pub fn quote() -> PreEscaped<String> {
    render(QUOTE_BODY)
}
pub fn code() -> PreEscaped<String> {
    render(CODE_BODY)
}
pub fn list_ordered() -> PreEscaped<String> {
    render(LIST_ORDERED_BODY)
}
pub fn undo() -> PreEscaped<String> {
    render(UNDO_BODY)
}
pub fn redo() -> PreEscaped<String> {
    render(REDO_BODY)
}
pub fn indent_increase() -> PreEscaped<String> {
    render(INDENT_INCREASE_BODY)
}
pub fn indent_decrease() -> PreEscaped<String> {
    render(INDENT_DECREASE_BODY)
}
pub fn paperclip() -> PreEscaped<String> {
    render(PAPERCLIP_BODY)
}

pub(super) fn lookup(name: &str) -> Option<&'static str> {
    Some(match name {
        "bold" => BOLD_BODY,
        "italic" => ITALIC_BODY,
        "strikethrough" | "strike" => STRIKETHROUGH_BODY,
        "heading" => HEADING_BODY,
        "quote" => QUOTE_BODY,
        "code" => CODE_BODY,
        "list-ordered" | "ordered-list" => LIST_ORDERED_BODY,
        "undo" => UNDO_BODY,
        "redo" => REDO_BODY,
        "indent-increase" | "indent" => INDENT_INCREASE_BODY,
        "indent-decrease" | "outdent" => INDENT_DECREASE_BODY,
        "paperclip" | "attachment" => PAPERCLIP_BODY,
        _ => return None,
    })
}
