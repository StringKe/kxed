use super::*;
use crate::sdui::{Closure, SchemaComponentExt};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[test]
fn folded_row_action_modal_renders_only_once() {
    let modal_renders = Arc::new(AtomicUsize::new(0));
    let mut allowed = BTreeSet::new();
    allowed.insert(Some("emp-1".to_owned()));
    let make_action = |name: &str, counter: Option<Arc<AtomicUsize>>| {
        let mut action = ResourceAction::new(name, ActionScope::Record).configure(|a| {
            if let Some(counter) = counter {
                a.label(name)
                    .modal_heading(Closure::new(move |_| {
                        counter.fetch_add(1, Ordering::SeqCst);
                        "Confirm".to_owned()
                    }))
                    .modal_description("desc")
            } else {
                a.label(name)
            }
        });
        action.kind = super::super::ActionKind::Custom;
        (action, allowed.clone())
    };

    let row = RowActions {
        links: Vec::new,
        actions: vec![
            make_action("a1", None),
            make_action("a2", None),
            make_action("a3", None),
            make_action("folded_modal", Some(modal_renders.clone())),
        ],
        record_links: Vec::new(),
        delete: None,
        key_field: "id",
        namespace: None,
        inline_limit: 2,
    };
    let html = render_row(&row);
    assert!(html.contains("folded_modal"), "{html}");
    assert_eq!(modal_renders.load(Ordering::SeqCst), 1);
}

fn render_row(row: &RowActions) -> String {
    let state = json!({"id": "emp-1"});
    let errors = std::collections::BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    row.render_schema_with_assets(&ctx).0
}

fn colored_row(colors: &[Color], inline_limit: usize) -> RowActions {
    let mut allowed = BTreeSet::new();
    allowed.insert(Some("emp-1".to_owned()));
    let actions = colors
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let name = format!("act{index}");
            let mut action = ResourceAction::new(&name, ActionScope::Record)
                .configure(|a| a.label(&name).color(*color));
            action.kind = super::super::ActionKind::Custom;
            (action, allowed.clone())
        })
        .collect();
    RowActions {
        links: Vec::new,
        actions,
        record_links: Vec::new(),
        delete: Some(RowDelete::new("Row".to_owned(), false, |_: &str| true)),
        key_field: "id",
        namespace: None,
        inline_limit,
    }
}

fn labelled_row(count: usize, inline_limit: usize) -> RowActions {
    colored_row(&vec![Color::Gray; count], inline_limit)
}

/// 删除与其他操作一起按顺序占平铺名额：全部放得下才平铺，否则只平铺前几个，删除收进「More」。
#[test]
fn delete_stays_inline_only_when_every_row_action_fits() {
    let pair = render_row(&labelled_row(1, 2));
    assert!(pair.contains("kxed-row-wide-only"), "{pair}");
    let crowded = render_row(&labelled_row(3, 2));
    assert!(!crowded.contains("kxed-row-wide-only"), "{crowded}");
    assert!(
        crowded.contains("act0") && crowded.contains("act1"),
        "{crowded}"
    );
    let roomy = render_row(&labelled_row(2, 4));
    assert!(roomy.contains("kxed-row-wide-only"), "{roomy}");
}

/// 行里因 `in_more_menu` 已经有「更多」时，删除只在菜单底部出现一次，行尾不再另放一份。
#[test]
fn delete_joins_an_existing_more_menu_instead_of_staying_inline() {
    let mut row = labelled_row(3, 2);
    row.actions[2].0.in_more_menu = true;
    row.actions[1].0.in_more_menu = true;
    let html = render_row(&row);
    assert!(!html.contains("kxed-row-wide-only"), "{html}");
    assert!(!html.contains("kxed-row-narrow-only"), "{html}");
    assert_eq!(html.matches("emp-1:menu").count(), 1, "{html}");
}

/// 「More」里普通项在前、橙色其次、红色在后，删除始终在最后。
#[test]
fn more_menu_orders_normal_then_warning_then_danger_then_delete() {
    let html = render_row(&colored_row(
        &[Color::Danger, Color::Warning, Color::Gray],
        0,
    ));
    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {html}"))
    };
    assert!(at(">act2<") < at(">act1<"), "{html}");
    assert!(at(">act1<") < at(">act0<"), "{html}");
    assert!(at(">act0<") < at("emp-1:menu"), "{html}");
}

#[test]
fn pinned_row_actions_keep_exactly_one_deletion_in_more() {
    for count in 1..=4 {
        for limit in 1..=4 {
            for mask in 0..(1 << count) {
                let mut row = labelled_row(count, limit);
                for (i, (action, _)) in row.actions.iter_mut().enumerate() {
                    action.in_more_menu = (mask & (1 << i)) != 0;
                }
                let html = render_row(&row);
                let inline = mask == 0 && count <= limit;
                assert_eq!(
                    html.contains("kxed-row-wide-only"),
                    inline,
                    "{count}/{limit}/{mask}: {html}"
                );
                assert_eq!(
                    html.contains("kxed-row-narrow-only"),
                    inline,
                    "{count}/{limit}/{mask}: {html}"
                );
                assert_eq!(html.matches("emp-1:menu").count(), 1, "{html}");
            }
        }
    }
}
