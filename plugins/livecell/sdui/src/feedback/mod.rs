//! 反馈组件：Result、EmptyState、Skeleton、Progress、RingProgress、Spin、LoadingOverlay、Alert，
//! 以及把加载、空态、错误与权限拒绝四种页面状态分开呈现的 `StatusView`。组件只呈现调用方
//! 在 mount 或 event 里算好的状态，不取数；在途指示走 runtime 已有的 `data-livecell-loading`。

mod alert;
mod empty;
mod progress;
mod result;
mod skeleton;
mod spin;
mod status;
#[cfg(test)]
mod tests;

pub use alert::{Alert, AlertKind};
pub use empty::EmptyState;
pub use progress::{
    Progress, ProgressKind, ProgressStatus, RingProgress, RingSection, SemiCircleLabelPosition,
    SemiCircleOrientation, SemiCircleProgress,
};
pub use result::{ResultStatus, ResultView};
pub use skeleton::{Skeleton, SkeletonBlock};
pub use spin::{LoadingOverlay, Spin};
pub use status::{StatusView, ViewState};

/// 反馈样式表。`Assets` 按内容哈希去重，同页多个反馈组件只发一份。
pub(crate) fn feedback_style() -> crate::Style {
    crate::style!(file: "assets/feedback.css")
}

/// 度量与加载指示的样式表，与 `feedback_style` 分开是为了只用 Spin 的页面不下载其余样式。
pub(crate) fn progress_style() -> crate::Style {
    crate::style!(file: "assets/progress.css")
}

/// 读屏专用文字：视觉上隐藏，仍在可访问树里。
pub(crate) fn screen_reader_text(text: &str) -> crate::Html {
    use crate::ToHtml;
    crate::HtmlSpan::new()
        .class("kxed-sr-only")
        .child(crate::Html::text(text))
        .to_html()
}

/// 百分比夹进 `0..=100`。非有限值按 0 处理，`NaN` 写进 style 或 aria 会让整段声明失效。
pub(crate) fn clamp_percent(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}
