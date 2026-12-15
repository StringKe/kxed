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
    };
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
    let (html, _) = row.render_schema_with_assets(&ctx);
    assert!(html.contains("folded_modal"), "{html}");
    assert_eq!(modal_renders.load(Ordering::SeqCst), 1);
}
