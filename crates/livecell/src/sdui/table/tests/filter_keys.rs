use crate::sdui::table::{
    AdvancedSearch, BatchKey, BatchTextFilter, DateFilter, DateRangeFilter, DateRangeKey,
    FilterKey, FilterKeySet, FilterOption, FilterValueErrorKind, MemoryRecords, NumberRangeFilter,
    NumberRangeKey, SelectFilter, Table, TableFilter, TableQuery, TableState, TernaryFilter,
    TextFilter,
};
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;

const STATUS: FilterKey = FilterKey::new("status");
const KEYWORD: FilterKey = FilterKey::new("keyword");
const IS_VIP: FilterKey = FilterKey::new("is_vip");
const LEVEL: FilterKey = FilterKey::new("level");
const SCORE: FilterKey = FilterKey::new("score");
const TAGS: FilterKey = FilterKey::new("tags");
const BIRTHDAY: FilterKey = FilterKey::new("birthday");
const CREATED_AT: DateRangeKey = DateRangeKey::new("created_at");
const PAID_AT: DateRangeKey = DateRangeKey::new("paid_at");
const AMOUNT: NumberRangeKey = NumberRangeKey::new("amount");
const ACCOUNTS: BatchKey = BatchKey::new("accounts", 3);

fn collect_keys(set: impl FilterKeySet) -> Vec<String> {
    set.expand_keys()
}

#[test]
fn const_keys_are_copy_and_expand_suffixes() {
    let status_copy = STATUS;
    assert_eq!(STATUS, status_copy);
    assert_eq!(STATUS.name(), "status");
    assert_eq!(STATUS.keys(), vec!["status"]);

    let created_copy = CREATED_AT;
    assert_eq!(CREATED_AT, created_copy);
    assert_eq!(CREATED_AT.base(), "created_at");
    assert_eq!(CREATED_AT.from_key(), "created_at_from");
    assert_eq!(CREATED_AT.to_key(), "created_at_to");
    assert_eq!(CREATED_AT.keys(), vec!["created_at_from", "created_at_to"]);

    let amount_copy = AMOUNT;
    assert_eq!(AMOUNT, amount_copy);
    assert_eq!(AMOUNT.base(), "amount");
    assert_eq!(AMOUNT.min_key(), "amount_min");
    assert_eq!(AMOUNT.max_key(), "amount_max");
    assert_eq!(AMOUNT.keys(), vec!["amount_min", "amount_max"]);

    let accounts_copy = ACCOUNTS;
    assert_eq!(ACCOUNTS, accounts_copy);
    assert_eq!(ACCOUNTS.name(), "accounts");
    assert_eq!(ACCOUNTS.max_items(), 3);
    assert_eq!(ACCOUNTS.keys(), vec!["accounts"]);
}

#[test]
fn filter_key_set_supports_strings_typed_keys_slices_arrays_vecs_and_tuples() {
    let arr_ref: &[&str; 2] = &["a", "b"];
    let slice_ref: &[&str] = &["a", "b"];
    assert_eq!(collect_keys("status"), vec!["status"]);
    assert_eq!(collect_keys(String::from("status")), vec!["status"]);
    assert_eq!(collect_keys(["a", "b"]), vec!["a", "b"]);
    assert_eq!(collect_keys(arr_ref), vec!["a", "b"]);
    assert_eq!(collect_keys(slice_ref), vec!["a", "b"]);
    assert_eq!(
        collect_keys(vec![String::from("a"), String::from("b")]),
        vec!["a", "b"]
    );

    let status_ref = &STATUS;
    assert_eq!(collect_keys(STATUS), vec!["status"]);
    assert_eq!(collect_keys(status_ref), vec!["status"]);
    assert_eq!(
        collect_keys(CREATED_AT),
        vec!["created_at_from", "created_at_to"]
    );
    assert_eq!(collect_keys(AMOUNT), vec!["amount_min", "amount_max"]);
    assert_eq!(collect_keys(ACCOUNTS), vec!["accounts"]);

    assert_eq!(
        collect_keys([CREATED_AT, PAID_AT]),
        vec![
            "created_at_from",
            "created_at_to",
            "paid_at_from",
            "paid_at_to"
        ]
    );
    let range_vec = vec![CREATED_AT, CREATED_AT, PAID_AT];
    assert_eq!(
        collect_keys(range_vec.as_slice()),
        vec![
            "created_at_from",
            "created_at_to",
            "paid_at_from",
            "paid_at_to"
        ]
    );
    assert_eq!(
        collect_keys(range_vec),
        vec![
            "created_at_from",
            "created_at_to",
            "paid_at_from",
            "paid_at_to"
        ]
    );
    assert_eq!(
        collect_keys((STATUS, CREATED_AT)),
        vec!["status", "created_at_from", "created_at_to"]
    );
    assert_eq!(
        collect_keys((STATUS, CREATED_AT, AMOUNT, ACCOUNTS)),
        vec![
            "status",
            "created_at_from",
            "created_at_to",
            "amount_min",
            "amount_max",
            "accounts",
        ]
    );
}

