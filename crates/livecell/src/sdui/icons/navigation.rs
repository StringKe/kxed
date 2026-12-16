//! 导航、方向与基础设施图标（Lucide 24×24）。

use super::render;
use crate::PreEscaped;

const CHEVRON_UP_BODY: &str = r#"<path d="m18 15-6-6-6 6"/>"#;
const CHEVRON_DOWN_BODY: &str = r#"<path d="m6 9 6 6 6-6"/>"#;
const CHEVRON_LEFT_BODY: &str = r#"<path d="m15 18-6-6 6-6"/>"#;
const CHEVRON_RIGHT_BODY: &str = r#"<path d="m9 18 6-6-6-6"/>"#;
const CHEVRONS_LEFT_BODY: &str = r#"<path d="m11 17-5-5 5-5"/><path d="m18 17-5-5 5-5"/>"#;
const CHEVRONS_RIGHT_BODY: &str = r#"<path d="m6 17 5-5-5-5"/><path d="m13 17 5-5-5-5"/>"#;
const CHEVRONS_UP_DOWN_BODY: &str = r#"<path d="m7 15 5 5 5-5"/><path d="m7 9 5-5 5 5"/>"#;
const ARROW_UP_BODY: &str = r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#;
const ARROW_DOWN_BODY: &str = r#"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"#;
const ARROW_LEFT_BODY: &str = r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#;
const ARROW_RIGHT_BODY: &str = r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#;
const ARROW_LEFT_TO_LINE_BODY: &str =
    r#"<path d="M3 19V5"/><path d="m13 6-6 6 6 6"/><path d="M7 12h14"/>"#;
const ARROW_RIGHT_TO_LINE_BODY: &str =
    r#"<path d="M17 12H3"/><path d="m11 18 6-6-6-6"/><path d="M21 5v14"/>"#;
const MENU_BODY: &str = r#"<line x1="4" x2="20" y1="12" y2="12"/><line x1="4" x2="20" y1="6" y2="6"/><line x1="4" x2="20" y1="18" y2="18"/>"#;
const HOME_BODY: &str = r#"<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-5.999a2 2 0 0 1 2.582 0l7 5.999A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#;
const LAYOUT_DASHBOARD_BODY: &str = r#"<rect width="7" height="9" x="3" y="3" rx="1"/><rect width="7" height="5" x="14" y="3" rx="1"/><rect width="7" height="9" x="14" y="12" rx="1"/><rect width="7" height="5" x="3" y="16" rx="1"/>"#;
const PANEL_LEFT_BODY: &str =
    r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/>"#;
const LAYERS_BODY: &str = r#"<path d="m12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#;
const FOLDER_BODY: &str = r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#;
const FILE_TEXT_BODY: &str = r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"#;
const CLIPBOARD_LIST_BODY: &str = r#"<rect width="8" height="4" x="8" y="2" rx="1" ry="1"/><path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2"/><path d="M12 11h4"/><path d="M12 16h4"/><path d="M8 11h.01"/><path d="M8 16h.01"/>"#;
const DATABASE_BODY: &str = r#"<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5V19A9 3 0 0 0 21 19V5"/><path d="M3 12A9 3 0 0 0 21 12"/>"#;
const SERVER_BODY: &str = r#"<rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/>"#;
const CPU_BODY: &str = r#"<rect width="16" height="16" x="4" y="4" rx="2"/><rect width="6" height="6" x="9" y="9" rx="1"/><path d="M15 2v2"/><path d="M15 20v2"/><path d="M2 15h2"/><path d="M2 9h2"/><path d="M20 15h2"/><path d="M20 9h2"/><path d="M9 2v2"/><path d="M9 20v2"/>"#;
const ACTIVITY_BODY: &str = r#"<path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/>"#;
const BAR_CHART_BODY: &str = r#"<line x1="12" x2="12" y1="20" y2="10"/><line x1="18" x2="18" y1="20" y2="4"/><line x1="6" x2="6" y1="20" y2="16"/>"#;
const PIE_CHART_BODY: &str = r#"<path d="M21 12c.552 0 1.005-.449.95-.998a10 10 0 0 0-8.953-8.951c-.55-.055-.998.398-.998.95v8a1 1 0 0 0 1 1z"/><path d="M21.21 15.89A10 10 0 1 1 8 2.83"/>"#;
const TRENDING_UP_BODY: &str =
    r#"<polyline points="22 7 13.5 15.5 8.5 10.5 2 17"/><polyline points="16 7 22 7 22 13"/>"#;
const APP_LAUNCHER_BODY: &str = concat!(
    r#"<circle cx="5" cy="5" r="1.75"/>"#,
    r#"<circle cx="12" cy="5" r="1.75"/>"#,
    r#"<circle cx="19" cy="5" r="1.75"/>"#,
    r#"<circle cx="5" cy="12" r="1.75"/>"#,
    r#"<circle cx="12" cy="12" r="1.75"/>"#,
    r#"<circle cx="19" cy="12" r="1.75"/>"#,
    r#"<circle cx="5" cy="19" r="1.75"/>"#,
    r#"<circle cx="12" cy="19" r="1.75"/>"#,
    r#"<circle cx="19" cy="19" r="1.75"/>"#,
);

