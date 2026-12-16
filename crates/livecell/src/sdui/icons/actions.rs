//! 通用操作与表单图标（Lucide 24×24）。

use super::{render, render_filled, render_with_class};
use crate::PreEscaped;

pub(crate) const EYE_BODY: &str = r#"<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>"#;
pub(crate) const EYE_OFF_BODY: &str = r#"<path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/>"#;
const SEARCH_BODY: &str = r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#;
const PLUS_BODY: &str = r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#;
const MINUS_BODY: &str = r#"<path d="M5 12h14"/>"#;
const X_BODY: &str = r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#;
const STAR_BODY: &str = r#"<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.123 2.123 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.123 2.123 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.122 2.122 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.122 2.122 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.122 2.122 0 0 0 1.597-1.16z"/>"#;
const CHECK_BODY: &str = r#"<path d="M20 6 9 17l-5-5"/>"#;
const COPY_BODY: &str = r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#;
const CHECK_CIRCLE_BODY: &str = r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#;
const X_CIRCLE_BODY: &str =
    r#"<circle cx="12" cy="12" r="10"/><path d="m15 9-6 6"/><path d="m9 9 6 6"/>"#;
const ALERT_TRIANGLE_BODY: &str = r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#;
const INFO_BODY: &str =
    r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#;
const HELP_CIRCLE_BODY: &str = r#"<circle cx="12" cy="12" r="10"/><path d="M9.09 9a3 3 0 0 1 5.83 1c0 2-3 3-3 3"/><path d="M12 17h.01"/>"#;
const IMAGE_BODY: &str = r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#;
const EDIT_BODY: &str = r#"<path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/>"#;
const TRASH_BODY: &str = r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/>"#;
const DOWNLOAD_BODY: &str = r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/>"#;
const UPLOAD_BODY: &str = r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" x2="12" y1="3" y2="15"/>"#;
const REFRESH_BODY: &str = r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#;
const FILTER_BODY: &str = r#"<polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3"/>"#;
const SLIDERS_BODY: &str = r#"<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>"#;
const SETTINGS_BODY: &str = r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#;
const MORE_HORIZONTAL_BODY: &str = r#"<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>"#;
const MORE_VERTICAL_BODY: &str = r#"<circle cx="12" cy="12" r="1"/><circle cx="12" cy="5" r="1"/><circle cx="12" cy="19" r="1"/>"#;
const EXTERNAL_LINK_BODY: &str = r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#;
const LINK_BODY: &str = r#"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"#;
const LOCK_BODY: &str = r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#;
const UNLOCK_BODY: &str = r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/>"#;
const KEY_BODY: &str = r#"<path d="m15.5 7.5 2.3 2.3a1 1 0 0 0 1.4 0l2.1-2.1a1 1 0 0 0 0-1.4L19 4"/><path d="m21 2-9.6 9.6"/><circle cx="7.5" cy="15.5" r="5.5"/>"#;
const PIN_BODY: &str = r#"<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>"#;
const PIN_OFF_BODY: &str = r#"<path d="M12 17v5"/><path d="M15 9.34V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H7.89"/><path d="m2 2 20 20"/><path d="M9 9v1.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h11"/>"#;

