//! 富文本与编辑器工具栏图标（Lucide 24×24）。

pub(super) const BOLD_BODY: &str =
    r#"<path d="M6 12h9a4 4 0 0 1 0 8H7a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h7a4 4 0 0 1 0 8"/>"#;
pub(super) const ITALIC_BODY: &str = r#"<line x1="19" x2="10" y1="4" y2="4"/><line x1="14" x2="5" y1="20" y2="20"/><line x1="15" x2="9" y1="4" y2="20"/>"#;
pub(super) const STRIKETHROUGH_BODY: &str = r#"<path d="M16 4H9a3 3 0 0 0-2.83 4"/><path d="M14 12a4 4 0 0 1 0 8H6"/><line x1="4" x2="20" y1="12" y2="12"/>"#;
pub(super) const UNDERLINE_BODY: &str =
    r#"<path d="M6 4v6a6 6 0 0 0 12 0V4"/><line x1="4" x2="20" y1="20" y2="20"/>"#;
pub(super) const BASELINE_BODY: &str =
    r#"<path d="M4 20h16"/><path d="m6 16 6-12 6 12"/><path d="M8 12h8"/>"#;
pub(super) const HIGHLIGHTER_BODY: &str = r#"<path d="m9 11-6 6v3h9l3-3"/><path d="m22 12-4.6 4.6a2 2 0 0 1-2.8 0l-5.2-5.2a2 2 0 0 1 0-2.8L14 4"/>"#;
pub(super) const A_LARGE_SMALL_BODY: &str = r#"<path d="m15 16 2.536-7.328a1.02 1.02 1 0 1 1.928 0L22 16"/><path d="M15.697 14h5.606"/><path d="m2 16 4.039-9.69a.5.5 0 0 1 .923 0L11 16"/><path d="M3.304 13h6.392"/>"#;
pub(super) const LIST_CHEVRONS_UP_DOWN_BODY: &str = r#"<path d="M3 5h8"/><path d="M3 12h8"/><path d="M3 19h8"/><path d="m15 8 3-3 3 3"/><path d="m15 16 3 3 3-3"/>"#;
pub(super) const REMOVE_FORMATTING_BODY: &str = r#"<path d="M4 7V4h16v3"/><path d="M5 20h6"/><path d="M13 4 8 20"/><path d="m15 15 5 5"/><path d="m20 15-5 5"/>"#;
pub(super) const ALIGN_LEFT_BODY: &str =
    r#"<path d="M15 12H3"/><path d="M17 18H3"/><path d="M21 6H3"/>"#;
pub(super) const ALIGN_CENTER_BODY: &str =
    r#"<path d="M17 12H7"/><path d="M19 18H5"/><path d="M21 6H3"/>"#;
pub(super) const ALIGN_RIGHT_BODY: &str =
    r#"<path d="M21 12H9"/><path d="M21 18H7"/><path d="M21 6H3"/>"#;
pub(super) const ALIGN_JUSTIFY_BODY: &str =
    r#"<path d="M3 12h18"/><path d="M3 18h18"/><path d="M3 6h18"/>"#;
pub(super) const HEADING_BODY: &str =
    r#"<path d="M6 12h12"/><path d="M6 20V4"/><path d="M18 20V4"/>"#;
pub(super) const HEADING_2_BODY: &str = r#"<path d="M4 12h8"/><path d="M4 18V6"/><path d="M12 18V6"/><path d="M21 18h-4c0-4 4-3 4-6 0-1.5-2-2.5-4-1"/>"#;
pub(super) const HEADING_3_BODY: &str = r#"<path d="M4 12h8"/><path d="M4 18V6"/><path d="M12 18V6"/><path d="M17.5 10.5c1.7-1 3.5 0 3.5 1.5a2 2 0 0 1-2 2"/><path d="M17 17.5c2 1.5 4 .3 4-1.5a2 2 0 0 0-2-2"/>"#;
pub(super) const QUOTE_BODY: &str = r#"<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/><path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>"#;
pub(super) const CODE_BODY: &str =
    r#"<polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/>"#;
pub(super) const LIST_ORDERED_BODY: &str = r#"<path d="M10 12h11"/><path d="M10 18h11"/><path d="M10 6h11"/><path d="M4 10h2"/><path d="M4 6h1v4"/><path d="M6 18H4c0-1 2-2 2-3s-1-1.5-2-1"/>"#;
pub(super) const UNDO_BODY: &str =
    r#"<path d="M3 7v6h6"/><path d="M21 17a9 9 0 0 0-9-9 9 9 0 0 0-6 2.3L3 13"/>"#;
pub(super) const REDO_BODY: &str =
    r#"<path d="M21 7v6h-6"/><path d="M3 17a9 9 0 0 1 9-9 9 9 0 0 1 6 2.3l3 2.7"/>"#;
pub(super) const INDENT_INCREASE_BODY: &str =
    r#"<path d="M21 12H11"/><path d="M21 18H11"/><path d="M21 6H11"/><path d="m3 8 4 4-4 4"/>"#;
pub(super) const INDENT_DECREASE_BODY: &str =
    r#"<path d="M21 12H11"/><path d="M21 18H11"/><path d="M21 6H11"/><path d="m7 8-4 4 4 4"/>"#;
pub(super) const PAPERCLIP_BODY: &str = r#"<path d="m16 6-8.414 8.586a2 2 0 0 0 2.829 2.829l8.414-8.586a4 4 0 1 0-5.657-5.657l-8.379 8.551a6 6 0 1 0 8.485 8.485l8.379-8.551"/>"#;
