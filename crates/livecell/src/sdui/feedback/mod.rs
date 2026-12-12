//! 反馈组件：Result、EmptyState、Skeleton、Progress、RingProgress、Spin、LoadingOverlay、Alert、OfflineNotice，以及把加载、空态、错误与权限拒绝分开呈现的 `StatusView`。
//! 组件只呈现调用方算好的状态，不取数；在途与断线指示走 runtime 已有的 `data-livecell-loading` 与 `data-livecell-offline`。

mod alert;
pub(crate) mod empty;
mod illustration;
mod offline;
mod progress;
mod result;
mod skeleton;
mod spin;
mod status;
#[cfg(test)]
mod tests;

pub use alert::{Alert, AlertKind};
pub use empty::EmptyState;
pub use offline::OfflineNotice;
pub use progress::{
    Progress, ProgressKind, ProgressStatus, RingProgress, RingSection, SemiCircleLabelPosition,
    SemiCircleOrientation, SemiCircleProgress,
};
pub use result::{ResultStatus, ResultView};
pub use skeleton::{Skeleton, SkeletonBlock};
pub use spin::{LoadingOverlay, Spin};
pub use status::{StatusView, ViewState};

/// 反馈样式表。`Assets` 按内容哈希去重，同页多个反馈组件只发一份。
pub(crate) fn feedback_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/feedback.css")
}

/// 断线提示条的定位与显隐过渡，只有放了 OfflineNotice 的页面才下载。
pub(crate) fn offline_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/offline-notice.css")
}

/// 度量与加载指示的样式表，与 `feedback_style` 分开是为了只用 Spin 的页面不下载其余样式。
pub(crate) fn progress_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/progress.css")
}

/// 读屏专用文字：视觉上隐藏，仍在可访问树里。
pub(crate) fn write_screen_reader_text(text: &str, sink: &mut crate::sdui::RenderSink<'_>) {
    let attrs = crate::sdui::AttrBagExt::class(crate::sdui::AttrBag::new(), "kxed-sr-only");
    crate::sdui::write_el(sink, "span", &attrs, |s| s.buf.push_escaped(text));
}

/// 百分比夹进 `0..=100`。非有限值按 0 处理，`NaN` 写进 style 或 aria 会让整段声明失效。
pub(crate) fn clamp_percent(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}