pub fn eye() -> PreEscaped<String> {
    render(EYE_BODY)
}
pub fn eye_off() -> PreEscaped<String> {
    render(EYE_OFF_BODY)
}
pub(crate) fn eye_with_class(class: &str) -> PreEscaped<String> {
    render_with_class(EYE_BODY, class)
}
pub(crate) fn eye_off_with_class(class: &str) -> PreEscaped<String> {
    render_with_class(EYE_OFF_BODY, class)
}
pub fn search() -> PreEscaped<String> {
    render(SEARCH_BODY)
}
pub fn plus() -> PreEscaped<String> {
    render(PLUS_BODY)
}
pub fn minus() -> PreEscaped<String> {
    render(MINUS_BODY)
}
pub fn x() -> PreEscaped<String> {
    render(X_BODY)
}
pub fn check() -> PreEscaped<String> {
    render(CHECK_BODY)
}
/// 实心星：星级的空星与实星共用此图形，只靠 CSS `color` 区分。
pub fn star() -> PreEscaped<String> {
    render_filled(STAR_BODY)
}
pub fn copy() -> PreEscaped<String> {
    render(COPY_BODY)
}
pub fn check_circle() -> PreEscaped<String> {
    render(CHECK_CIRCLE_BODY)
}
pub fn x_circle() -> PreEscaped<String> {
    render(X_CIRCLE_BODY)
}
pub fn alert_triangle() -> PreEscaped<String> {
    render(ALERT_TRIANGLE_BODY)
}
pub fn info() -> PreEscaped<String> {
    render(INFO_BODY)
}
pub fn help_circle() -> PreEscaped<String> {
    render(HELP_CIRCLE_BODY)
}
pub fn image() -> PreEscaped<String> {
    render(IMAGE_BODY)
}
pub fn edit() -> PreEscaped<String> {
    render(EDIT_BODY)
}
pub fn trash() -> PreEscaped<String> {
    render(TRASH_BODY)
}
pub fn download() -> PreEscaped<String> {
    render(DOWNLOAD_BODY)
}
pub fn upload() -> PreEscaped<String> {
    render(UPLOAD_BODY)
}
pub fn refresh() -> PreEscaped<String> {
    render(REFRESH_BODY)
}
pub fn filter() -> PreEscaped<String> {
    render(FILTER_BODY)
}
pub fn sliders() -> PreEscaped<String> {
    render(SLIDERS_BODY)
}
pub fn settings() -> PreEscaped<String> {
    render(SETTINGS_BODY)
}
pub fn more_horizontal() -> PreEscaped<String> {
    render(MORE_HORIZONTAL_BODY)
}
pub fn more_vertical() -> PreEscaped<String> {
    render(MORE_VERTICAL_BODY)
}
pub fn external_link() -> PreEscaped<String> {
    render(EXTERNAL_LINK_BODY)
}
pub fn link() -> PreEscaped<String> {
    render(LINK_BODY)
}
pub fn lock() -> PreEscaped<String> {
    render(LOCK_BODY)
}
pub fn unlock() -> PreEscaped<String> {
    render(UNLOCK_BODY)
}
pub fn key() -> PreEscaped<String> {
    render(KEY_BODY)
}
pub fn pin() -> PreEscaped<String> {
    render(PIN_BODY)
}
pub fn pin_off() -> PreEscaped<String> {
    render(PIN_OFF_BODY)
}

pub(super) fn lookup(name: &str) -> Option<&'static str> {
    Some(match name {
        "eye" => EYE_BODY,
        "eye-off" => EYE_OFF_BODY,
        "search" => SEARCH_BODY,
        "plus" => PLUS_BODY,
        "minus" => MINUS_BODY,
        "x" | "close" => X_BODY,
        "check" => CHECK_BODY,
        "copy" => COPY_BODY,
        "check-circle" => CHECK_CIRCLE_BODY,
        "x-circle" => X_CIRCLE_BODY,
        "alert-triangle" | "warning" => ALERT_TRIANGLE_BODY,
        "info" => INFO_BODY,
        "help-circle" | "circle-help" | "help" => HELP_CIRCLE_BODY,
        "image" => IMAGE_BODY,
        "edit" | "pencil" => EDIT_BODY,
        "trash" | "delete" => TRASH_BODY,
        "download" => DOWNLOAD_BODY,
        "upload" => UPLOAD_BODY,
        "refresh" | "refresh-cw" => REFRESH_BODY,
        "filter" => FILTER_BODY,
        "sliders" => SLIDERS_BODY,
        "settings" => SETTINGS_BODY,
        "more-horizontal" => MORE_HORIZONTAL_BODY,
        "more-vertical" => MORE_VERTICAL_BODY,
        "external-link" => EXTERNAL_LINK_BODY,
        "link" => LINK_BODY,
        "lock" => LOCK_BODY,
        "unlock" => UNLOCK_BODY,
        "key" => KEY_BODY,
        "pin" => PIN_BODY,
        "pin-off" => PIN_OFF_BODY,
        _ => return None,
    })
}
