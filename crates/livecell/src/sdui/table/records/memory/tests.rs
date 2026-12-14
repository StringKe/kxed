use super::MemoryRecords;
use crate::sdui::table::query::{
    FilterCondition, FilterMatch, FilterOp, TableCapabilities, TableQuery,
};
use crate::sdui::table::records::RecordSource;
use serde_json::json;

fn sample_rows() -> Vec<serde_json::Value> {
    vec![
        json!({
            "id": 1,
            "name": "Alpha-One",
            "status": "new",
            "score": 10,
            "tag": "vip",
            "created_at": "2026-12-10T08:00:00Z",
        }),
        json!({
            "id": 2,
            "name": "Alpha-Two",
            "status": "paid",
            "score": 25.5,
            "tag": null,
            "created_at": "2026-12-15T23:59:59Z",
        }),
        json!({
            "id": 3,
            "name": "Beta-Three",
            "status": "shipped",
            "score": 50,
            "created_at": "2026-12-16",
        }),
    ]
}

fn ids(page: &crate::sdui::table::records::RecordPage) -> Vec<String> {
    page.records().iter().map(|r| r.key().to_owned()).collect()
}

#[tokio::test]
async fn flat_suffixes_filter_dates_numbers_prefixes_contains_ne_and_null() {
    let source = MemoryRecords::new(sample_rows());

    let rfc_and_date = source
        .load(
            &TableQuery::new()
                .with_filter("created_at_from", json!("2026-12-15"))
                .with_filter("created_at_to", json!("2026-12-16T00:00:00Z")),
        )
        .await
        .unwrap();
    assert_eq!(ids(&rfc_and_date), ["2", "3"]);

    let day_only = source
        .load(
            &TableQuery::new()
                .with_filter("created_at_from", json!("2026-12-15"))
                .with_filter("created_at_to", json!("2026-12-15")),
        )
        .await
        .unwrap();
    assert_eq!(ids(&day_only), ["2"]);

    let min_max = source
        .load(
            &TableQuery::new()
                .with_filter("score_min", json!("10"))
                .with_filter("score_max", json!(25.5)),
        )
        .await
        .unwrap();
    assert_eq!(ids(&min_max), ["1", "2"]);

    let prefix_ne = source
        .load(
            &TableQuery::new()
                .with_filter("name_prefix", json!("alpha-"))
                .with_filter("status_ne", json!("new")),
        )
        .await
        .unwrap();
    assert_eq!(ids(&prefix_ne), ["2"]);

    let contains_ci = source
        .load(&TableQuery::new().with_filter("name_contains", json!("THREE")))
        .await
        .unwrap();
    assert_eq!(ids(&contains_ci), ["3"]);

    let is_null = source
        .load(&TableQuery::new().with_filter("tag_null", json!(true)))
        .await
        .unwrap();
    assert_eq!(ids(&is_null), ["2", "3"]);

    let not_null = source
        .load(&TableQuery::new().with_filter("tag_null", json!(false)))
        .await
        .unwrap();
    assert_eq!(ids(&not_null), ["1"]);
}

#[tokio::test]
async fn advanced_conditions_respect_all_ops_match_mode_and_capabilities() {
    let source = MemoryRecords::new(sample_rows());

    let between = source
        .load(
            &TableQuery::new()
                .with_condition(FilterCondition::between("score", json!(10), json!(30)))
                .with_condition(FilterCondition::not_in_values("status", ["shipped"])),
        )
        .await
        .unwrap();
    assert_eq!(ids(&between), ["1", "2"]);

    let or_query = source
        .load(
            &TableQuery::new()
                .with_filter_match(FilterMatch::Any)
                .with_condition(FilterCondition::eq("status", json!("new")))
                .with_condition(FilterCondition::gt("score", json!(40))),
        )
        .await
        .unwrap();
    assert_eq!(ids(&or_query), ["1", "3"]);

    let null_checks = source
        .load(&TableQuery::new().with_condition(FilterCondition::is_not_null("tag")))
        .await
        .unwrap();
    assert_eq!(ids(&null_checks), ["1"]);

    let caps = TableCapabilities::new()
        .advanced_filter("status", [FilterOp::Eq])
        .with_allow_filter_or(false)
        .with_max_filter_conditions(1);

    let guarded = source
        .load(
            &TableQuery::new()
                .with_capabilities(caps)
                .with_filter_match(FilterMatch::Any)
                .with_condition(FilterCondition::eq("status", json!("new")))
                .with_condition(FilterCondition::contains("name", json!("Beta"))),
        )
        .await
        .unwrap();
    assert_eq!(ids(&guarded), ["1"]);
}
