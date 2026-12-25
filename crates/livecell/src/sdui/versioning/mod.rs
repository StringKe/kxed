//! SDUI 通用版本管理与差异对比组件族：提供版本时间线、只读历史快照横幅、双版本选择对比栏，以及支持结构化字段 Diff（含脱敏保护）与轻量行级 Diff（Unified/Split）的 `DiffViewer`。

mod banner;
mod compare_bar;
mod diff_line_render;
mod diff_render;
mod diff_viewer;
mod field_diff;
mod line_diff;
mod line_diff_algo;
mod status;
#[cfg(test)]
mod tests;
mod timeline;
mod timeline_item;

pub use banner::VersionBanner;
pub use compare_bar::{VersionCompareBar, VersionOption};
pub use diff_viewer::{DiffViewer, LineDiff};
pub use field_diff::{FieldDiff, FieldDiffKind, FieldDiffRow, format_json_value};
pub use line_diff::{
    DEFAULT_CONTEXT_LINES, DEFAULT_MAX_DIFF_BYTES, DEFAULT_MAX_DIFF_LINES, DiffHunk, DiffLine,
    DiffSummary, DiffViewMode, LineDiffKind, LineDiffOptions, LineDiffResult, SplitDiffRow,
    compute_line_diff, split_diff_rows,
};
pub use status::VersionStatus;
pub use timeline::VersionTimeline;
pub use timeline_item::VersionItem;

use crate::sdui::schema::ElementKind;

pub const VERSION_TIMELINE: ElementKind = ElementKind::new("kxed-version-timeline");
pub const VERSION_BANNER: ElementKind = ElementKind::new("kxed-version-banner");
pub const VERSION_COMPARE_BAR: ElementKind = ElementKind::new("kxed-version-compare-bar");
pub const DIFF_VIEWER: ElementKind = ElementKind::new("kxed-diff-viewer");

pub(crate) fn versioning_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/versioning.css")
}

pub(crate) fn diff_style() -> crate::sdui::Style {
    crate::sdui::style!(file: "assets/versioning-diff.css")
}
