//! 用户、商业、沟通与系统图标（Lucide 24×24）。

use super::render;
use crate::PreEscaped;

const USER_BODY: &str =
    r#"<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>"#;
const USERS_BODY: &str = r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"#;
const USER_PLUS_BODY: &str = r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><line x1="19" x2="19" y1="8" y2="14"/><line x1="22" x2="16" y1="11" y2="11"/>"#;
const SHIELD_BODY: &str = r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#;
const SHIELD_CHECK_BODY: &str = r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/>"#;
const BUILDING_BODY: &str = r#"<rect width="16" height="20" x="4" y="2" rx="2" ry="2"/><path d="M9 22v-4h6v4"/><path d="M8 6h.01"/><path d="M16 6h.01"/><path d="M12 6h.01"/><path d="M12 10h.01"/><path d="M12 14h.01"/><path d="M16 10h.01"/><path d="M16 14h.01"/><path d="M8 10h.01"/><path d="M8 14h.01"/>"#;
const BRIEFCASE_BODY: &str = r#"<path d="M16 20V4a2 2 0 0 0-2-2h-4a2 2 0 0 0-2 2v16"/><rect width="20" height="14" x="2" y="6" rx="2"/>"#;
const PACKAGE_BODY: &str = r#"<path d="M11 21.73a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73z"/><path d="M12 22V12"/><path d="m3.3 7 7.703 4.734a2 2 0 0 0 1.994 0L20.7 7"/>"#;
const SHOPPING_CART_BODY: &str = r#"<circle cx="8" cy="21" r="1"/><circle cx="19" cy="21" r="1"/><path d="M2.05 2.05h2l2.66 12.42a2 2 0 0 0 2 1.58h9.78a2 2 0 0 0 1.95-1.57l1.65-7.43H5.12"/>"#;
const CREDIT_CARD_BODY: &str =
    r#"<rect width="20" height="14" x="2" y="5" rx="2"/><line x1="2" x2="22" y1="10" y2="10"/>"#;
const WALLET_BODY: &str = r#"<path d="M19 7V4a1 1 0 0 0-1-1H5a2 2 0 0 0 0 4h15a1 1 0 0 1 1 1v4h-3a2 2 0 0 0 0 4h3a1 1 0 0 0 1-1v-2a1 1 0 0 0-1-1"/><path d="M3 5v14a2 2 0 0 0 2 2h15a1 1 0 0 0 1-1v-4"/>"#;
const TAG_BODY: &str = r#"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/>"#;
const BELL_BODY: &str = r#"<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>"#;
const MAIL_BODY: &str = r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/>"#;
const MESSAGE_SQUARE_BODY: &str =
    r#"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"#;
const PHONE_BODY: &str = r#"<path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.79 19.79 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6 19.79 19.79 0 0 1-3.07-8.67A2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72 12.84 12.84 0 0 0 .7 2.81 2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45 12.84 12.84 0 0 0 2.81.7A2 2 0 0 1 22 16.92z"/>"#;
const GLOBE_BODY: &str = r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#;
const CLOCK_BODY: &str = r#"<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>"#;
const CALENDAR_BODY: &str = r#"<path d="M8 2v4"/><path d="M16 2v4"/><rect width="18" height="18" x="3" y="4" rx="2"/><path d="M3 10h18"/>"#;
const SUN_BODY: &str = r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#;
const MOON_BODY: &str = r#"<path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/>"#;
const MONITOR_BODY: &str = r#"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#;
const TOGGLE_LEFT_BODY: &str =
    r#"<rect width="20" height="12" x="2" y="6" rx="6" ry="6"/><circle cx="8" cy="12" r="2"/>"#;
const TOGGLE_RIGHT_BODY: &str =
    r#"<rect width="20" height="12" x="2" y="6" rx="6" ry="6"/><circle cx="16" cy="12" r="2"/>"#;
const SPARKLES_BODY: &str = r#"<path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/>"#;
const ZAP_BODY: &str = r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>"#;
const GRID_BODY: &str = r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/>"#;
const NETWORK_BODY: &str = r#"<rect x="16" y="16" width="6" height="6" rx="1"/><rect x="2" y="16" width="6" height="6" rx="1"/><rect x="9" y="2" width="6" height="6" rx="1"/><path d="M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3"/><path d="M12 12V8"/>"#;
const SEND_BODY: &str = r#"<path d="M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11z"/><path d="m21.854 2.147-10.94 10.939"/>"#;
const LIST_BODY: &str = r#"<line x1="8" x2="21" y1="6" y2="6"/><line x1="8" x2="21" y1="12" y2="12"/><line x1="8" x2="21" y1="18" y2="18"/><line x1="3" x2="3.01" y1="6" y2="6"/><line x1="3" x2="3.01" y1="12" y2="12"/><line x1="3" x2="3.01" y1="18" y2="18"/>"#;
const TABLE_BODY: &str = r#"<path d="M12 3v18"/><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 9h18"/><path d="M3 15h18"/>"#;
const RECEIPT_BODY: &str = r#"<path d="M4 2v20l2-1 2 1 2-1 2 1 2-1 2 1 2-1 2 1V2l-2 1-2-1-2 1-2-1-2 1-2-1-2 1Z"/><path d="M16 8h-6a2 2 0 1 0 0 4h4a2 2 0 1 1 0 4H8"/><path d="M12 17.5v-11"/>"#;
const TRUCK_BODY: &str = r#"<path d="M14 18V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v11a1 1 0 0 0 1 1h2"/><path d="M15 18H9"/><path d="M19 18h2a1 1 0 0 0 1-1v-3.65a1 1 0 0 0-.22-.624l-3.48-4.35A1 1 0 0 0 17.52 8H14"/><circle cx="17" cy="18" r="2"/><circle cx="7" cy="18" r="2"/>"#;
const TICKET_BODY: &str = r#"<path d="M2 9a3 3 0 0 1 0 6v2a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-2a3 3 0 0 1 0-6V7a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2Z"/><path d="M13 5v2"/><path d="M13 17v2"/><path d="M13 11v2"/>"#;
const CIRCLE_BODY: &str = r#"<circle cx="12" cy="12" r="10"/>"#;

