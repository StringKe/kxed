use super::support::update;
use crate::sdui::list::ListState;
use crate::sdui::table::records::MemoryRecords;
use crate::sdui::table::state::TableEvent;
use crate::sdui::table::{
    FilterOption, FilterState, LightFilter, QueryFilter, SelectFilter, FILTER_SUBMIT,
};
use crate::sdui::{ComponentEvent, ComponentOperation};
use serde_json::{json, Value};
use std::sync::Arc;

fn status() -> SelectFilter {
    SelectFilter::make("status").label("Status").options([
        FilterOption::new("open", "Open"),
        FilterOption::new("closed", "Closed"),
    ])
}

fn feed(query: Option<&str>) -> (FilterState, QueryFilter) {
    let state = FilterState::new("feed");
    let capabilities = QueryFilter::make(&state).filter(status()).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/feed", query);
    let form = QueryFilter::make(&state)
        .filter(status())
        .visible_filter_count(1);
    (state, form)
}

fn submit() -> ComponentEvent {
    ComponentEvent {
        target: "$table.feed.$filters".to_string(),
        payload: json!({"params": [FILTER_SUBMIT]}),
        operation: ComponentOperation::Call {
            params: vec![json!(FILTER_SUBMIT)],
            metadata: Value::Null,
        },
    }
}

#[test]
fn a_standalone_query_form_binds_drafts_without_a_table() {
    let (_, form) = feed(Some("feed_f_status=open"));
    let html = form.render_to_string();

    assert!(!html.contains("<select"), "{html}");
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("data-livecell-key=\"query-filter:feed\""));
    assert!(html.contains("data-livecell-model=\"field:$table.feed.draft_status\""));
    assert!(
        html.contains("aria-selected=\"true\" data-kxed-label=\"Open\" data-kxed-value=\"open\"")
    );
    assert!(
        !html.contains("data-livecell-update"),
        "筛选项不超过可见数时没有展开按钮"
    );
}

#[test]
fn a_multiple_select_filter_collapses_into_a_checklist_trigger() {
    let state = FilterState::new("feed");
    let multi = || status().multiple();
    let capabilities = QueryFilter::make(&state).filter(multi()).capabilities();
    let mut state = state.declare(capabilities);
    state.read_location("/feed", Some("feed_f_status=open"));
    let html = QueryFilter::make(&state)
        .filter(multi())
        .render_to_string();
    assert!(!html.contains("multiple"), "{html}");
    assert!(!html.contains("<select"), "{html}");
    assert_eq!(html.matches("type=\"checkbox\"").count(), 2);
    assert_eq!(
        html.matches("data-livecell-model=\"field:$table.feed.draft_status\"")
            .count(),
        2
    );
    assert!(html.contains("checked data-livecell-debounce"), "{html}");
    let trigger = &html[html.find("kxed-select-trigger").unwrap()..];
    assert!(
        trigger[..trigger.find("</button>").unwrap()].contains(">Open"),
        "{html}"
    );
}

#[tokio::test]
async fn submitting_a_standalone_form_moves_the_filter_into_the_shared_url() {
    let (mut state, _) = feed(Some("page=2&feed_f_status=open"));
    let draft = update("field:$table.feed.draft_status", json!("closed"));
    assert_eq!(state.apply_event(&draft), TableEvent::Unchanged);
    assert_eq!(state.apply_event(&submit()), TableEvent::Reload);
    assert_eq!(state.url(), "/feed?page=2&feed_f_status=closed");

    let capabilities = QueryFilter::make(&state).filter(status()).capabilities();
    let mut list = ListState::new("feed", Arc::new(MemoryRecords::new([]))).declare(capabilities);
    list.read_location("/feed", state.url().split_once('?').map(|(_, query)| query));
    assert_eq!(
        list.query().filter("status"),
        Some(&json!("closed")),
        "同名 List 从同一个地址解出同一组筛选"
    );
}

#[test]
fn events_for_another_name_are_ignored() {
    let (mut state, _) = feed(None);
    let draft = update("field:$table.users.draft_status", json!("closed"));
    assert_eq!(state.apply_event(&draft), TableEvent::Ignored);
}

#[test]
fn a_standalone_light_filter_shows_the_applied_value() {
    let (state, _) = feed(Some("feed_f_status=closed"));
    let html = super::support::strip_kx_anchors(
        &LightFilter::make(&state)
            .filter(status())
            .render_to_string(),
    );

    assert!(html.contains("data-livecell-key=\"light-filter:feed\""));
    assert!(html.contains("<span class=\"kxed-light-filter-value\">Closed</span>"));
    assert!(html.contains("aria-label=\"Clear Status\" data-livecell-navigate=\"\" href=\"/feed\""));
}
