use super::tree::Doc;
use super::{PageRule, PageWarning};

const ATTR: &str = "data-kxed-surface";

/// 与 CSS 的降级一致：auto 不在任何 card、filled、auto 容器里时按 card 渲染，否则按 plain。
fn effective<'a>(doc: &'a Doc, i: usize, declared: &'a str) -> &'a str {
    if declared == "auto" && !surface_ancestors(doc, i).any(|(_, value)| value != "plain") {
        return "card";
    }
    if declared == "auto" {
        return "plain";
    }
    declared
}

/// 弹窗、抽屉与 `<template>` 是独立的一层表面，祖先链到它们为止。
fn surface_ancestors(doc: &Doc, i: usize) -> impl Iterator<Item = (usize, &str)> + '_ {
    doc.ancestors(i)
        .take_while(|&a| !doc.is_overlay(a))
        .filter_map(|a| doc.attr(a, ATTR).map(|value| (a, value)))
}

pub(super) fn check(doc: &Doc, out: &mut Vec<PageWarning>) {
    for i in doc.elements() {
        if doc.attr(i, ATTR) != Some("card") {
            continue;
        }
        let inside_card = surface_ancestors(doc, i)
            .any(|(a, declared)| matches!(effective(doc, a, declared), "card" | "filled"));
        if inside_card {
            out.push(PageWarning::new(
                PageRule::NestedCard,
                "a card sits inside a card or filled container; group its content with Surface::Plain or Surface::Filled instead",
                doc.snippet(i),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::lint::{page_warnings, PageRule};

    fn nested(html: &str) -> usize {
        page_warnings(html)
            .iter()
            .filter(|warning| warning.rule == PageRule::NestedCard)
            .count()
    }

    #[test]
    fn explicit_card_inside_card_filled_or_top_level_auto_is_reported() {
        let card =
            r#"<section data-kxed-surface="card"><div data-kxed-surface="card"></div></section>"#;
        let filled =
            r#"<section data-kxed-surface="filled"><div data-kxed-surface="card"></div></section>"#;
        let auto = r#"<section data-kxed-surface="auto"><div><div data-kxed-surface="card"></div></div></section>"#;
        assert_eq!((nested(card), nested(filled), nested(auto)), (1, 1, 1));
    }

    #[test]
    fn auto_in_auto_and_card_in_plain_are_not_reported() {
        let auto_in_auto =
            r#"<section data-kxed-surface="auto"><div data-kxed-surface="auto"></div></section>"#;
        let card_in_plain =
            r#"<section data-kxed-surface="plain"><div data-kxed-surface="card"></div></section>"#;
        let siblings =
            r#"<div data-kxed-surface="card"></div><div data-kxed-surface="card"></div>"#;
        assert_eq!(
            nested(auto_in_auto) + nested(card_in_plain) + nested(siblings),
            0
        );
    }

    #[test]
    fn card_inside_nested_auto_chain_is_judged_by_the_outer_card() {
        let html = r#"<div data-kxed-surface="auto"><div data-kxed-surface="auto"><div data-kxed-surface="card"></div></div></div>"#;
        assert_eq!(nested(html), 1);
    }

    #[test]
    fn modal_content_starts_a_new_surface() {
        let html = r#"<section data-kxed-surface="card"><div class="kxed-modal"><div data-kxed-surface="card"></div></div></section>"#;
        assert_eq!(nested(html), 0);
    }
}
