use crate::sdui::table::query::{
    DEFAULT_PER_PAGE, MAX_PER_PAGE, MAX_SEARCH_CHARS, SortDirection, TableQuery, TableSort,
};
use serde_json::json;

#[test]
fn search_terms_are_cut_to_the_character_limit() {
    let long = "搜".repeat(MAX_SEARCH_CHARS + 50);
    let query = TableQuery::new()
        .with_search(long.clone())
        .with_column_search("email", long);
    assert_eq!(query.search().chars().count(), MAX_SEARCH_CHARS);
    assert_eq!(
        query
            .column_search("email")
            .map(|text| text.chars().count()),
        Some(MAX_SEARCH_CHARS)
    );
    assert_eq!(TableQuery::new().with_search("short").search(), "short");
}

#[test]
fn offset_counts_from_zero_while_pages_count_from_one() {
    let query = TableQuery::new().with_per_page(20);
    assert_eq!(query.page(), 1);
    assert_eq!(query.offset(), 0);
    assert_eq!(query.clone().with_page(2).offset(), 20);
    assert_eq!(query.clone().with_page(3).offset(), 40);
    assert_eq!(TableQuery::new().with_per_page(1).with_page(7).offset(), 6);
}

#[test]
fn sorting_another_column_restarts_at_ascending() {
    let mut query = TableQuery::new();
    query.toggle_sort("name");
    query.toggle_sort("name");
    query.toggle_sort("email");
    assert_eq!(query.sort(), Some(&TableSort::ascending("email")));
}

#[test]
fn every_result_changing_update_resets_the_page() {
    let base = TableQuery::new().with_page(5);
    let mut query = base.clone();
    query.set_search("ada");
    assert_eq!(query.page(), 1);

    let mut query = base.clone();
    query.set_filter("status", json!("open"));
    assert_eq!(query.page(), 1);

    let mut query = base.clone();
    query.set_filter("status", json!("open"));
    query.set_page(5);
    query.clear_filter("status");
    assert_eq!(query.page(), 1);

    let mut query = base.clone();
    query.toggle_sort("name");
    assert_eq!(query.page(), 1);

    let mut query = base;
    query.set_per_page(10);
    assert_eq!(query.page(), 1);
}

#[test]
fn page_and_per_page_stay_inside_their_bounds() {
    let mut query = TableQuery::new();
    query.set_page(0);
    assert_eq!(query.page(), 1);
    assert_eq!(query.offset(), 0);
    query.set_per_page(0);
    assert_eq!(query.per_page(), 1);
    query.set_per_page(MAX_PER_PAGE + 500);
    assert_eq!(query.per_page(), MAX_PER_PAGE);
    assert_eq!(TableQuery::new().per_page(), DEFAULT_PER_PAGE);
}

#[test]
fn blank_filter_values_clear_the_filter() {
    let mut query = TableQuery::new().with_filter("status", json!("open"));
    query.set_filter("status", json!(""));
    assert_eq!(query.filter("status"), None);

    let mut query = TableQuery::new().with_filter("tags", json!(["a"]));
    query.set_filter("tags", json!([]));
    assert_eq!(query.filter("tags"), None);

    let mut query = TableQuery::new().with_filter("owner", json!("ada"));
    query.set_filter("owner", json!(null));
    assert!(query.filters().is_empty());
}

#[test]
fn directions_round_trip_through_their_wire_names() {
    assert_eq!(SortDirection::parse("asc"), Some(SortDirection::Ascending));
    assert_eq!(
        SortDirection::parse("DESC"),
        Some(SortDirection::Descending)
    );
    assert_eq!(SortDirection::parse("sideways"), None);
    assert_eq!(SortDirection::Ascending.as_str(), "asc");
    assert_eq!(
        SortDirection::Ascending.reversed(),
        SortDirection::Descending
    );
    assert_eq!(SortDirection::Descending.aria_sort(), "descending");
}

