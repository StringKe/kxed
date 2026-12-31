use super::{actions, business, editor, navigation, render, render_filled};
use crate::{PreEscaped, RenderSink, RenderSsr};

macro_rules! icons {
    ($($variant:ident, $getter:ident, $name:literal $(| $alias:literal)* => $render:ident($body:path);)+) => {
        /// 基于 Lucide 24×24 网格的内置线性图标。组件的 `.icon(...)` 通过 [`IntoIcon`] 接受内置图标或用 [`PreEscaped`] 包装的自定义 SVG。
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant,)+ }

        impl Icon {
            /// 图标的 kebab-case 规范名（与 [`by_name`] 一致）。
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name,)+ }
            }

            /// 渲染为 24×24 网格的 SVG。
            pub fn to_html(self) -> PreEscaped<String> {
                match self { $(Self::$variant => $getter(),)+ }
            }
        }

        $(pub fn $getter() -> PreEscaped<String> { $render($body) })+

        /// 按 kebab-case 名称查找内置图标（例如 `"users"`、`"eye-off"`、`"layout-dashboard"`）。
        pub fn by_name(name: &str) -> Option<PreEscaped<String>> {
            Some(match name {
                $($name $(| $alias)* => $getter(),)+
                "network" => business::network(),
                "send" => business::send(),
                _ => return None,
            })
        }

        #[cfg(test)]
        #[test]
        fn every_icon_and_alias_resolves_to_its_public_svg() {
            let mut used = std::collections::HashSet::new();
            let entries = [$((Icon::$variant, $getter as fn() -> PreEscaped<String>, &[$name $(, $alias)*][..]),)+];
            for (icon, getter, names) in entries {
                let svg = getter().0;
                assert_eq!(icon.as_str(), names[0]);
                assert_eq!(icon.to_html().0, svg);
                for &name in names {
                    assert!(used.insert(name), "{name}");
                    assert_eq!(by_name(name).unwrap().0, svg, "{name}");
                    assert!(by_name(&name.to_ascii_uppercase()).is_none());
                }
            }
        }
    };
}

