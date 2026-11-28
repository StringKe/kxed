//! 内置管理页面共用的线性图标，统一 24x24 视口与 1.75 描边，随导航与按钮文字色渲染。

use kxed_livecell_sdui::Html;

pub(crate) fn svg(path: &'static str) -> Html {
    Html::dangerously_from_raw(format!(
        "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.75\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"{path}\"/></svg>",
    ))
}

pub(crate) fn users() -> Html {
    svg("M9 7m-4 0a4 4 0 1 0 8 0a4 4 0 1 0-8 0M3 21v-2a4 4 0 0 1 4-4h4a4 4 0 0 1 4 4v2M16 3.13a4 4 0 0 1 0 7.75M21 21v-2a4 4 0 0 0-3-3.85")
}

pub(crate) fn members() -> Html {
    svg("M8 7a4 4 0 1 0 8 0a4 4 0 0 0-8 0M6 21v-2a4 4 0 0 1 4-4h4a4 4 0 0 1 4 4v2")
}

pub(crate) fn queues() -> Html {
    svg("M12 4L4 8l8 4 8-4-8-4zM4 12l8 4 8-4M4 16l8 4 8-4")
}

pub(crate) fn dead_letters() -> Html {
    svg("M12 9v4M12 17h.01M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z")
}

pub(crate) fn requests() -> Html {
    svg("M3 12h4l3-8 4 16 3-8h4")
}
