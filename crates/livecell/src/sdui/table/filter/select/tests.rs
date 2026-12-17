use super::*;
use crate::sdui::table::{MemoryRecords, TableState};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn select_filter_deduplicates_static_and_async_options_by_value() {
    let filter = SelectFilter::make("status").options([
        FilterOption::new("open", "Open Old"),
        FilterOption::new("closed", "Closed"),
        FilterOption::new("open", "Open Static"),
    ]);
    #[cfg(feature = "fly")]
    let filter = filter.options_async(|_| async { Ok(Vec::new()) });

    let state = json!({
        "$async_filter_options": {
            "status": [
                { "value": "open", "label": "Open Async" },
                { "value": "pending", "label": "Pending Async" }
            ]
        }
    });
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    let table_state = TableState::new("items", MemoryRecords::new([]));
    let prepared = PreparedFilter::new(&table_state, ctx, vec!["status".to_owned()]);
    let resolved = filter.resolved_options(&prepared);
    #[cfg(feature = "fly")]
    assert_eq!(
        resolved,
        vec![
            ("open".to_owned(), "Open Async".to_owned()),
            ("closed".to_owned(), "Closed".to_owned()),
            ("pending".to_owned(), "Pending Async".to_owned()),
        ]
    );
    #[cfg(not(feature = "fly"))]
    assert_eq!(
        resolved,
        vec![
            ("open".to_owned(), "Open Static".to_owned()),
            ("closed".to_owned(), "Closed".to_owned()),
        ]
    );
}

#[test]
fn select_filter_disallow_empty_omits_blank_option_and_take_filter_preserves_page() {
    use crate::sdui::render_to_string;
    use crate::sdui::table::TableQuery;

    let filter = SelectFilter::make("period").without_empty().options([
        FilterOption::new("today", "今日"),
        FilterOption::new("d7", "近 7 天"),
    ]);
    let state = json!({});
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    let table_state = TableState::new("report", MemoryRecords::new([]))
        .with_defaults(TableQuery::new().with_filter("period", json!("today")));
    let prepared = PreparedFilter::new(&table_state, ctx, vec!["period".to_owned()]);
    let html = render_to_string(|sink| filter.control(&prepared, sink));
    assert!(
        !html.contains("value=\"\""),
        "empty option must be omitted: {html}"
    );
    assert!(html.contains("今日") && html.contains("近 7 天"), "{html}");

    let mut q = TableQuery::new()
        .with_filter("pending_publish", json!("1"))
        .with_page(3);
    assert_eq!(q.page(), 3);
    let without = q.without_filter("pending_publish");
    assert_eq!(without.page(), 3);
    assert!(without.filter("pending_publish").is_none());
    assert_eq!(q.take_filter("pending_publish"), Some(json!("1")));
    assert_eq!(q.page(), 3);
}

#[test]
fn multiple_select_filter_trigger_is_a_combobox_owning_its_popup() {
    use crate::sdui::render_to_string;

    let filter = SelectFilter::make("status")
        .multiple()
        .options([FilterOption::new("open", "Open")]);
    let state = json!({});
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    let table_state = TableState::new("report", MemoryRecords::new([]));
    let prepared = PreparedFilter::new(&table_state, ctx, vec!["status".to_owned()]);
    let html = render_to_string(|sink| filter.control(&prepared, sink));
    for needle in [
        "role=\"combobox\"",
        "aria-haspopup=\"listbox\"",
        "aria-expanded=\"false\"",
        "tabindex=\"0\"",
    ] {
        assert!(html.contains(needle), "missing {needle}: {html}");
    }
    assert!(
        !html.contains("<button"),
        "trigger must not be a button: {html}"
    );
    let controls = html
        .split("aria-controls=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("aria-controls");
    assert!(html.contains(&format!("id=\"{controls}\"")), "{html}");
}

fn render_searchable(filter: &SelectFilter, drafting: bool) -> (String, TableState) {
    use crate::sdui::render_to_string;
    use crate::sdui::table::TableQuery;

    let state = json!({});
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    let table_state = TableState::new("items", MemoryRecords::new([]))
        .with_defaults(TableQuery::new().with_filter("status", json!("open")));
    let mut prepared = PreparedFilter::new(&table_state, ctx, vec!["status".to_owned()]);
    if drafting {
        prepared = prepared.drafting();
    }
    let html = render_to_string(|sink| filter.control(&prepared, sink));
    (html, table_state)
}

#[test]
fn searchable_single_select_filter_can_clear_back_to_all() {
    let options = [
        FilterOption::new("open", "Open"),
        FilterOption::new("closed", "Closed"),
    ];
    let (live, state) = render_searchable(
        &SelectFilter::make("status")
            .searchable()
            .options(options.clone()),
        false,
    );
    assert!(live.contains("kxed-select-clear"), "{live}");
    assert!(live.contains(&state.filter_path("status")), "{live}");

    let (draft, state) = render_searchable(
        &SelectFilter::make("status")
            .searchable()
            .options(options.clone()),
        true,
    );
    assert!(draft.contains("kxed-select-clear"), "{draft}");
    assert!(draft.contains(&state.draft_path("status")), "{draft}");

    let (required, _) = render_searchable(
        &SelectFilter::make("status")
            .searchable()
            .without_empty()
            .options(options.clone()),
        false,
    );
    assert!(!required.contains("kxed-select-clear"), "{required}");

    let (multiple, _) = render_searchable(
        &SelectFilter::make("status")
            .searchable()
            .multiple()
            .options(options),
        false,
    );
    assert!(!multiple.contains("kxed-select-clear"), "{multiple}");
}
