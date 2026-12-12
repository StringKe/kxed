//! 后台侧栏导航线性图标，统一委托框架内置 `sdui::icons`（Lucide 24×24）。

use kxed::plugins::livecell::sdui::{icons, PreEscaped};

pub fn svg(name: &str) -> PreEscaped<String> {
    match name {
        "home" => icons::home(),
        "receipt" => icons::receipt(),
        "truck" => icons::truck(),
        "building" => icons::building(),
        "settings" => icons::settings(),
        "shield" => icons::shield(),
        other => icons::by_name(other).unwrap_or_else(icons::circle),
    }
}
