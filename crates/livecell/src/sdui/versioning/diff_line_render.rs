//! `DiffViewer` 的文本行级差异渲染：输出 Unified 单栏或 Split 并排两栏代码差异表格，支持行号与折叠上下文提示。

use super::diff_viewer::{DiffViewer, LineDiff};
use super::line_diff::{DiffHunk, DiffLine, DiffViewMode, LineDiffKind, split_diff_rows};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{EmptyState, Lazy, MessageArg, RenderSink, RenderSsr, view};

pub(super) fn render_line_diff(
    viewer: &DiffViewer,
    line_diff: &LineDiff,
    ctx: &ClosureCtx<'_>,
    mode: DiffViewMode,
    sink: &mut RenderSink<'_>,
) {
    let result = &line_diff.result;
    if result.hunks.is_empty() {
        let message = viewer
            .empty_message
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-versioning-diff-empty"), |m| m.get(ctx));
        EmptyState::make()
            .simple()
            .description(message)
            .render_schema(ctx, sink);
        return;
    }
    let language = line_diff.language.as_deref();
    let added_label = ctx.sdui("sdui-versioning-diff-added");
    let removed_label = ctx.sdui("sdui-versioning-diff-removed");
    let labels = LineSrLabels {
        added: &added_label,
        removed: &removed_label,
    };
    view! {
        <div class="kxed-diff-lines-wrap" dir="ltr" data-diff-language={language} data-diff-view={mode.token()}>
            <table class="kxed-diff-lines">
                <tbody>
                    {Lazy::new(|s| {
                        for hunk in &result.hunks {
                            render_hunk_header(hunk, mode, ctx, s);
                            match mode {
                                DiffViewMode::Unified => render_unified_hunk(hunk, labels, s),
                                DiffViewMode::Split => render_split_hunk(hunk, labels, s),
                            }
                        }
                    })}
                </tbody>
            </table>
        </div>
    }
    .render_to(sink);
}

#[derive(Clone, Copy)]
struct LineSrLabels<'a> {
    added: &'a str,
    removed: &'a str,
}

impl<'a> LineSrLabels<'a> {
    const fn for_kind(self, kind: LineDiffKind) -> Option<&'a str> {
        match kind {
            LineDiffKind::Added => Some(self.added),
            LineDiffKind::Removed => Some(self.removed),
            LineDiffKind::Context => None,
        }
    }
}

fn render_hunk_header(
    hunk: &DiffHunk,
    mode: DiffViewMode,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let cols = match mode {
        DiffViewMode::Unified => "4",
        DiffViewMode::Split => "6",
    };
    let header = format!(
        "@@ -{},{} +{},{} @@",
        hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
    );
    let collapsed = (hunk.collapsed_before > 0).then(|| {
        ctx.sdui_with(
            "sdui-versioning-diff-collapsed",
            &[("count", MessageArg::Number(hunk.collapsed_before as f64))],
        )
    });
    view! {
        <tr class="kxed-diff-hunk-header">
            <td colspan={cols}>
                <span>{&header}</span>
                @if let Some(ref collapsed) = collapsed {
                    <span>{" · "}</span>
                    <span>{collapsed}</span>
                }
            </td>
        </tr>
    }
    .render_to(sink);
}

fn render_unified_hunk(hunk: &DiffHunk, labels: LineSrLabels<'_>, sink: &mut RenderSink<'_>) {
    for line in &hunk.lines {
        let (row_class, sign) = line_presentation(line.kind);
        let sr_label = labels.for_kind(line.kind);
        let old_num = line.old_line.map_or_else(String::new, |n| n.to_string());
        let new_num = line.new_line.map_or_else(String::new, |n| n.to_string());
        view! {
            <tr class={row_class}>
                <td class="kxed-diff-line-num">{&old_num}</td>
                <td class="kxed-diff-line-num">{&new_num}</td>
                <td class="kxed-diff-line-sign">
                    <span aria-hidden="true">{sign}</span>
                    @if let Some(sr_label) = sr_label {
                        <span class="kxed-sr-only">{sr_label}</span>
                    }
                </td>
                <td class="kxed-diff-line-code">{&line.text}</td>
            </tr>
        }
        .render_to(sink);
    }
}

fn render_split_hunk(hunk: &DiffHunk, labels: LineSrLabels<'_>, sink: &mut RenderSink<'_>) {
    for row in split_diff_rows(&hunk.lines) {
        view! {
            <tr>
                {Lazy::new(|s| render_split_cell(row.left.as_ref(), false, labels, s))}
                {Lazy::new(|s| render_split_cell(row.right.as_ref(), true, labels, s))}
            </tr>
        }
        .render_to(sink);
    }
}

fn render_split_cell(
    line: Option<&DiffLine>,
    is_right: bool,
    labels: LineSrLabels<'_>,
    sink: &mut RenderSink<'_>,
) {
    let sep = if is_right { " kxed-diff-split-sep" } else { "" };
    let Some(line) = line else {
        let num_class = format!("kxed-diff-line-num{sep}");
        view! {
            <td class={&num_class}></td>
            <td class="kxed-diff-line-sign"></td>
            <td class="kxed-diff-line-code"></td>
        }
        .render_to(sink);
        return;
    };
    let (kind_class, sign) = line_presentation(line.kind);
    let sr_label = labels.for_kind(line.kind);
    let num = if is_right {
        line.new_line
    } else {
        line.old_line
    }
    .map_or_else(String::new, |n| n.to_string());
    let num_class = format!("kxed-diff-line-num {kind_class}{sep}");
    let sign_class = format!("kxed-diff-line-sign {kind_class}");
    let code_class = format!("kxed-diff-line-code {kind_class}");
    view! {
        <td class={&num_class}>{&num}</td>
        <td class={&sign_class}>
            <span aria-hidden="true">{sign}</span>
            @if let Some(sr_label) = sr_label {
                <span class="kxed-sr-only">{sr_label}</span>
            }
        </td>
        <td class={&code_class}>{&line.text}</td>
    }
    .render_to(sink);
}

const fn line_presentation(kind: LineDiffKind) -> (&'static str, &'static str) {
    match kind {
        LineDiffKind::Added => ("kxed-diff-line-added", "+"),
        LineDiffKind::Removed => ("kxed-diff-line-removed", "-"),
        LineDiffKind::Context => ("kxed-diff-line-context", " "),
    }
}
