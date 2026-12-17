use super::filter::build;
use kxed_runtime::procedure::{FilterValue, ListInput};

fn input(filters: impl IntoIterator<Item = (&'static str, FilterValue)>) -> ListInput {
    ListInput {
        filters: filters
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
        ..ListInput::default()
    }
}

fn text(value: &str) -> FilterValue {
    FilterValue::Text(value.to_owned())
}

#[test]
fn default_and_operations_kind_hide_only_permission_decisions() {
    for kind in [None, Some("operations")] {
        let list = input(kind.map(|kind| ("kind", text(kind))));
        let filter = build(&list, None, &[]).unwrap();
        assert_eq!(filter.kind, None);
        assert_eq!(filter.exclude_kinds, ["authz_decision"]);
    }
    let all = build(&input([("kind", text("all"))]), None, &[]).unwrap();
    assert!(all.kind.is_none() && all.exclude_kinds.is_empty());
    let denied = build(&input([("kind", text("denied"))]), None, &[]).unwrap();
    assert_eq!(denied.kind.as_deref(), Some("denied"));
    assert!(denied.exclude_kinds.is_empty());
}

#[test]
fn search_box_text_and_multi_select_actions_reach_the_filter() {
    let mut list = input([(
        "action",
        FilterValue::Many(vec![
            "edge_granted".to_owned(),
            " ".to_owned(),
            "edge_revoked".to_owned(),
        ]),
    )]);
    list.search = Some("  gw_orders ".to_owned());
    let filter = build(&list, None, &[]).unwrap();
    assert_eq!(filter.search.as_deref(), Some("gw_orders"));
    assert_eq!(filter.actions, ["edge_granted", "edge_revoked"]);

    list.search = Some("   ".to_owned());
    assert_eq!(build(&list, None, &[]).unwrap().search, None);
}

#[test]
fn secondary_filters_stay_usable_from_url_parameters() {
    let list = input([
        ("actor_id", text("employee:42")),
        ("request_id", text("req-1")),
        ("subject_id", text("7")),
    ]);
    let filter = build(&list, None, &[]).unwrap();
    assert_eq!(filter.request_id.as_deref(), Some("req-1"));
    assert_eq!(filter.subject_id.as_deref(), Some("7"));
    assert_eq!(filter.actors.len(), 2);
}
