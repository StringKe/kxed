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

#[tokio::test]
async fn filter_value_errors_localize_across_zh_en_hi_and_use_filter_labels_in_table() {
    use crate::sdui::i18n::Locale;
    use crate::sdui::table::records::record_loader;
    use crate::sdui::table::{
        AdvancedSearch, BatchKey, BatchTextFilter, CompositeFilter, DateRangeFilter, DateRangeKey,
        FilterBar, FilterKey, NumberRangeFilter, NumberRangeKey, RecordError, RecordPage, Table,
        TableQuery, TableState, TextColumn, TextFilter,
    };
    use crate::sdui::{ClosureCtx, Language, RenderCtx, SchemaComponentExt};

    const EMP_NOS: BatchKey = BatchKey::new("employee_nos", 500);
    const MEMBER_IDS: BatchKey = BatchKey::new("member_ids", 2);
    const CREATED_AT: DateRangeKey = DateRangeKey::new("created_at");
    const SCORE: NumberRangeKey = NumberRangeKey::new("score");
    const USER_ID: FilterKey = FilterKey::new("user_id");

    let zh = Language::from(Locale::parse("zh-CN").unwrap());
    let en = Language::from(Locale::parse("en").unwrap());
    let hi = Language::from(Locale::parse("hi").unwrap());

    // 1. 四种 FilterValueError 在 zh-CN / en / hi 下的本地化文案与 ResourceError/RecordError 往返
    let raw_501 = (1..=501)
        .map(|i| format!("E{i:04}"))
        .collect::<Vec<_>>()
        .join(",");
    let too_many = EMP_NOS
        .read(&TableQuery::new().with_filter("employee_nos", json!(raw_501)))
        .unwrap_err();
    assert_eq!(
        too_many.localized_message(&zh, Some("批量工号")),
        "批量工号最多 500 个，当前 501 个"
    );
    assert_eq!(
        too_many.localized_message(&en, Some("Employee Nos")),
        "Employee Nos allows at most 500 items (got 501)"
    );
    assert_eq!(
        too_many.localized_message(&hi, Some("कर्मचारी कोड")),
        "कर्मचारी कोड में अधिकतम 500 आइटम हो सकते हैं (वर्तमान 501)"
    );

    let bad_num = TableQuery::new()
        .with_filter("score_min", json!("abc"))
        .filter_number_range_i64("score")
        .unwrap_err();
    assert_eq!(
        bad_num.localized_message(&zh, Some("分值")),
        "分值必须是有效数字"
    );
    assert_eq!(
        bad_num.localized_message(&en, Some("Score")),
        "Score must be a valid number"
    );
    assert_eq!(
        bad_num.localized_message(&hi, Some("स्कोर")),
        "स्कोर एक मान्य संख्या होनी चाहिए"
    );

    let bad_date = TableQuery::new()
        .with_filter("created_at_from", json!("not-a-date"))
        .filter_date_range("created_at")
        .unwrap_err();
    assert_eq!(
        bad_date.localized_message(&zh, Some("创建时间")),
        "创建时间必须是有效日期"
    );
    assert_eq!(
        bad_date.localized_message(&en, Some("Created At")),
        "Created At must be a valid date"
    );
    assert_eq!(
        bad_date.localized_message(&hi, Some("निर्माण तिथि")),
        "निर्माण तिथि एक मान्य तिथि होनी चाहिए"
    );

    let bad_range = TableQuery::new()
        .with_filter("created_at_from", json!("2026-12-20"))
        .with_filter("created_at_to", json!("2026-12-10"))
        .filter_date_range("created_at")
        .unwrap_err();
    assert_eq!(
        bad_range.localized_message(&zh, Some("创建时间")),
        "创建时间的起始值不能大于结束值"
    );
    assert_eq!(
        bad_range.localized_message(&en, Some("Created At")),
        "Created At start value cannot exceed end value"
    );
    assert_eq!(
        bad_range.localized_message(&hi, Some("निर्माण तिथि")),
        "निर्माण तिथि का आरंभ मान अंत मान से बड़ा नहीं हो सकता"
    );

    #[cfg(feature = "fly")]
    {
        let res_err = crate::fly::ResourceError::from(too_many.clone());
        assert_eq!(
            res_err.localized_message(&zh),
            "employee_nos最多 500 个，当前 501 个"
        );
        let rec_err = RecordError::from(res_err);
        assert_eq!(rec_err.filter_error(), Some(&too_many));
        let back = crate::fly::ResourceError::from(rec_err);
        assert_eq!(back.filter_error(), Some(&too_many));
    }

    // 2. 表格实际渲染：AdvancedSearch / CompositeFilter / DateRangeFilter / NumberRangeFilter 均按控件显示名与 page locale 渲染
    let build_table = |state: &TableState| {
        let composite = CompositeFilter::make("user_lookup")
            .radio()
            .option(TextFilter::for_key(USER_ID).label("会员标识").exact())
            .option(BatchTextFilter::for_key(MEMBER_IDS).label("批量会员 ID"));
        let advanced = AdvancedSearch::new()
            .title("高级搜索")
            .section("批量定位", |s| {
                s.full_width(BatchTextFilter::for_key(EMP_NOS).label("批量工号"))
                    .full_width(composite)
                    .filter(DateRangeFilter::for_key(CREATED_AT).label("创建时间"))
                    .filter(NumberRangeFilter::for_key(SCORE).label("分值"))
            });
        Table::make(state)
            .column(TextColumn::make("name").label("名称"))
            .filter_bar(FilterBar::new().advanced_search(advanced))
    };

    let render_with_locale = |table: &Table, locale: &str| {
        let loc = Locale::parse(locale).unwrap();
        let page = RenderCtx::new("test-page", 0).with_locale(&loc, None);
        let ctx = ClosureCtx::empty().with_page_language(page);
        table.render_schema_to_string(&ctx)
    };

    let source = record_loader(move |q: TableQuery| async move {
        let _ = EMP_NOS.read(&q).map_err(RecordError::from)?;
        let _ = MEMBER_IDS.read(&q).map_err(RecordError::from)?;
        let _ = CREATED_AT.read(&q).map_err(RecordError::from)?;
        let _ = SCORE.read_i64(&q).map_err(RecordError::from)?;
        Ok(RecordPage::new(Vec::new()))
    });

    // 2a. AdvancedSearch 中 BatchTextFilter（批量工号 501 > 500）
    let mut state = TableState::new("employees", source.clone())
        .with_defaults(TableQuery::new().with_filter("employee_nos", json!(raw_501)));
    state.load().await;
    let table = build_table(&state);
    let zh_html = render_with_locale(&table, "zh-CN");
    assert!(
        zh_html.contains("批量工号最多 500 个，当前 501 个"),
        "zh html={zh_html}"
    );
    assert!(!zh_html.contains("exceeding limit"), "zh html={zh_html}");
    let en_html = render_with_locale(&table, "en");
    assert!(
        en_html.contains("批量工号 allows at most 500 items (got 501)"),
        "en html={en_html}"
    );
    let hi_html = render_with_locale(&table, "hi");
    assert!(
        hi_html.contains("批量工号 में अधिकतम 500 आइटम हो सकते हैं (वर्तमान 501)"),
        "hi html={hi_html}"
    );

    // 2b. CompositeFilter 内嵌的 BatchTextFilter（批量会员 ID 3 > 2）
    let mut state_comp = TableState::new("employees", source.clone())
        .with_defaults(TableQuery::new().with_filter("member_ids", json!("m1,m2,m3")));
    state_comp.load().await;
    let comp_html = render_with_locale(&build_table(&state_comp), "zh-CN");
    assert!(
        comp_html.contains("批量会员 ID最多 2 个，当前 3 个"),
        "comp html={comp_html}"
    );

    // 2c. DateRangeFilter 起止倒置与非法日期
    let mut state_date = TableState::new("employees", source.clone()).with_defaults(
        TableQuery::new()
            .with_filter("created_at_from", json!("2026-12-20"))
            .with_filter("created_at_to", json!("2026-12-10")),
    );
    state_date.load().await;
    let date_html = render_with_locale(&build_table(&state_date), "zh-CN");
    assert!(
        date_html.contains("创建时间的起始值不能大于结束值"),
        "date html={date_html}"
    );

    // 2d. NumberRangeFilter 单端非法数字
    let mut state_num = TableState::new("employees", source)
        .with_defaults(TableQuery::new().with_filter("score_min", json!("oops")));
    state_num.load().await;
    let num_html = render_with_locale(&build_table(&state_num), "zh-CN");
    assert!(
        num_html.contains("分值必须是有效数字"),
        "num html={num_html}"
    );
}