#[test]
fn batch_values_keep_first_seen_order_and_stop_at_the_first_overflow() {
    use crate::sdui::table::{FilterValueErrorKind, parse_batch_items};

    let alphabet = ["", " 甲", "乙 ", "甲\t", "a", "A", "乙", "\u{2003}"];
    for separator in [",", "，", "\n", "\r\n"] {
        for index in 0..alphabet.len().pow(3) {
            let count = alphabet.len();
            let inputs = [index, index / count, index / count.pow(2)].map(|n| alphabet[n % count]);
            let mut unique = Vec::new();
            for part in inputs.map(str::trim) {
                if !part.is_empty() && !unique.contains(&part) {
                    unique.push(part);
                }
            }
            let text = inputs.join(separator);
            let query = TableQuery::new()
                .with_filter("list", json!(inputs))
                .with_filter("raw", json!(text));
            assert_eq!(query.filter_strings("list"), unique);
            for max in [0, 1, 2, 3, usize::MAX] {
                let parsed = parse_batch_items(&text, max);
                if unique.len() <= max {
                    assert_eq!(parsed.as_ref().unwrap(), &unique);
                } else {
                    assert_eq!(parsed, Err(max + 1));
                }
                for key in ["raw", "list"] {
                    let result = query.filter_batch(key, max);
                    if let Err(error) = &result {
                        assert_eq!(error.key, key);
                        assert_eq!(
                            error.kind,
                            FilterValueErrorKind::TooManyItems {
                                actual: max + 1,
                                max,
                            }
                        );
                    }
                    assert_eq!(result.ok().as_ref(), parsed.as_ref().ok());
                }
            }
        }
    }
}

#[test]
fn batch_values_keep_the_first_occurrence_across_small_and_large_lists() {
    use crate::sdui::table::parse_batch_items;

    for count in 1..=40 {
        let expected: Vec<_> = (0..count).map(|i| i.to_string()).collect();
        let mut values: Vec<_> = (0..count).map(|i| json!(i)).collect();
        for i in (0..count).rev() {
            values.push(json!(format!(" {i} ")));
        }
        let query = TableQuery::new().with_filter("list", json!(values));
        let text = [expected.join(","), expected.join("，")].join("\n");
        assert_eq!(query.filter_strings("list"), expected);
        for limit in 0..=count {
            let result = parse_batch_items(&text, limit);
            let list = query.filter_batch("list", limit);
            assert_eq!(list.as_ref().ok(), result.as_ref().ok());
            if limit < count {
                assert_eq!(result, Err(limit + 1));
            } else {
                assert_eq!(result.as_ref().unwrap(), &expected);
            }
        }
    }
}

#[test]
fn scalar_filters_preserve_json_types_and_numeric_boundaries() {
    let mixed = json!(["a,b", " a,b ", 42, true, ["42", null, "c"], null, {"a":1}]);
    let query = TableQuery::new().with_filter("list", mixed);
    assert_eq!(
        query.filter_strings("list"),
        ["a,b", "42", "true", "42, c", r#"{"a":1}"#]
    );
    assert_eq!(
        query.filter_batch("list", 6).unwrap(),
        ["a", "b", "42", "true", "c", r#"{"a":1}"#]
    );
    for n in [i64::MIN, -1, 0, 1, i64::MAX] {
        for value in [json!(n), json!(format!(" {n}\t"))] {
            let query = TableQuery::new().with_filter("n", value);
            assert_eq!(query.filter_i64("n").unwrap(), Some(n));
            assert_eq!(query.filter_u64("n").ok().flatten(), u64::try_from(n).ok());
            assert_eq!(
                query.filter_bool("n"),
                match n {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                }
            );
        }
    }
    for text in ["NaN", "inF", "1e1000", "-infinity", "1.2.3"] {
        assert!(
            TableQuery::new()
                .with_filter("f", json!(text))
                .filter_f64("f")
                .is_err()
        );
    }
    for (value, expected) in [(" trUE ", true), ("False", false)] {
        assert_eq!(
            TableQuery::new()
                .with_filter("b", json!(value))
                .filter_bool("b"),
            Some(expected)
        );
    }
}
