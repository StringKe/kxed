use crate::sdui::table::query::{
    SortDirection, TableCapabilities, TableGroup, TableQuery, TableSort,
};
use crate::sdui::table::url::TableUrl;
use serde_json::json;

fn declared_url() -> TableUrl {
    TableUrl::new("users").with_capabilities(
        TableCapabilities::new()
            .global_search()
            .sortable(["name"])
            .searchable(["email"])
            .filters(["status", "archived", "min_age", "tags"])
            .groups(["team"]),
    )
}

fn defaults() -> TableQuery {
    TableQuery::new()
        .with_per_page(20)
        .with_filter("status", json!("open"))
        .with_filter("archived", json!(false))
        .with_filter("min_age", json!(0))
        .with_filter("tags", json!(["red"]))
}

#[test]
fn round_trips_search_sort_filters_and_page() {
    let url = declared_url();
    let query = defaults()
        .with_search("ada lovelace")
        .with_sort(TableSort::descending("name"))
        .with_filter("status", json!("closed"))
        .with_page(4);
    let encoded = url.encode("", &query, &defaults());
    assert_eq!(url.decode(&encoded, &defaults()), query);
    assert!(encoded.contains("users_search=ada%20lovelace"));
    assert!(encoded.contains("users_sort=name"));
    assert!(encoded.contains("users_dir=desc"));
    assert!(encoded.contains("users_page=4"));
}

#[test]
fn decodes_plus_as_space_and_takes_the_last_duplicate_key() {
    let url = declared_url();
    let query = url.decode(
        "users_search=ada+lovelace&users_page=2&users_page=5",
        &defaults(),
    );
    assert_eq!(query.search(), "ada lovelace");
    assert_eq!(query.page(), 5);
}

#[test]
fn keeps_unknown_keys_and_other_tables_untouched() {
    let url = declared_url();
    let existing = "tab=members&orders_page=3&users_page=2&users_f_status=closed";
    let encoded = url.encode(existing, &defaults().with_page(7), &defaults());
    assert!(encoded.starts_with("tab=members&orders_page=3"));
    assert!(!encoded.contains("users_f_status=closed"));
    assert_eq!(encoded.matches("users_page=").count(), 1);
    assert!(encoded.contains("users_page=7"));
}

#[test]
fn table_prefixes_keep_two_tables_apart() {
    let users = TableUrl::new("users");
    let orders = TableUrl::new("orders");
    let existing = users.encode("", &TableQuery::new().with_page(2), &TableQuery::new());
    let both = orders.encode(
        &existing,
        &TableQuery::new().with_page(9),
        &TableQuery::new(),
    );
    assert_eq!(users.decode(&both, &TableQuery::new()).page(), 2);
    assert_eq!(orders.decode(&both, &TableQuery::new()).page(), 9);
}

#[test]
fn filter_values_are_decoded_with_the_default_json_shape() {
    let url = declared_url();
    let query = url.decode(
        "users_f_archived=true&users_f_min_age=30&users_f_tags=red,blue&users_f_status=closed",
        &defaults(),
    );
    assert_eq!(query.filter("archived"), Some(&json!(true)));
    assert_eq!(query.filter("min_age"), Some(&json!(30)));
    assert_eq!(query.filter("tags"), Some(&json!(["red", "blue"])));
    assert_eq!(query.filter("status"), Some(&json!("closed")));
}

#[test]
fn unparsable_filter_values_clear_instead_of_changing_shape() {
    let url = declared_url();
    let query = url.decode("users_f_min_age=soon", &defaults());
    assert_eq!(query.filter("min_age"), None);
}

#[test]
fn unrecognised_boolean_filter_values_clear_instead_of_becoming_false() {
    let url = declared_url();
    for raw in ["maybe", "ture"] {
        let query = url.decode(&format!("users_f_archived={raw}"), &defaults());
        assert_eq!(query.filter("archived"), None, "{raw}");
    }
    let query = url.decode("users_f_archived=off", &defaults());
    assert_eq!(query.filter("archived"), Some(&json!(false)));
}

#[test]
fn an_empty_value_clears_a_default_filter_and_survives_the_round_trip() {
    let url = declared_url();
    let mut query = defaults();
    query.clear_filter("status");
    let encoded = url.encode("", &query, &defaults());
    assert!(encoded.contains("users_f_status="));
    let decoded = url.decode(&encoded, &defaults());
    assert_eq!(decoded.filter("status"), None);
    assert_eq!(decoded, query);
}

#[test]
fn values_equal_to_the_defaults_are_left_out_of_the_url() {
    let url = declared_url();
    assert_eq!(url.encode("", &defaults(), &defaults()), "");
    assert_eq!(
        url.encode("tab=members", &defaults(), &defaults()),
        "tab=members"
    );
    assert_eq!(url.decode("", &defaults()), defaults());
}

#[test]
fn separators_inside_values_are_escaped_rather_than_splitting_the_query() {
    let url = declared_url();
    let query = defaults().with_search("a&b=c+d%e");
    let encoded = url.encode("", &query, &defaults());
    assert_eq!(url.decode(&encoded, &defaults()).search(), "a&b=c+d%e");
}

#[test]
fn a_missing_sort_key_leaves_the_default_sort_alone() {
    let url = declared_url();
    let sorted = defaults().with_sort(TableSort::new("name", SortDirection::Descending));
    let kept = url.decode("users_page=2", &sorted);
    assert_eq!(kept.sort(), sorted.sort());
    let cleared = url.decode("users_sort=", &sorted);
    assert_eq!(cleared.sort(), None);
}

#[test]
fn group_column_search_and_column_visibility_round_trip() {
    let url = declared_url();
    let query = defaults()
        .with_group(TableGroup::descending("team"))
        .with_column_search("email", "ada@")
        .with_visible_columns(["name", "email"]);
    let encoded = url.encode("", &query, &defaults());
    assert!(encoded.contains("users_group=team"));
    assert!(encoded.contains("users_group_dir=desc"));
    assert!(encoded.contains("users_s_email=ada%40"));
    assert!(encoded.contains("users_cols=email%2Cname"));
    assert_eq!(url.decode(&encoded, &defaults()), query);
}

#[test]
fn an_empty_column_list_hides_every_toggleable_column() {
    let url = declared_url();
    let hidden = url.decode("users_cols=", &defaults());
    assert_eq!(
        hidden.visible_columns().map(|columns| columns.len()),
        Some(0)
    );
    assert!(!hidden.is_column_visible("name", false));

    let untouched = url.decode("", &defaults());
    assert_eq!(untouched.visible_columns(), None);
    assert!(untouched.is_column_visible("name", false));
    assert!(!untouched.is_column_visible("notes", true));
}

#[test]
fn clearing_a_group_and_a_column_search_survives_the_round_trip() {
    let url = declared_url();
    let grouped = defaults()
        .with_group(TableGroup::ascending("team"))
        .with_column_search("email", "ada");
    let cleared = url.decode("users_group=&users_s_email=", &grouped);
    assert_eq!(cleared.group(), None);
    assert_eq!(cleared.column_search("email"), None);
    assert_eq!(
        url.decode(&url.encode("", &cleared, &grouped), &grouped),
        cleared
    );
}

#[test]
fn column_visibility_does_not_count_as_a_data_change() {
    let base = defaults();
    let toggled = base.clone().with_visible_columns(["name"]);
    assert!(base.has_same_data(&toggled));
    assert_ne!(base, toggled);
    assert!(!base.has_same_data(&base.clone().with_page(4)));
}
