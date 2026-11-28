//! 数组取值：扁平数组展开成 badge，对象数组嵌套成子 `<dl>`。

use super::render;
use crate::sdui::infolist::{ListEntry, RepeatableEntry, TextEntry};
use serde_json::json;

#[test]
fn list_entries_expand_arrays_into_badges_and_fold_the_rest() {
    let html = render(
        json!({"tags": ["alpha", null, "beta", "gamma"], "single": "solo", "none": []}),
        |infolist| {
            infolist
                .entry(ListEntry::make("tags").limit(2))
                .entry(ListEntry::make("single"))
                .entry(ListEntry::make("none").placeholder("--"))
        },
    );

    assert!(html.contains(concat!(
        "<ul class=\"kxed-infolist-list\">",
        "<li class=\"kxed-badge\" data-variant=\"light\">alpha</li>",
        "<li class=\"kxed-badge\" data-variant=\"light\">beta</li>",
        "<li class=\"kxed-badge\" data-variant=\"light\">+1</li>",
        "</ul>"
    )));
    assert!(html.contains("<li class=\"kxed-badge\" data-variant=\"light\">solo</li>"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">--</span>"));
}

#[test]
fn repeatable_entries_evaluate_child_entries_against_each_item() {
    let html = render(
        json!({
            "sku": "OUTER",
            "lines": [{"sku": "A", "qty": 2}, {"sku": "B", "qty": 5}],
            "empty": []
        }),
        |infolist| {
            infolist
                .entry(
                    RepeatableEntry::make("lines")
                        .entry(TextEntry::make("sku"))
                        .entry(TextEntry::make("qty").label("Quantity")),
                )
                .entry(RepeatableEntry::make("empty").placeholder("none"))
        },
    );

    assert_eq!(html.matches("kxed-infolist-repeatable-item").count(), 2);
    assert!(!html.contains("OUTER"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">A</dd>"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">5</dd>"));
    assert!(html.contains("<dt class=\"kxed-infolist-entry-label\">Quantity</dt>"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">none</span>"));
}

#[test]
fn a_table_repeatable_renders_one_row_per_item_under_child_labels() {
    let html = render(
        json!({"lines": [{"sku": "A", "qty": 2}, {"sku": "B", "qty": 5}]}),
        |infolist| {
            infolist.entry(
                RepeatableEntry::make("lines")
                    .table()
                    .entry(TextEntry::make("sku"))
                    .entry(TextEntry::make("qty").label("Quantity")),
            )
        },
    );
    assert!(!html.contains("kxed-infolist-repeatable-item"));
    assert!(
        html.contains("<th class=\"kxed-table-header-cell\" scope=\"col\">Quantity</th>"),
        "{html}"
    );
    assert_eq!(html.matches("<td class=\"kxed-table-cell\"").count(), 4);
    assert!(
        html.contains(
            "<td class=\"kxed-table-cell\" data-label=\"Sku\" data-stack-title=\"\">B</td>"
        ),
        "{html}"
    );
}

/// 窄屏下明细表每行堆叠成卡片：第一列是卡片标题，其余列带列名并排，数量与结存不必横向滚动才看得到。
#[test]
fn a_table_repeatable_stacks_into_cards_on_narrow_screens() {
    let html = render(json!({"lines": [{"sku": "A", "qty": 2}]}), |infolist| {
        infolist.entry(
            RepeatableEntry::make("lines")
                .table()
                .entry(TextEntry::make("sku"))
                .entry(TextEntry::make("qty").label("Quantity")),
        )
    });
    assert!(html.contains("data-stack=\"narrow\""), "{html}");
    assert_eq!(html.matches("data-stack-title").count(), 1, "{html}");
    assert!(
        html.contains("<td class=\"kxed-table-cell\" data-label=\"Quantity\">"),
        "{html}"
    );
}

/// 嵌套的子 entry 以数组项为求值根：外层同名路径不能泄漏进来，子项自己的点路径要能下钻。
#[test]
fn nested_entries_read_the_item_record_not_the_outer_one() {
    let html = render(
        json!({
            "owner": {"name": "outer owner"},
            "shipments": [
                {"code": "S1", "owner": {"name": "inner one"}, "items": ["box", "tape"]},
                {"code": "S2", "items": []}
            ]
        }),
        |infolist| {
            infolist.entry(
                RepeatableEntry::make("shipments")
                    .entry(TextEntry::make("code"))
                    .entry(TextEntry::make("owner.name").placeholder("unassigned"))
                    .entry(ListEntry::make("items").placeholder("empty")),
            )
        },
    );

    assert!(!html.contains("outer owner"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">inner one</dd>"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">unassigned</span>"));
    assert!(html.contains("<li class=\"kxed-badge\" data-variant=\"light\">tape</li>"));
    assert!(html.contains("<span class=\"kxed-infolist-placeholder\">empty</span>"));
    assert_eq!(
        html.matches("<dl class=\"kxed-infolist\" data-kxed-surface=\"auto\">")
            .count(),
        1
    );
    assert_eq!(
        html.matches("<dl class=\"kxed-infolist\" data-kxed-surface=\"plain\">")
            .count(),
        2
    );
}
