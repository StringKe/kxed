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
    for key in ["status", "category", "tier_3"] {
        for count in [0, 1, 4] {
            let html = render_checklist(key, count, 0);
            for needle in [
                "role=\"combobox\"",
                "aria-haspopup=\"listbox\"",
                "aria-expanded=\"false\"",
                "tabindex=\"0\"",
            ] {
                assert!(html.contains(needle), "missing {needle}: {html}");
            }
            assert!(!html.contains("<button"), "{html}");
            for keydown in ["enter", "space", "arrow-down"] {
                assert!(
                    html.contains(&format!("x-on:keydown.{keydown}.prevent=")),
                    "{html}"
                );
            }
            let target = checklist_target(&html);
            assert_eq!(html.matches(&target).count(), 1, "{html}");
            // 非草稿的多选不逐项回传，收起时一次提交。
            assert!(html.contains("data-kxed-commit-on-close="), "{html}");
            assert!(!html.contains("data-livecell-model="), "{html}");
        }
    }
}

#[test]
fn searchable_filter_clear_follows_cardinality_in_live_and_draft_modes() {
    use crate::sdui::render_to_string;
    use crate::sdui::table::TableQuery;

    let state = json!({});
    let errors = BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    for key in ["status", "stage"] {
        for value in ["open", "closed"] {
            for drafting in [true, false] {
                for (multiple, required) in [(false, false), (false, true), (true, false)] {
                    let ctx = ClosureCtx::for_render(
                        &errors,
                        &state,
                        &viewer,
                        crate::sdui::RenderOperation::Direct,
                        false,
                    );
                    let mut filter = SelectFilter::make(key).searchable().options([
                        FilterOption::new("open", "Open"),
                        FilterOption::new("closed", "Closed"),
                    ]);
                    if multiple {
                        filter = filter.multiple();
                    }
                    if required {
                        filter = filter.without_empty();
                    }
                    let initial = if multiple {
                        json!([value])
                    } else {
                        json!(value)
                    };
                    let table_state = TableState::new("items", MemoryRecords::new([]))
                        .with_defaults(TableQuery::new().with_filter(key, initial));
                    let mut prepared = PreparedFilter::new(&table_state, ctx, vec![key.to_owned()]);
                    let target = if drafting {
                        prepared = prepared.drafting();
                        table_state.draft_path(key)
                    } else {
                        table_state.filter_path(key)
                    };
                    let html = render_to_string(|sink| filter.control(&prepared, sink));
                    assert!(html.contains(&target), "{html}");
                    assert_eq!(
                        html.contains("kxed-select-clear"),
                        !required && !multiple,
                        "{key} draft={drafting} required={required} multiple={multiple}"
                    );
                }
            }
        }
    }
}

fn render_checklist(key: &str, count: usize, mask: usize) -> String {
    use crate::sdui::render_to_string;
    use crate::sdui::table::TableQuery;
    let filter = SelectFilter::make(key)
        .multiple()
        .options((0..count).map(|i| FilterOption::new(i.to_string(), format!("Item {i}"))));
    let selected: Vec<_> = (0..count)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| i.to_string())
        .collect();
    let query = TableQuery::new().with_filter(key, json!(selected));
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
    let table_state = TableState::new("report", MemoryRecords::new([])).with_defaults(query);
    let prepared = PreparedFilter::new(&table_state, ctx, vec![key.to_owned()]);
    render_to_string(|sink| filter.control(&prepared, sink))
}

fn checklist_target(html: &str) -> String {
    let controls = html
        .split("aria-controls=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("aria-controls");
    assert!(!controls.is_empty());
    format!("id=\"{controls}\"")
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

#[test]
fn multiple_select_listbox_preserves_native_checked_options() {
    for count in 0..=4 {
        for mask in 0..1 << count {
            let html = render_checklist("status", count, mask);
            let target = checklist_target(&html);
            let panel = html
                .split('<')
                .filter_map(|s| s.split_once('>'))
                .find(|(tag, _)| tag.contains(&target))
                .expect("popup")
                .0;
            assert!(panel.contains("role=\"listbox\""), "{html}");
            assert!(panel.contains("aria-multiselectable=\"true\""), "{html}");
            let options: Vec<_> = html
                .split("<input ")
                .skip(1)
                .map(|s| s.split_once('>').unwrap().0)
                .collect();
            assert_eq!(options.len(), count, "{html}");
            for (i, tag) in options.iter().enumerate() {
                assert!(tag.contains("type=\"checkbox\""), "{tag}");
                assert!(tag.contains("role=\"option\""), "{tag}");
                assert!(tag.contains(&format!("value=\"{i}\"")), "{tag}");
                assert!(!tag.contains("aria-checked="), "{tag}");
                let checked = tag
                    .split_ascii_whitespace()
                    .any(|attr| attr == "checked" || attr.starts_with("checked="));
                assert_eq!(checked, mask & (1 << i) != 0, "mask={mask}: {tag}");
            }
        }
    }
}

#[test]
fn multiple_select_filter_caps_the_inner_list_and_keeps_all_choices() {
    for count in [1usize, 2, 5, 16, 29] {
        for mask in [0, 1, (1 << count) - 1] {
            let html = crate::sdui::strip_kx_anchors(&render_checklist("status", count, mask));
            let target = checklist_target(&html);
            let (_, panel) = html.split_once(&target).expect("popup");
            let (_, contents) = panel.split_once('>').unwrap();
            let (opening, rest) = contents.trim_start().split_once('>').unwrap();
            assert!(opening.starts_with("<div "), "{opening}");
            assert!(opening.contains("kxed-select-checklist"), "{opening}");
            let (list, _) = rest.split_once("</div>").expect("checklist");
            assert_eq!(list.matches("type=\"checkbox\"").count(), count, "{list}");
            let checked = list
                .split("<input ")
                .skip(1)
                .map(|s| s.split_once('>').unwrap().0)
                .filter(|tag| {
                    tag.split_ascii_whitespace()
                        .any(|attr| attr == "checked" || attr.starts_with("checked="))
                })
                .count();
            assert_eq!(checked, mask.count_ones() as usize, "{list}");
        }
    }
}
