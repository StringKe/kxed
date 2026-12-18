use super::MemoryRecords;
use crate::sdui::table::query::{FilterValueErrorKind, TableQuery};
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

#[test]
fn typed_filter_value_helpers_parse_and_validate_boundaries() {
    let q = TableQuery::new()
        .with_filter("name", json!("  Alice  "))
        .with_filter("active", json!("true"))
        .with_filter("vip", json!("3"))
        .with_filter("amount_min", json!("100"))
        .with_filter("amount_max", json!("500"))
        .with_filter("accounts", json!("u1, u2，u3\nu2\n"))
        .with_filter("birthday", json!("1995-05-01"))
        .with_filter("reg_from", json!("2026-12-15"))
        .with_filter("reg_to", json!("2026-12-15"));

    assert_eq!(q.filter_str("name"), Some("Alice"));
    assert_eq!(q.filter_bool("active"), Some(true));
    assert_eq!(q.filter_i64("vip").unwrap(), Some(3));
    assert_eq!(
        q.filter_batch("accounts", 10).unwrap(),
        vec!["u1", "u2", "u3"]
    );
    assert_eq!(
        q.filter_batch("accounts", 2).unwrap_err().kind,
        FilterValueErrorKind::TooManyItems { actual: 3, max: 2 }
    );
    assert_eq!(
        q.filter_date("birthday").unwrap().as_deref(),
        Some("1995-05-01")
    );

    let range = q
        .filter_date_range_in_tz("reg", Some("Asia/Dubai"))
        .unwrap()
        .unwrap();
    // Asia/Dubai = UTC+4，2026-12-15 00:00:00+04 == 2026-12-14T20:00:00Z
    assert_eq!(range.start_rfc3339.as_deref(), Some("2026-12-14T20:00:00Z"));
    assert_eq!(
        range.end_exclusive_rfc3339.as_deref(),
        Some("2026-12-15T20:00:00Z")
    );

    let nums = q.filter_number_range_i64("amount").unwrap().unwrap();
    assert_eq!(nums.min, Some(100));
    assert_eq!(nums.max, Some(500));

    let bad_range = TableQuery::new()
        .with_filter("reg_from", json!("2026-12-20"))
        .with_filter("reg_to", json!("2026-12-15"));
    assert_eq!(
        bad_range
            .filter_date_range_in_tz("reg", None)
            .unwrap_err()
            .kind,
        FilterValueErrorKind::InvalidRange
    );
}