pub fn user() -> PreEscaped<String> {
    render(USER_BODY)
}
pub fn users() -> PreEscaped<String> {
    render(USERS_BODY)
}
pub fn user_plus() -> PreEscaped<String> {
    render(USER_PLUS_BODY)
}
pub fn shield() -> PreEscaped<String> {
    render(SHIELD_BODY)
}
pub fn shield_check() -> PreEscaped<String> {
    render(SHIELD_CHECK_BODY)
}
pub fn building() -> PreEscaped<String> {
    render(BUILDING_BODY)
}
pub fn briefcase() -> PreEscaped<String> {
    render(BRIEFCASE_BODY)
}
pub fn package() -> PreEscaped<String> {
    render(PACKAGE_BODY)
}
pub fn shopping_cart() -> PreEscaped<String> {
    render(SHOPPING_CART_BODY)
}
pub fn credit_card() -> PreEscaped<String> {
    render(CREDIT_CARD_BODY)
}
pub fn wallet() -> PreEscaped<String> {
    render(WALLET_BODY)
}
pub fn tag() -> PreEscaped<String> {
    render(TAG_BODY)
}
pub fn bell() -> PreEscaped<String> {
    render(BELL_BODY)
}
pub fn mail() -> PreEscaped<String> {
    render(MAIL_BODY)
}
pub fn message_square() -> PreEscaped<String> {
    render(MESSAGE_SQUARE_BODY)
}
pub fn phone() -> PreEscaped<String> {
    render(PHONE_BODY)
}
pub fn globe() -> PreEscaped<String> {
    render(GLOBE_BODY)
}
pub fn clock() -> PreEscaped<String> {
    render(CLOCK_BODY)
}
pub fn calendar() -> PreEscaped<String> {
    render(CALENDAR_BODY)
}
pub fn sun() -> PreEscaped<String> {
    render(SUN_BODY)
}
pub fn moon() -> PreEscaped<String> {
    render(MOON_BODY)
}
pub fn monitor() -> PreEscaped<String> {
    render(MONITOR_BODY)
}
pub fn toggle_left() -> PreEscaped<String> {
    render(TOGGLE_LEFT_BODY)
}
pub fn toggle_right() -> PreEscaped<String> {
    render(TOGGLE_RIGHT_BODY)
}
pub fn sparkles() -> PreEscaped<String> {
    render(SPARKLES_BODY)
}
pub fn zap() -> PreEscaped<String> {
    render(ZAP_BODY)
}
pub fn grid() -> PreEscaped<String> {
    render(GRID_BODY)
}
pub fn network() -> PreEscaped<String> {
    render(NETWORK_BODY)
}
pub fn send() -> PreEscaped<String> {
    render(SEND_BODY)
}
pub fn list() -> PreEscaped<String> {
    render(LIST_BODY)
}
pub fn table() -> PreEscaped<String> {
    render(TABLE_BODY)
}
pub fn receipt() -> PreEscaped<String> {
    render(RECEIPT_BODY)
}
pub fn truck() -> PreEscaped<String> {
    render(TRUCK_BODY)
}
pub fn ticket() -> PreEscaped<String> {
    render(TICKET_BODY)
}
pub fn circle() -> PreEscaped<String> {
    render(CIRCLE_BODY)
}

pub(super) fn lookup(name: &str) -> Option<&'static str> {
    Some(match name {
        "user" => USER_BODY,
        "users" => USERS_BODY,
        "user-plus" => USER_PLUS_BODY,
        "shield" => SHIELD_BODY,
        "shield-check" => SHIELD_CHECK_BODY,
        "building" => BUILDING_BODY,
        "briefcase" => BRIEFCASE_BODY,
        "package" => PACKAGE_BODY,
        "shopping-cart" => SHOPPING_CART_BODY,
        "credit-card" => CREDIT_CARD_BODY,
        "wallet" => WALLET_BODY,
        "tag" => TAG_BODY,
        "bell" => BELL_BODY,
        "mail" => MAIL_BODY,
        "message-square" => MESSAGE_SQUARE_BODY,
        "phone" => PHONE_BODY,
        "globe" => GLOBE_BODY,
        "clock" => CLOCK_BODY,
        "calendar" => CALENDAR_BODY,
        "sun" => SUN_BODY,
        "moon" => MOON_BODY,
        "monitor" | "desktop" => MONITOR_BODY,
        "toggle-left" => TOGGLE_LEFT_BODY,
        "toggle-right" => TOGGLE_RIGHT_BODY,
        "sparkles" => SPARKLES_BODY,
        "zap" => ZAP_BODY,
        "grid" => GRID_BODY,
        "network" => NETWORK_BODY,
        "send" => SEND_BODY,
        "list" => LIST_BODY,
        "table" => TABLE_BODY,
        "receipt" => RECEIPT_BODY,
        "truck" => TRUCK_BODY,
        "ticket" => TICKET_BODY,
        "circle" => CIRCLE_BODY,
        _ => return None,
    })
}