pub fn chevron_up() -> PreEscaped<String> {
    render(CHEVRON_UP_BODY)
}
pub fn chevron_down() -> PreEscaped<String> {
    render(CHEVRON_DOWN_BODY)
}
pub fn chevron_left() -> PreEscaped<String> {
    render(CHEVRON_LEFT_BODY)
}
pub fn chevron_right() -> PreEscaped<String> {
    render(CHEVRON_RIGHT_BODY)
}
pub fn chevrons_left() -> PreEscaped<String> {
    render(CHEVRONS_LEFT_BODY)
}
pub fn chevrons_right() -> PreEscaped<String> {
    render(CHEVRONS_RIGHT_BODY)
}
pub fn chevrons_up_down() -> PreEscaped<String> {
    render(CHEVRONS_UP_DOWN_BODY)
}
pub fn arrow_up() -> PreEscaped<String> {
    render(ARROW_UP_BODY)
}
pub fn arrow_down() -> PreEscaped<String> {
    render(ARROW_DOWN_BODY)
}
pub fn arrow_left() -> PreEscaped<String> {
    render(ARROW_LEFT_BODY)
}
pub fn arrow_right() -> PreEscaped<String> {
    render(ARROW_RIGHT_BODY)
}
pub fn arrow_left_to_line() -> PreEscaped<String> {
    render(ARROW_LEFT_TO_LINE_BODY)
}
pub fn arrow_right_to_line() -> PreEscaped<String> {
    render(ARROW_RIGHT_TO_LINE_BODY)
}
pub fn menu() -> PreEscaped<String> {
    render(MENU_BODY)
}
pub fn home() -> PreEscaped<String> {
    render(HOME_BODY)
}
pub fn layout_dashboard() -> PreEscaped<String> {
    render(LAYOUT_DASHBOARD_BODY)
}
pub fn panel_left() -> PreEscaped<String> {
    render(PANEL_LEFT_BODY)
}
pub fn layers() -> PreEscaped<String> {
    render(LAYERS_BODY)
}
pub fn folder() -> PreEscaped<String> {
    render(FOLDER_BODY)
}
pub fn file_text() -> PreEscaped<String> {
    render(FILE_TEXT_BODY)
}
pub fn clipboard_list() -> PreEscaped<String> {
    render(CLIPBOARD_LIST_BODY)
}
pub fn database() -> PreEscaped<String> {
    render(DATABASE_BODY)
}
pub fn server() -> PreEscaped<String> {
    render(SERVER_BODY)
}
pub fn cpu() -> PreEscaped<String> {
    render(CPU_BODY)
}
pub fn activity() -> PreEscaped<String> {
    render(ACTIVITY_BODY)
}
pub fn bar_chart() -> PreEscaped<String> {
    render(BAR_CHART_BODY)
}
pub fn pie_chart() -> PreEscaped<String> {
    render(PIE_CHART_BODY)
}
pub fn trending_up() -> PreEscaped<String> {
    render(TRENDING_UP_BODY)
}
pub fn app_launcher() -> PreEscaped<String> {
    super::render_filled(APP_LAUNCHER_BODY)
}

pub(super) fn lookup(name: &str) -> Option<&'static str> {
    Some(match name {
        "chevron-up" => CHEVRON_UP_BODY,
        "chevron-down" => CHEVRON_DOWN_BODY,
        "chevron-left" => CHEVRON_LEFT_BODY,
        "chevron-right" => CHEVRON_RIGHT_BODY,
        "chevrons-left" => CHEVRONS_LEFT_BODY,
        "chevrons-right" => CHEVRONS_RIGHT_BODY,
        "arrow-up" => ARROW_UP_BODY,
        "arrow-down" => ARROW_DOWN_BODY,
        "arrow-left" => ARROW_LEFT_BODY,
        "arrow-right" => ARROW_RIGHT_BODY,
        "arrow-left-to-line" => ARROW_LEFT_TO_LINE_BODY,
        "arrow-right-to-line" => ARROW_RIGHT_TO_LINE_BODY,
        "menu" => MENU_BODY,
        "home" => HOME_BODY,
        "layout-dashboard" | "dashboard" => LAYOUT_DASHBOARD_BODY,
        "panel-left" => PANEL_LEFT_BODY,
        "layers" => LAYERS_BODY,
        "folder" => FOLDER_BODY,
        "file-text" => FILE_TEXT_BODY,
        "clipboard-list" | "audit-log" => CLIPBOARD_LIST_BODY,
        "database" => DATABASE_BODY,
        "server" => SERVER_BODY,
        "cpu" => CPU_BODY,
        "activity" => ACTIVITY_BODY,
        "bar-chart" => BAR_CHART_BODY,
        "pie-chart" => PIE_CHART_BODY,
        "trending-up" => TRENDING_UP_BODY,
        _ => return None,
    })
}
