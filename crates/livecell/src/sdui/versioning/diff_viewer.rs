//! `DiffViewer` 与 `LineDiff` 组件声明：同时支持结构化字段 Diff 与文本/代码/JSON 行级 Diff，自带统计徽章、「仅看差异」过滤与 Unified/Split 切换动作槽。

use super::diff_render::render_diff_viewer;
use super::field_diff::FieldDiff;
use super::line_diff::{
    compute_line_diff, DiffSummary, DiffViewMode, LineDiffOptions, LineDiffResult,
};
use crate::sdui::schema::{field_api::component_asset_builders, Closure, ClosureCtx, IntoClosure};
use crate::sdui::{Assets, RenderSink};

/// 文本/代码/JSON 行级 Diff 视图数据。
#[derive(Clone, Debug)]
pub struct LineDiff {
    pub(super) result: LineDiffResult,
    pub(super) mode: DiffViewMode,
    pub(super) language: Option<String>,
}

impl LineDiff {
    pub fn make(before: &str, after: &str) -> Self {
        Self::with_options(before, after, LineDiffOptions::default())
    }

    pub fn with_options(before: &str, after: &str, options: LineDiffOptions) -> Self {
        Self {
            result: compute_line_diff(before, after, options),
            mode: DiffViewMode::Unified,
            language: None,
        }
    }

    pub fn from_result(result: LineDiffResult) -> Self {
        Self {
            result,
            mode: DiffViewMode::Unified,
            language: None,
        }
    }

    pub fn mode(mut self, mode: DiffViewMode) -> Self {
        self.mode = mode;
        self
    }

    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.language = Some(language.into());
        self
    }

    pub fn result(&self) -> &LineDiffResult {
        &self.result
    }
}

/// 双模式版本差异对比组件。
pub struct DiffViewer {
    pub(super) field_diff: Option<FieldDiff>,
    pub(super) line_diff: Option<LineDiff>,
    pub(super) only_changes: Closure<bool>,
    pub(super) view_mode: Closure<DiffViewMode>,
    pub(super) label: Option<Closure<String>>,
    pub(super) base_label: Option<Closure<String>>,
    pub(super) target_label: Option<Closure<String>>,
    pub(super) empty_message: Option<Closure<String>>,
    pub(super) toggle_changes_action: Option<Closure<String>>,
    pub(super) view_mode_action: Option<Closure<String>>,
    pub(super) assets: Assets,
}

impl DiffViewer {
    pub fn make() -> Self {
        Self {
            field_diff: None,
            line_diff: None,
            only_changes: Closure::value(false),
            view_mode: Closure::value(DiffViewMode::Unified),
            label: None,
            base_label: None,
            target_label: None,
            empty_message: None,
            toggle_changes_action: None,
            view_mode_action: None,
            assets: Assets::default(),
        }
    }

    pub fn fields(diff: FieldDiff) -> Self {
        Self::make().field_diff(diff)
    }

    pub fn lines(before: &str, after: &str) -> Self {
        Self::make().line_diff(LineDiff::make(before, after))
    }

    component_asset_builders!(assets);

    pub fn field_diff(mut self, diff: FieldDiff) -> Self {
        self.field_diff = Some(diff);
        self
    }

    pub fn line_diff(mut self, diff: LineDiff) -> Self {
        let mode = diff.mode;
        self.line_diff = Some(diff);
        self.view_mode = Closure::value(mode);
        self
    }

    /// 仅展示有差异的字段行，隐藏未变更项。
    pub fn only_changes(self) -> Self {
        self.only_changes_if(true)
    }

    pub fn only_changes_if(mut self, only: impl IntoClosure<bool>) -> Self {
        self.only_changes = only.into_closure();
        self
    }

    pub fn view_mode(mut self, mode: impl IntoClosure<DiffViewMode>) -> Self {
        self.view_mode = mode.into_closure();
        self
    }

    closure_builders! {
        label(label: String) => Some;
        base_label(label: String) => Some;
        target_label(label: String) => Some;
        empty_message(message: String) => Some;
        toggle_changes_action(action: String) => Some;
        view_mode_action(action: String) => Some;
    }

    /// 汇总当前结构化字段或文本行级差异的统计数值。
    pub fn stats(&self) -> DiffSummary {
        if let Some(fields) = &self.field_diff {
            return fields.stats();
        }
        if let Some(lines) = &self.line_diff {
            return lines.result.stats;
        }
        DiffSummary::default()
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        render_diff_viewer(self, ctx, sink);
    }
}

impl Default for DiffViewer {
    fn default() -> Self {
        Self::make()
    }
}

crate::sdui::schema::impl_schema_render!(DiffViewer);
