//! 统一线性图标包（Lucide 24×24 网格，1.75px 圆头描边，零外部依赖）。
//! 框架内置组件与业务页面共用同一套视觉语言，可通过函数（如 `icons::eye()`）或名称（`icons::by_name("users")`）获取。

mod actions;
mod business;
mod editor;
mod icon;
mod navigation;

pub use actions::*;
pub use business::*;
pub use editor::*;
pub use icon::{Icon, IntoIcon};
pub use navigation::*;

use crate::PreEscaped;

pub(crate) fn render(body: &str) -> PreEscaped<String> {
    PreEscaped(format!(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{body}</svg>"
    ))
}

pub(crate) fn render_with_class(body: &str, class: &str) -> PreEscaped<String> {
    PreEscaped(format!(
        "<svg class=\"{class}\" viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{body}</svg>"
    ))
}

pub(crate) fn render_filled(body: &str) -> PreEscaped<String> {
    PreEscaped(format!(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"currentColor\" aria-hidden=\"true\">{body}</svg>"
    ))
}

/// 按 kebab-case 名称查找内置图标（例如 `"users"`、`"eye-off"`、`"layout-dashboard"`）。
pub fn by_name(name: &str) -> Option<PreEscaped<String>> {
    if matches!(name, "app-launcher" | "launcher") {
        return Some(navigation::app_launcher());
    }
    actions::lookup(name)
        .or_else(|| navigation::lookup(name))
        .or_else(|| business::lookup(name))
        .or_else(|| editor::lookup(name))
        .map(render)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_render_consistent_lucide_svg_and_lookup_by_name() {
        let html = eye().0;
        assert!(html.contains("viewBox=\"0 0 24 24\""));
        assert!(html.contains("stroke-width=\"1.75\""));
        assert!(html.contains("aria-hidden=\"true\""));
        assert_eq!(by_name("eye").unwrap().0, html);
        assert!(by_name("eye-off").is_some());
        assert!(by_name("layout-dashboard").is_some());
        assert!(by_name("users").is_some());
        assert_eq!(by_name("bold").unwrap().0, bold().0);
        assert!(by_name("italic").is_some());
        assert!(by_name("strikethrough").is_some());
        assert!(by_name("heading").is_some());
        assert!(by_name("quote").is_some());
        assert!(by_name("code").is_some());
        assert!(by_name("list-ordered").is_some());
        assert!(by_name("undo").is_some());
        assert!(by_name("redo").is_some());
        assert!(by_name("indent-increase").is_some());
        assert!(by_name("indent-decrease").is_some());
        assert!(by_name("paperclip").is_some());
        let launcher = app_launcher().0;
        assert!(launcher.contains("viewBox=\"0 0 24 24\""));
        assert!(launcher.contains("fill=\"currentColor\""));
        assert!(launcher.contains("aria-hidden=\"true\""));
        assert_eq!(launcher.matches("<circle ").count(), 9);
        assert_eq!(Icon::AppLauncher.as_str(), "app-launcher");
        assert_eq!(Icon::AppLauncher.to_html().0, launcher);
        assert_eq!(by_name("app-launcher").unwrap().0, launcher);
        assert!(by_name("unknown-icon-xyz").is_none());
    }
}
