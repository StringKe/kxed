use super::attribute;
use crate::sdui::feedback::{EmptyState, ResultStatus, ResultView, StatusView, ViewState};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::{Closure, RenderOperation, Schema, Viewer};
use serde_json::json;
use std::collections::BTreeMap;

fn view(state: ViewState) -> String {
    StatusView::make(state)
        .content(Schema::new().html(crate::sdui::Html::text("records")))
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
fn not_found_is_a_404_result_distinct_from_empty_and_error() {
    let missing = view(ViewState::NotFound);
    assert_eq!(attribute(&missing, "data-status"), Some("404"));
    assert_eq!(attribute(&missing, "role"), Some("status"));
    assert!(missing.contains("Page not found"), "{missing}");
    assert!(!missing.contains("records"));
    assert_ne!(missing, view(ViewState::Empty));
    assert_ne!(missing, view(ViewState::Error("gone".to_string())));

    let custom = StatusView::make(ViewState::NotFound)
        .not_found(ResultView::not_found().title("Order not found"))
        .render()
        .into_string();
    assert!(custom.contains("Order not found"), "{custom}");

    assert_eq!(
        ViewState::NotFound.result_status(),
        Some(ResultStatus::NotFound)
    );
    assert_eq!(
        ViewState::Forbidden.result_status(),
        Some(ResultStatus::Forbidden)
    );
    assert_eq!(
        ViewState::Error(String::new()).result_status(),
        Some(ResultStatus::Error)
    );
    assert_eq!(ViewState::Empty.result_status(), None);
}

/// 读取失败给出重试出路：按钮在错误结论的操作区里，点击发出声明的动作；未声明时不渲染按钮。
#[test]
fn load_failure_offers_a_retry_action_only_when_declared() {
    let html = StatusView::make(ViewState::Error("Network unavailable".to_string()))
        .retry("reloadOrders")
        .retry_label("Try again")
        .render()
        .into_string();
    let extra = html.find("kxed-result-extra").expect("action area");
    let call = html
        .find("data-livecell-click=\"reloadOrders\"")
        .expect("retry call");
    assert!(extra < call, "{html}");
    assert!(html.contains(">Try again</button>"), "{html}");
    assert!(
        !view(ViewState::Error("Network unavailable".to_string())).contains("kxed-result-extra")
    );
    assert!(!StatusView::make(ViewState::Empty)
        .retry("reloadOrders")
        .render()
        .__rendered()
        .contains("reloadOrders"));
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
        .__rendered()
        .contains("kxed-skeleton"));
}
