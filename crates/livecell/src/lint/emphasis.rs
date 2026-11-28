use super::tree::Doc;
use super::{PageRule, PageWarning};
use std::collections::BTreeMap;

const AREAS: [&str; 10] = [
    "kxed-resource-page-actions",
    "kxed-resource-form-actions",
    "kxed-wizard-actions",
    "kxed-table-toolbar",
    "kxed-table-state-actions",
    "kxed-empty-actions",
    "kxed-action-bar",
    "kxed-modal-footer",
    "kxed-drawer-footer",
    "kxed-table-row-actions",
];
const SECONDARY: [&str; 3] = [
    "kxed-button-outlined",
    "kxed-button-ghost",
    "kxed-button-light",
];

fn is_primary(doc: &Doc, i: usize) -> bool {
    matches!(doc.tag(i), "button" | "a")
        && doc.has_class(i, "kxed-button")
        && doc.has_class(i, "kxed-color-primary")
        && !SECONDARY.iter().any(|class| doc.has_class(i, class))
}

fn is_area(doc: &Doc, i: usize) -> bool {
    doc.tag(i) == "tr" || AREAS.iter().any(|class| doc.has_class(i, class))
}

/// 分步表单的步进区与提交区在同一屏底部，视觉上是一个按钮区。
const FORM_FOOTERS: [&str; 2] = ["kxed-wizard-actions", "kxed-resource-form-actions"];

/// 主按钮的归属：最近的操作区，没有则是所在的弹窗、抽屉、`<template>`，再没有就是整页（0）。
/// 步进区与提交区并到所在的表单，两处各一个主按钮也算同一区里两个。
fn bucket(doc: &Doc, i: usize) -> usize {
    let area = doc
        .ancestors(i)
        .find(|&a| is_area(doc, a) || doc.is_overlay(a))
        .unwrap_or(0);
    if !FORM_FOOTERS.iter().any(|class| doc.has_class(area, class)) {
        return area;
    }
    doc.ancestors(area)
        .find(|&a| doc.has_class(a, "kxed-resource-form") || doc.is_overlay(a))
        .unwrap_or(area)
}

pub(super) fn check(doc: &Doc, out: &mut Vec<PageWarning>) {
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in doc
        .elements()
        .filter(|&i| is_primary(doc, i) && !doc.hidden(i))
    {
        groups.entry(bucket(doc, i)).or_default().push(i);
    }
    for buttons in groups.values().filter(|buttons| buttons.len() > 1) {
        out.push(PageWarning::new(
            PageRule::MultiplePrimary,
            &format!(
                "{} primary buttons share one action area; keep one primary action and render the others as default, outlined or ghost",
                buttons.len()
            ),
            doc.snippet(buttons[1]),
        ));
    }
}

#[cfg(test)]
mod tests {
    use crate::lint::{page_warnings, PageRule};

    const PRIMARY: &str = r#"<button class="kxed-button kxed-color-primary">Save</button>"#;
    const DEFAULT: &str = r#"<button class="kxed-button kxed-color-default">Cancel</button>"#;

    fn count(html: &str) -> usize {
        page_warnings(html)
            .iter()
            .filter(|warning| warning.rule == PageRule::MultiplePrimary)
            .count()
    }

    #[test]
    fn two_primary_buttons_in_one_area_are_reported() {
        let html = format!(r#"<div class="kxed-resource-form-actions">{PRIMARY}{PRIMARY}</div>"#);
        assert_eq!(count(&html), 1);
        assert_eq!(count(&format!("{PRIMARY}{PRIMARY}")), 1);
    }

    #[test]
    fn one_primary_per_area_is_fine() {
        let html = format!(
            r#"<header class="kxed-resource-page-actions">{PRIMARY}{DEFAULT}</header><div class="kxed-resource-form-actions">{PRIMARY}</div>"#
        );
        assert_eq!(count(&html), 0);
    }

    #[test]
    fn wizard_steps_and_form_submit_share_one_area() {
        let footer = |submit: &str| {
            format!(
                r#"<div class="kxed-resource-form"><div class="kxed-wizard"><div class="kxed-wizard-actions">{PRIMARY}</div></div><div class="kxed-resource-form-actions">{submit}{DEFAULT}</div></div>"#
            )
        };
        assert_eq!(count(&footer(PRIMARY)), 1);
        assert_eq!(count(&footer(DEFAULT)), 0);
    }

    #[test]
    fn modal_footer_primary_is_counted_apart_from_the_page() {
        let html = format!(
            r#"{PRIMARY}<div class="kxed-modal"><div class="kxed-modal-footer">{DEFAULT}{PRIMARY}</div></div>"#
        );
        assert_eq!(count(&html), 0);
        let twice = format!(
            r#"<div class="kxed-drawer"><footer class="kxed-drawer-footer">{PRIMARY}{PRIMARY}</footer></div>"#
        );
        assert_eq!(count(&twice), 1);
    }

    #[test]
    fn secondary_variants_hidden_buttons_and_table_rows_are_not_primary() {
        let outlined =
            r#"<button class="kxed-button kxed-color-primary kxed-button-outlined">A</button>"#;
        let hidden = format!(r#"<div hidden>{PRIMARY}</div>"#);
        let rows = format!("<table><tr><td>{PRIMARY}</td></tr><tr><td>{PRIMARY}</td></tr></table>");
        assert_eq!(count(&format!("{PRIMARY}{outlined}{hidden}{rows}")), 0);
    }
}
