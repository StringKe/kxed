use super::attribute;
use crate::feedback::{EmptyState, ResultView, StatusView, ViewState};
use crate::schema::{ClosureCtx, SchemaComponent};
use crate::{Closure, RenderOperation, Schema, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn view(state: ViewState) -> String {
    StatusView::make(state)
        .content(Schema::new().html(crate::Html::text("records")))
        .render()
        .into_string()
}

#[test]
fn four_page_states_render_four_distinct_presentations() {
    let ready = view(ViewState::Ready);
    assert_eq!(ready, "records");

    let loading = view(ViewState::Loading);
    assert!(loading.contains("kxed-skeleton"));
    assert_eq!(attribute(&loading, "aria-busy"), Some("true"));

    let empty = view(ViewState::Empty);
    assert!(empty.contains("kxed-empty"));
    assert!(!empty.contains("role="));

    let error = view(ViewState::Error(
        "Orders are temporarily unavailable.".to_string(),
    ));
    assert_eq!(attribute(&error, "data-status"), Some("error"));
    assert_eq!(attribute(&error, "role"), Some("alert"));
    assert!(error.contains("Orders are temporarily unavailable."));

    let forbidden = view(ViewState::Forbidden);
    assert_eq!(attribute(&forbidden, "data-status"), Some("403"));
    assert!(forbidden.contains("Access denied"));

    let all = [&ready, &loading, &empty, &error, &forbidden];
    for (index, left) in all.iter().enumerate() {
        for right in &all[index + 1..] {
            assert_ne!(left, right);
        }
    }
    assert!(
        !loading.contains("records")
            && !empty.contains("records")
            && !error.contains("records")
            && !forbidden.contains("records")
    );
}

#[test]
fn replacements_take_over_and_state_is_evaluated_at_render_time() {
    let custom = StatusView::make(ViewState::Empty)
        .empty(EmptyState::make().description("No matches for this filter"))
        .render()
        .into_string();
    assert!(custom.contains("No matches for this filter"));
    let replaced = StatusView::make(ViewState::Error("secret detail".to_string()))
        .error(ResultView::server_error())
        .render()
        .into_string();
    assert!(!replaced.contains("secret detail"));
    assert_eq!(attribute(&replaced, "data-status"), Some("500"));

    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let state = json!({"loaded": false});
    let context = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Mount, false);
    let dynamic = StatusView::make(Closure::new(|ctx: &ClosureCtx<'_>| {
        if ctx.get("loaded").and_then(serde_json::Value::as_bool) == Some(true) {
            ViewState::Ready
        } else {
            ViewState::Loading
        }
    }));
    assert!(dynamic
        .render_schema(&context)
        .as_str()
        .contains("kxed-skeleton"));
}