#[test]
fn ui_filters_for_key_match_backend_expanded_keys_and_capabilities() {
    let select = SelectFilter::for_key(STATUS).options([FilterOption::plain("open")]);
    let text = TextFilter::for_key(KEYWORD);
    let ternary = TernaryFilter::for_key(IS_VIP);
    let date = DateFilter::for_key(BIRTHDAY);
    let date_range = DateRangeFilter::for_key(CREATED_AT);
    let number_range = NumberRangeFilter::for_key(AMOUNT);
    let batch = BatchTextFilter::for_key(ACCOUNTS);

    assert_eq!(select.keys(), STATUS.expand_keys());
    assert_eq!(text.keys(), KEYWORD.expand_keys());
    assert_eq!(ternary.keys(), IS_VIP.expand_keys());
    assert_eq!(date.keys(), BIRTHDAY.expand_keys());
    assert_eq!(date_range.keys(), CREATED_AT.expand_keys());
    assert_eq!(number_range.keys(), AMOUNT.expand_keys());
    assert_eq!(batch.keys(), ACCOUNTS.expand_keys());
    assert_eq!(batch.max_items_limit(), ACCOUNTS.max_items());

    let state = TableState::new("orders", Arc::new(MemoryRecords::new([])));
    let caps = Table::make(&state)
        .filter(select)
        .filter(text)
        .filter(ternary)
        .filter(date)
        .filter(date_range)
        .filter(number_range)
        .filter(batch)
        .capabilities();

    let expected: BTreeSet<String> = (
        (STATUS, KEYWORD, IS_VIP, BIRTHDAY),
        CREATED_AT,
        AMOUNT,
        ACCOUNTS,
    )
        .expand_keys()
        .into_iter()
        .collect();
    assert_eq!(expected.len(), 9);
    for key in &expected {
        assert!(
            caps.allows_filter(key),
            "missing key in capabilities: {key}"
        );
    }
    assert!(caps.is_off_url_filter(ACCOUNTS.name()));
    assert!(!caps.allows_filter(CREATED_AT.base()));
    assert!(!caps.allows_filter(AMOUNT.base()));

    let adv_caps = Table::make(&state)
        .advanced_search(
            AdvancedSearch::new()
                .filter(SelectFilter::for_key(STATUS))
                .section("交易条件", |s| {
                    s.filter(DateRangeFilter::for_key(CREATED_AT))
                        .filter(NumberRangeFilter::for_key(AMOUNT))
                        .full_width(BatchTextFilter::for_key(ACCOUNTS))
                }),
        )
        .capabilities();
    for key in (STATUS, CREATED_AT, AMOUNT, ACCOUNTS).expand_keys() {
        assert!(adv_caps.allows_filter(&key), "missing advanced key: {key}");
    }
    assert!(adv_caps.is_off_url_filter(ACCOUNTS.name()));
}

#[test]
fn typed_filter_key_readers_cover_values_and_error_boundaries() {
    let empty = TableQuery::new();
    assert_eq!(STATUS.str(&empty), None);
    assert_eq!(STATUS.text(&empty), None);
    assert_eq!(IS_VIP.bool(&empty), None);
    assert_eq!(LEVEL.i64(&empty).unwrap(), None);
    assert_eq!(LEVEL.u64(&empty).unwrap(), None);
    assert_eq!(SCORE.f64(&empty).unwrap(), None);
    assert!(TAGS.strings(&empty).is_empty());
    assert_eq!(BIRTHDAY.date(&empty).unwrap(), None);

    let q = TableQuery::new()
        .with_filter(STATUS.name(), json!("  active  "))
        .with_filter(IS_VIP.name(), json!("1"))
        .with_filter(LEVEL.name(), json!("42"))
        .with_filter(SCORE.name(), json!("98.5"))
        .with_filter(TAGS.name(), json!(["vip", " core ", "vip", ""]))
        .with_filter(BIRTHDAY.name(), json!("2000-02-29"));

    assert_eq!(STATUS.str(&q), Some("active"));
    assert_eq!(STATUS.text(&q).as_deref(), Some("active"));
    assert_eq!(IS_VIP.bool(&q), Some(true));
    assert_eq!(LEVEL.i64(&q).unwrap(), Some(42));
    assert_eq!(LEVEL.u64(&q).unwrap(), Some(42));
    assert_eq!(SCORE.f64(&q).unwrap(), Some(98.5));
    assert_eq!(TAGS.strings(&q), vec!["vip", "core"]);
    assert_eq!(BIRTHDAY.date(&q).unwrap().as_deref(), Some("2000-02-29"));

    let bad = TableQuery::new()
        .with_filter(LEVEL.name(), json!("-5"))
        .with_filter(SCORE.name(), json!("NaN"))
        .with_filter(BIRTHDAY.name(), json!("2026-02-30"));

    assert_eq!(LEVEL.i64(&bad).unwrap(), Some(-5));
    let u64_err = LEVEL.u64(&bad).unwrap_err();
    assert_eq!(u64_err.key, LEVEL.name());
    assert_eq!(u64_err.kind, FilterValueErrorKind::InvalidNumber);

    let f64_err = SCORE.f64(&bad).unwrap_err();
    assert_eq!(f64_err.key, SCORE.name());
    assert_eq!(f64_err.kind, FilterValueErrorKind::InvalidNumber);

    let date_err = BIRTHDAY.date(&bad).unwrap_err();
    assert_eq!(date_err.key, BIRTHDAY.name());
    assert_eq!(date_err.kind, FilterValueErrorKind::InvalidDate);
}

