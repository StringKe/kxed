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
        layout: RowActionLayout::default(),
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

fn labelled_row(count: usize, layout: RowActionLayout) -> RowActions {
    let mut allowed = BTreeSet::new();
    allowed.insert(Some("emp-1".to_owned()));
    let actions = (0..count)
        .map(|index| {
            let name = format!("act{index}");
            let mut action =
                ResourceAction::new(&name, ActionScope::Record).configure(|a| a.label(&name));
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
        layout,
    }
}

/// 默认阈值下两个动作加删除会把删除收进「More」；`fold_delete_from` 抬高后删除与动作都平铺，同一资源各行布局一致。
#[test]
fn row_action_layout_decides_whether_delete_folds_into_more() {
    let folded = render_row(&labelled_row(2, RowActionLayout::default()));
    assert!(!folded.contains("kxed-row-wide-only"), "{folded}");
    let flat = RowActionLayout {
        inline_limit: 4,
        fold_delete_from: usize::MAX,
    };
    let inline = render_row(&labelled_row(2, flat));
    assert!(inline.contains("kxed-row-wide-only"), "{inline}");
    assert!(
        inline.contains("act0") && inline.contains("act1"),
        "{inline}"
    );
}