icons! {
    Eye, eye, "eye" => render(actions::EYE_BODY);
    EyeOff, eye_off, "eye-off" => render(actions::EYE_OFF_BODY);
    Search, search, "search" => render(actions::SEARCH_BODY);
    Plus, plus, "plus" => render(actions::PLUS_BODY);
    Minus, minus, "minus" => render(actions::MINUS_BODY);
    X, x, "x" | "close" => render(actions::X_BODY);
    Check, check, "check" => render(actions::CHECK_BODY);
    Copy, copy, "copy" => render(actions::COPY_BODY);
    CheckCircle, check_circle, "check-circle" => render(actions::CHECK_CIRCLE_BODY);
    XCircle, x_circle, "x-circle" => render(actions::X_CIRCLE_BODY);
    AlertTriangle, alert_triangle, "alert-triangle" | "warning" => render(actions::ALERT_TRIANGLE_BODY);
    Info, info, "info" => render(actions::INFO_BODY);
    HelpCircle, help_circle, "help-circle" | "circle-help" | "help" => render(actions::HELP_CIRCLE_BODY);
    Image, image, "image" => render(actions::IMAGE_BODY);
    Edit, edit, "edit" | "pencil" => render(actions::EDIT_BODY);
    Trash, trash, "trash" | "delete" => render(actions::TRASH_BODY);
    Download, download, "download" => render(actions::DOWNLOAD_BODY);
    Upload, upload, "upload" => render(actions::UPLOAD_BODY);
    Refresh, refresh, "refresh" | "refresh-cw" => render(actions::REFRESH_BODY);
    Filter, filter, "filter" => render(actions::FILTER_BODY);
    Sliders, sliders, "sliders" => render(actions::SLIDERS_BODY);
    Columns3, columns_3, "columns-3" => render(actions::COLUMNS_3_BODY);
    Settings, settings, "settings" => render(actions::SETTINGS_BODY);
    MoreHorizontal, more_horizontal, "more-horizontal" => render(actions::MORE_HORIZONTAL_BODY);
    MoreVertical, more_vertical, "more-vertical" => render(actions::MORE_VERTICAL_BODY);
    ExternalLink, external_link, "external-link" => render(actions::EXTERNAL_LINK_BODY);
    Link, link, "link" => render(actions::LINK_BODY);
    Lock, lock, "lock" => render(actions::LOCK_BODY);
    Unlock, unlock, "unlock" => render(actions::UNLOCK_BODY);
    Key, key, "key" => render(actions::KEY_BODY);
    KeyRound, key_round, "key-round" => render(actions::KEY_ROUND_BODY);
    Pin, pin, "pin" => render(actions::PIN_BODY);
    PinOff, pin_off, "pin-off" => render(actions::PIN_OFF_BODY);

    User, user, "user" => render(business::USER_BODY);
    Users, users, "users" => render(business::USERS_BODY);
    UserPlus, user_plus, "user-plus" => render(business::USER_PLUS_BODY);
    Shield, shield, "shield" => render(business::SHIELD_BODY);
    ShieldCheck, shield_check, "shield-check" => render(business::SHIELD_CHECK_BODY);
    Building, building, "building" => render(business::BUILDING_BODY);
    Briefcase, briefcase, "briefcase" => render(business::BRIEFCASE_BODY);
    Package, package, "package" => render(business::PACKAGE_BODY);
    ShoppingCart, shopping_cart, "shopping-cart" => render(business::SHOPPING_CART_BODY);
    CreditCard, credit_card, "credit-card" => render(business::CREDIT_CARD_BODY);
    Wallet, wallet, "wallet" => render(business::WALLET_BODY);
    Tag, tag, "tag" => render(business::TAG_BODY);
    Bell, bell, "bell" => render(business::BELL_BODY);
    Mail, mail, "mail" => render(business::MAIL_BODY);
    MessageSquare, message_square, "message-square" => render(business::MESSAGE_SQUARE_BODY);
    Phone, phone, "phone" => render(business::PHONE_BODY);
    Smartphone, smartphone, "smartphone" => render(business::SMARTPHONE_BODY);
    Plug, plug, "plug" => render(business::PLUG_BODY);
    Gamepad, gamepad, "gamepad" | "gamepad-2" => render(business::GAMEPAD_BODY);
    Globe, globe, "globe" => render(business::GLOBE_BODY);
    Clock, clock, "clock" => render(business::CLOCK_BODY);
    Calendar, calendar, "calendar" => render(business::CALENDAR_BODY);
    Sun, sun, "sun" => render(business::SUN_BODY);
    Moon, moon, "moon" => render(business::MOON_BODY);
    Monitor, monitor, "monitor" | "desktop" => render(business::MONITOR_BODY);
    ToggleLeft, toggle_left, "toggle-left" => render(business::TOGGLE_LEFT_BODY);
    ToggleRight, toggle_right, "toggle-right" => render(business::TOGGLE_RIGHT_BODY);
    Sparkles, sparkles, "sparkles" => render(business::SPARKLES_BODY);
    Zap, zap, "zap" => render(business::ZAP_BODY);
    Grid, grid, "grid" => render(business::GRID_BODY);
    List, list, "list" => render(business::LIST_BODY);
    Table, table, "table" => render(business::TABLE_BODY);
    Receipt, receipt, "receipt" => render(business::RECEIPT_BODY);
    Truck, truck, "truck" => render(business::TRUCK_BODY);
    Ticket, ticket, "ticket" => render(business::TICKET_BODY);
    Circle, circle, "circle" => render(business::CIRCLE_BODY);

    ChevronUp, chevron_up, "chevron-up" => render(navigation::CHEVRON_UP_BODY);
    ChevronDown, chevron_down, "chevron-down" => render(navigation::CHEVRON_DOWN_BODY);
    ChevronLeft, chevron_left, "chevron-left" => render(navigation::CHEVRON_LEFT_BODY);
    ChevronRight, chevron_right, "chevron-right" => render(navigation::CHEVRON_RIGHT_BODY);
    ChevronsLeft, chevrons_left, "chevrons-left" => render(navigation::CHEVRONS_LEFT_BODY);
    ChevronsRight, chevrons_right, "chevrons-right" => render(navigation::CHEVRONS_RIGHT_BODY);
    ArrowUp, arrow_up, "arrow-up" => render(navigation::ARROW_UP_BODY);
    ArrowDown, arrow_down, "arrow-down" => render(navigation::ARROW_DOWN_BODY);
    ArrowLeft, arrow_left, "arrow-left" => render(navigation::ARROW_LEFT_BODY);
    ArrowRight, arrow_right, "arrow-right" => render(navigation::ARROW_RIGHT_BODY);
    ArrowLeftRight, arrow_left_right, "arrow-left-right" => render(navigation::ARROW_LEFT_RIGHT_BODY);
    ArrowLeftToLine, arrow_left_to_line, "arrow-left-to-line" => render(navigation::ARROW_LEFT_TO_LINE_BODY);
    ArrowRightToLine, arrow_right_to_line, "arrow-right-to-line" => render(navigation::ARROW_RIGHT_TO_LINE_BODY);
    Menu, menu, "menu" => render(navigation::MENU_BODY);
    Home, home, "home" => render(navigation::HOME_BODY);
    LayoutDashboard, layout_dashboard, "layout-dashboard" | "dashboard" => render(navigation::LAYOUT_DASHBOARD_BODY);
    PanelLeft, panel_left, "panel-left" => render(navigation::PANEL_LEFT_BODY);
    Layers, layers, "layers" => render(navigation::LAYERS_BODY);
    Folder, folder, "folder" => render(navigation::FOLDER_BODY);
    FileText, file_text, "file-text" => render(navigation::FILE_TEXT_BODY);
    FileCheck, file_check, "file-check" => render(navigation::FILE_CHECK_BODY);
    ClipboardList, clipboard_list, "clipboard-list" | "audit-log" => render(navigation::CLIPBOARD_LIST_BODY);
    Database, database, "database" => render(navigation::DATABASE_BODY);
    Server, server, "server" => render(navigation::SERVER_BODY);
    Cpu, cpu, "cpu" => render(navigation::CPU_BODY);
    Activity, activity, "activity" => render(navigation::ACTIVITY_BODY);
    BarChart, bar_chart, "bar-chart" => render(navigation::BAR_CHART_BODY);
    PieChart, pie_chart, "pie-chart" => render(navigation::PIE_CHART_BODY);
    TrendingUp, trending_up, "trending-up" => render(navigation::TRENDING_UP_BODY);
    AppLauncher, app_launcher, "app-launcher" | "launcher" => render_filled(navigation::APP_LAUNCHER_BODY);

    Bold, bold, "bold" => render(editor::BOLD_BODY);
    Italic, italic, "italic" => render(editor::ITALIC_BODY);
    Strikethrough, strikethrough, "strikethrough" | "strike" => render(editor::STRIKETHROUGH_BODY);
    Underline, underline, "underline" => render(editor::UNDERLINE_BODY);
    Baseline, baseline, "baseline" => render(editor::BASELINE_BODY);
    Highlighter, highlighter, "highlighter" => render(editor::HIGHLIGHTER_BODY);
    ALargeSmall, a_large_small, "a-large-small" => render(editor::A_LARGE_SMALL_BODY);
    ListChevronsUpDown, list_chevrons_up_down, "list-chevrons-up-down" => render(editor::LIST_CHEVRONS_UP_DOWN_BODY);
    RemoveFormatting, remove_formatting, "remove-formatting" => render(editor::REMOVE_FORMATTING_BODY);
    AlignLeft, align_left, "align-left" => render(editor::ALIGN_LEFT_BODY);
    AlignCenter, align_center, "align-center" => render(editor::ALIGN_CENTER_BODY);
    AlignRight, align_right, "align-right" => render(editor::ALIGN_RIGHT_BODY);
    AlignJustify, align_justify, "align-justify" => render(editor::ALIGN_JUSTIFY_BODY);
    Heading, heading, "heading" => render(editor::HEADING_BODY);
    Heading2, heading_2, "heading-2" => render(editor::HEADING_2_BODY);
    Heading3, heading_3, "heading-3" => render(editor::HEADING_3_BODY);
    Quote, quote, "quote" => render(editor::QUOTE_BODY);
    Code, code, "code" => render(editor::CODE_BODY);
    ListOrdered, list_ordered, "list-ordered" | "ordered-list" => render(editor::LIST_ORDERED_BODY);
    Undo, undo, "undo" => render(editor::UNDO_BODY);
    Redo, redo, "redo" => render(editor::REDO_BODY);
    IndentIncrease, indent_increase, "indent-increase" | "indent" => render(editor::INDENT_INCREASE_BODY);
    IndentDecrease, indent_decrease, "indent-decrease" | "outdent" => render(editor::INDENT_DECREASE_BODY);
    Paperclip, paperclip, "paperclip" | "attachment" => render(editor::PAPERCLIP_BODY);
}

impl RenderSsr for Icon {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.to_html().render_to(sink);
    }
}

impl From<Icon> for PreEscaped<String> {
    fn from(icon: Icon) -> Self {
        icon.to_html()
    }
}

/// 图标输入转换：接受内置 [`Icon`] 枚举与自定义 SVG `PreEscaped<String>` / `String`。
pub trait IntoIcon {
    fn into_icon(self) -> PreEscaped<String>;
}

impl IntoIcon for Icon {
    fn into_icon(self) -> PreEscaped<String> {
        self.to_html()
    }
}

impl IntoIcon for PreEscaped<String> {
    fn into_icon(self) -> PreEscaped<String> {
        self
    }
}

impl IntoIcon for PreEscaped<&'static str> {
    fn into_icon(self) -> PreEscaped<String> {
        PreEscaped(self.0.to_owned())
    }
}

impl IntoIcon for String {
    fn into_icon(self) -> PreEscaped<String> {
        PreEscaped(self)
    }
}

#[cfg(feature = "sdui")]
impl crate::sdui::schema::IntoClosure<PreEscaped<String>> for Icon {
    fn into_closure(self) -> crate::sdui::schema::Closure<PreEscaped<String>> {
        crate::sdui::schema::Closure::value(self.to_html())
    }
}
