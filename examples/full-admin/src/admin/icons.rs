//! 导航与按钮用的线性图标，统一委托框架内置 `sdui::icons`（Lucide 24×24）。

use kxed::plugins::livecell::sdui::{icons, PreEscaped};

pub fn svg(name: &str) -> PreEscaped<String> {
    match name {
        "home" => icons::home(),
        "chart" => icons::trending_up(),
        "box" => icons::package(),
        "toggle" => icons::toggle_right(),
        "receipt" => icons::receipt(),
        "cart" => icons::shopping_cart(),
        "users" => icons::users(),
        "settings" => icons::settings(),
        "alert" => icons::alert_triangle(),
        "lock" => icons::lock(),
        "search" => icons::search(),
        "grid" => icons::grid(),
        "tag" => icons::tag(),
        "layers" => icons::layers(),
        "truck" => icons::truck(),
        "ticket" => icons::ticket(),
        other => icons::by_name(other).unwrap_or_else(icons::circle),
    }
}