#[test]
fn range_and_batch_keys_validate_ranges_timezones_and_item_limits() {
    let empty = TableQuery::new();
    assert_eq!(CREATED_AT.read(&empty).unwrap(), None);
    assert_eq!(AMOUNT.read_i64(&empty).unwrap(), None);
    assert_eq!(AMOUNT.read_f64(&empty).unwrap(), None);
    assert!(ACCOUNTS.read(&empty).unwrap().is_empty());

    let date_q = TableQuery::new()
        .with_filter(CREATED_AT.from_key(), json!("2026-12-15"))
        .with_filter(CREATED_AT.to_key(), json!("2026-12-15"));
    let utc = CREATED_AT.read(&date_q).unwrap().unwrap();
    assert_eq!(utc.start_rfc3339.as_deref(), Some("2026-12-15T00:00:00Z"));
    assert_eq!(
        utc.end_exclusive_rfc3339.as_deref(),
        Some("2026-12-16T00:00:00Z")
    );
    let dubai = CREATED_AT
        .read_in_tz(&date_q, Some("Asia/Dubai"))
        .unwrap()
        .unwrap();
    assert_eq!(dubai.start_rfc3339.as_deref(), Some("2026-12-14T20:00:00Z"));
    assert_eq!(
        dubai.end_exclusive_rfc3339.as_deref(),
        Some("2026-12-15T20:00:00Z")
    );

    let bad_date_range = TableQuery::new()
        .with_filter(CREATED_AT.from_key(), json!("2026-12-20"))
        .with_filter(CREATED_AT.to_key(), json!("2026-12-15"));
    let err = CREATED_AT.read(&bad_date_range).unwrap_err();
    assert_eq!(err.key, CREATED_AT.base());
    assert_eq!(err.kind, FilterValueErrorKind::InvalidRange);

    let num_q = TableQuery::new()
        .with_filter(AMOUNT.min_key(), json!("10"))
        .with_filter(AMOUNT.max_key(), json!("25"));
    let int_range = AMOUNT.read_i64(&num_q).unwrap().unwrap();
    assert_eq!(int_range.min, Some(10));
    assert_eq!(int_range.max, Some(25));

    let float_q = TableQuery::new().with_filter(AMOUNT.min_key(), json!("10.5"));
    let float_range = AMOUNT.read_f64(&float_q).unwrap().unwrap();
    assert_eq!(float_range.min, Some(10.5));
    assert_eq!(float_range.max, None);

    let bad_num_range = TableQuery::new()
        .with_filter(AMOUNT.min_key(), json!("50"))
        .with_filter(AMOUNT.max_key(), json!("10"));
    let err = AMOUNT.read_i64(&bad_num_range).unwrap_err();
    assert_eq!(err.key, AMOUNT.base());
    assert_eq!(err.kind, FilterValueErrorKind::InvalidRange);

    let ok_batch = TableQuery::new().with_filter(ACCOUNTS.name(), json!("a1, a2，a3\na2\n"));
    assert_eq!(ACCOUNTS.read(&ok_batch).unwrap(), vec!["a1", "a2", "a3"]);

    let too_many = TableQuery::new().with_filter(ACCOUNTS.name(), json!("a1,a2,a3,a4"));
    let err = ACCOUNTS.read(&too_many).unwrap_err();
    assert_eq!(err.key, ACCOUNTS.name());
    assert_eq!(
        err.kind,
        FilterValueErrorKind::TooManyItems { actual: 4, max: 3 }
    );
}
