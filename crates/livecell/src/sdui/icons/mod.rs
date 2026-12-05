//! 统一线性图标包（Lucide 24×24 网格，1.75px 圆头描边，零外部依赖）。
//! 框架内置组件与业务页面共用同一套视觉语言，可通过函数（如 `icons::eye()`）或名称（`icons::by_name("users")`）获取。

mod actions;
mod business;
mod editor;
mod navigation;

pub use actions::*;
pub use business::*;
pub use editor::*;
pub use navigation::*;

use crate::Html;

pub(crate) fn render(body: &str) -> Html {
    Html::dangerously_from_raw(format!(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{body}</svg>"
    ))
}

pub(crate) fn render_with_class(body: &str, class: &str) -> Html {
    Html::dangerously_from_raw(format!(
        "<svg class=\"{class}\" viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{body}</svg>"
    ))
}

/// 按 kebab-case 名称查找内置图标（例如 `"users"`、`"eye-off"`、`"layout-dashboard"`）。
pub fn by_name(name: &str) -> Option<Html> {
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
        let html = eye().into_string();
        assert!(html.contains("viewBox=\"0 0 24 24\""));
        assert!(html.contains("stroke-width=\"1.75\""));
        assert!(html.contains("aria-hidden=\"true\""));
        assert_eq!(by_name("eye").unwrap().into_string(), html);
        assert!(by_name("eye-off").is_some());
        assert!(by_name("layout-dashboard").is_some());
        assert!(by_name("users").is_some());
        assert_eq!(by_name("bold").unwrap().into_string(), bold().into_string());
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
        assert!(by_name("unknown-icon-xyz").is_none());
    }
}
