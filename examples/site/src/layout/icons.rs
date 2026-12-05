//! 文档站点图标入口：通用线性图标直接复用 `kxed::plugins::livecell::sdui::icons`，
//! 站点独有的线性图标保持一致的 24×24、1.75px 圆头描边标准，品牌图标保留实心填充。

use kxed::plugins::livecell::sdui::icons as sdui;
use kxed::plugins::livecell::Html;

fn line_icon(shapes: &str) -> Html {
    Html::dangerously_from_raw(format!(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{shapes}</svg>"
    ))
}

pub fn menu() -> Html {
    sdui::menu()
}
pub fn close() -> Html {
    sdui::x()
}
pub fn search() -> Html {
    sdui::search()
}
pub fn sun() -> Html {
    sdui::sun()
}
pub fn moon() -> Html {
    sdui::moon()
}
pub fn desktop() -> Html {
    sdui::monitor()
}
pub fn arrow_left() -> Html {
    sdui::arrow_left()
}
pub fn arrow_right() -> Html {
    sdui::arrow_right()
}
pub fn chevron_down() -> Html {
    sdui::chevron_down()
}
pub fn edit() -> Html {
    sdui::edit()
}
pub fn layers() -> Html {
    sdui::layers()
}
pub fn cpu() -> Html {
    sdui::cpu()
}
pub fn help() -> Html {
    sdui::help_circle()
}
pub fn server() -> Html {
    sdui::server()
}
pub fn info() -> Html {
    sdui::info()
}
pub fn alert_triangle() -> Html {
    sdui::alert_triangle()
}
pub fn copy() -> Html {
    sdui::copy()
}
pub fn check() -> Html {
    sdui::check()
}

pub fn zoom_in() -> Html {
    line_icon(
        "<circle cx=\"11\" cy=\"11\" r=\"8\"/><line x1=\"21\" x2=\"16.65\" y1=\"21\" y2=\"16.65\"/><line x1=\"11\" x2=\"11\" y1=\"8\" y2=\"14\"/><line x1=\"8\" x2=\"14\" y1=\"11\" y2=\"11\"/>",
    )
}
pub fn compass() -> Html {
    line_icon(
        "<circle cx=\"12\" cy=\"12\" r=\"10\"/><polygon points=\"16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76\"/>",
    )
}
pub fn book() -> Html {
    line_icon(
        "<path d=\"M4 19.5A2.5 2.5 0 0 1 6.5 17H20\"/><path d=\"M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z\"/>",
    )
}
pub fn terminal() -> Html {
    line_icon(
        "<polyline points=\"4 17 10 11 4 5\"/><line x1=\"12\" y1=\"19\" x2=\"20\" y2=\"19\"/>",
    )
}
pub fn bulb() -> Html {
    line_icon(
        "<path d=\"M9 18h6\"/><path d=\"M10 22h4\"/><path d=\"M15.09 14c.18-.98.65-1.74 1.41-2.5A6 6 0 1 0 7.5 11.5c.76.76 1.23 1.52 1.41 2.5\"/>",
    )
}
pub fn alert_circle() -> Html {
    line_icon("<circle cx=\"12\" cy=\"12\" r=\"10\"/><path d=\"M12 8v4\"/><path d=\"M12 16h.01\"/>")
}
pub fn alert_octagon() -> Html {
    line_icon(
        "<polygon points=\"7.86 2 16.14 2 22 7.86 22 16.14 16.14 22 7.86 22 2 16.14 2 7.86 7.86 2\"/><path d=\"M12 8v4\"/><path d=\"M12 16h.01\"/>",
    )
}

pub fn github() -> Html {
    Html::dangerously_from_raw(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"currentColor\" aria-hidden=\"true\"><path d=\"M12 2C6.48 2 2 6.58 2 12.26c0 4.53 2.87 8.37 6.84 9.73.5.09.68-.22.68-.49 0-.24-.01-.88-.01-1.73-2.78.62-3.37-1.37-3.37-1.37-.45-1.18-1.11-1.5-1.11-1.5-.91-.64.07-.62.07-.62 1 .07 1.53 1.06 1.53 1.06.89 1.57 2.34 1.12 2.91.85.09-.66.35-1.12.63-1.37-2.22-.26-4.56-1.14-4.56-5.07 0-1.12.39-2.04 1.03-2.76-.1-.26-.45-1.3.1-2.71 0 0 .84-.28 2.75 1.05A9.36 9.36 0 0 1 12 6.84c.85 0 1.71.12 2.51.34 1.91-1.33 2.75-1.05 2.75-1.05.55 1.41.2 2.45.1 2.71.64.72 1.03 1.64 1.03 2.76 0 3.94-2.34 4.81-4.57 5.06.36.32.68.94.68 1.9 0 1.37-.01 2.47-.01 2.81 0 .27.18.59.69.49A10.1 10.1 0 0 0 22 12.26C22 6.58 17.52 2 12 2z\"/></svg>",
    )
}
