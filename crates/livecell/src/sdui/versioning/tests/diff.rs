//! 结构化字段 Diff（含脱敏防泄漏）与行级 Unified/Split Diff 算法及渲染测试。

use super::super::{
    DiffViewMode, DiffViewer, FieldDiff, FieldDiffKind, FieldDiffRow, LineDiff, LineDiffKind,
    LineDiffOptions, compute_line_diff, split_diff_rows,
};
use crate::sdui::{Locale, RenderCtx, RenderSsrExt, SchemaRender};
use serde_json::{Map, json};
use std::collections::BTreeMap;

#[test]
fn structured_field_diff_protects_redacted_values_and_filters_unchanged() {
    let mut before = Map::new();
    before.insert("title".to_owned(), json!("旧标题"));
    before.insert("status".to_owned(), json!("draft"));
    before.insert("legacy".to_owned(), json!("to-drop"));
    before.insert("api_secret".to_owned(), json!("sk-live-super-secret-old"));

    let mut after = Map::new();
    after.insert("title".to_owned(), json!("新标题"));
    after.insert("status".to_owned(), json!("draft"));
    after.insert("region".to_owned(), json!("ap-east"));
    after.insert("api_secret".to_owned(), json!("sk-live-super-secret-new"));

    let labels = BTreeMap::from([
        ("title".to_owned(), "标题".to_owned()),
        ("api_secret".to_owned(), "接口密钥".to_owned()),
    ]);
    let diff = FieldDiff::from_json_objects(&before, &after, &["api_secret".to_owned()], &labels);
    let stats = diff.stats();
    assert_eq!(stats.added, 1);
    assert_eq!(stats.changed, 1);
    assert_eq!(stats.removed, 1);
    assert_eq!(stats.unchanged, 1);
    assert_eq!(stats.redacted, 1);
    assert!(stats.has_changes());

    let redacted_row = diff
        .rows()
        .iter()
        .find(|row| row.field == "api_secret")
        .expect("redacted row exists");
    assert_eq!(redacted_row.kind, FieldDiffKind::Redacted);
    assert!(redacted_row.before.is_none());
    assert!(redacted_row.after.is_none());

    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("diff", 0).with_locale(&zh, None);
    let full_html = page
        .render(
            DiffViewer::fields(diff.clone())
                .base_label("v1")
                .target_label("v2")
                .toggle_changes_action("$diff.toggle"),
        )
        .render_to_string();

    assert!(full_html.contains("data-diff-field=\"status\""));
    assert!(full_html.contains("data-diff-redacted=\"true\""));
    assert!(full_html.contains("已脱敏（隐藏敏感值）"));
    assert!(full_html.contains("+1"));
    assert!(full_html.contains("~1"));
    assert!(full_html.contains("-1"));
    assert!(
        !full_html.contains("sk-live-super-secret-old")
            && !full_html.contains("sk-live-super-secret-new"),
        "脱敏字段绝不能向 HTML 泄漏明文: {full_html}"
    );

    let only_html = page
        .render(DiffViewer::fields(diff).only_changes())
        .render_to_string();
    assert!(!only_html.contains("data-diff-field=\"status\""));
    assert!(only_html.contains("data-diff-field=\"title\""));
    assert!(only_html.contains("data-diff-field=\"api_secret\""));
}

#[test]
fn line_diff_supports_unified_split_context_folding_and_bounded_truncation() {
    let mut old_lines = Vec::new();
    let mut new_lines = Vec::new();
    for i in 1..=20 {
        old_lines.push(format!("line {i}"));
        if i == 10 {
            new_lines.push("line 10 modified".to_owned());
            new_lines.push("line 10 extra".to_owned());
        } else {
            new_lines.push(format!("line {i}"));
        }
    }
    let before = old_lines.join("\n");
    let after = new_lines.join("\n");

    let result = compute_line_diff(
        &before,
        &after,
        LineDiffOptions::new().with_context_lines(2),
    );
    assert!(!result.truncated);
    assert_eq!(result.stats.added, 2);
    assert_eq!(result.stats.removed, 1);
    assert_eq!(result.hunks.len(), 1);
    assert!(result.collapsed_lines > 0);
    assert!(result.hunks[0].collapsed_before > 0);

    let split_rows = split_diff_rows(&result.hunks[0].lines);
    assert!(split_rows.iter().any(|row| {
        row.left
            .as_ref()
            .is_some_and(|l| l.kind == LineDiffKind::Removed && l.text == "line 10")
            && row
                .right
                .as_ref()
                .is_some_and(|r| r.kind == LineDiffKind::Added && r.text == "line 10 modified")
    }));

    let unified_html = crate::sdui::strip_kx_anchors(
        &DiffViewer::make()
            .line_diff(LineDiff::from_result(result.clone()).language("json"))
            .view_mode_action("$diff.mode")
            .render_to_string(),
    );
    assert!(unified_html.contains("dir=\"ltr\""));
    assert!(unified_html.contains("data-diff-view=\"unified\""));
    assert!(unified_html.contains("kxed-diff-line-added"));
    assert!(unified_html.contains("kxed-diff-line-removed"));
    assert!(unified_html.contains("<span class=\"kxed-sr-only\">Added</span>"));
    assert!(unified_html.contains("<span class=\"kxed-sr-only\">Removed</span>"));
    assert!(unified_html.contains("unchanged lines collapsed"));

    let split_html = crate::sdui::strip_kx_anchors(
        &DiffViewer::make()
            .line_diff(LineDiff::from_result(result).mode(DiffViewMode::Split))
            .render_to_string(),
    );
    assert!(split_html.contains("dir=\"ltr\""));
    assert!(split_html.contains("data-diff-view=\"split\""));
    assert!(split_html.contains("kxed-diff-split-sep"));
    assert!(split_html.contains("<span class=\"kxed-sr-only\">Added</span>"));
    assert!(split_html.contains("<span class=\"kxed-sr-only\">Removed</span>"));

    // 超出最大字节数与行数限制时必须安全裁剪（含多字节 UTF-8 字符边界）并展示截断提示。
    let huge_before = "中文配置行\n".repeat(50);
    let huge_after = "中文变更行\n".repeat(50);
    let capped = compute_line_diff(
        &huge_before,
        &huge_after,
        LineDiffOptions::new().with_max_bytes(40).with_max_lines(5),
    );
    assert!(capped.truncated);
    let truncated_html = DiffViewer::make()
        .line_diff(LineDiff::from_result(capped))
        .render_to_string();
    assert!(truncated_html.contains("only part of it is shown"));
}

#[test]
fn empty_diff_renders_localized_empty_state() {
    let diff = FieldDiff::new([FieldDiffRow::unchanged("name", "Name", "same")]);
    let html = DiffViewer::fields(diff).only_changes().render_to_string();
    assert!(html.contains("No visible differences between these versions."));

    let same_lines = DiffViewer::lines("a\nb", "a\nb").render_to_string();
    assert!(same_lines.contains("No visible differences between these versions."));
}
