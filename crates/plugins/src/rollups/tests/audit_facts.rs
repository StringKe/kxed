//! K-067、K-068、K-069、K-070 回归测试：事实流列类型解码与报错、方言文本排序一致、256 字节游标生成校验与分页上下限。

use crate::rollups::{
    DEFAULT_FACT_PAGE_LIMIT, FactFeed, FactPageOptions, FactSourceSpec, MAX_FACT_PAGE_LIMIT,
    RollupError, SinceCursor, SourceFacts, UtcDay, add_duration, datetime_to_micros,
};
use sea_orm::{ConnectionTrait, Database, Value};
use std::time::Duration;

/// K-067：已配置作废列和金额列支持常见整数与布尔及 NULL，支持先写后作废；无法解码时明确报错并指出列名。
#[tokio::test]
async fn k067_fact_columns_decode_types_transitions_nulls_and_error_with_column_name() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE k067_facts (\
         id INTEGER PRIMARY KEY, member_id TEXT NOT NULL, \
         occurred_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, \
         amt INTEGER, curr TEXT, is_voided BOOLEAN)",
    )
    .await
    .unwrap();

    let day = UtcDay::from_ymd(2026, 12, 15).unwrap();
    let t1 = add_duration(day.start_datetime(), Duration::from_secs(60));
    let t2 = add_duration(day.start_datetime(), Duration::from_secs(120));
    let c1 = add_duration(day.start_datetime(), Duration::from_secs(180));
    let t3 = add_duration(day.start_datetime(), Duration::from_secs(240));
    let c2 = add_duration(day.start_datetime(), Duration::from_secs(300));

    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        db.get_database_backend(),
        "INSERT INTO k067_facts VALUES (1, 'm1', ?, ?, 42, 'USD', 0)",
        [
            Value::from(datetime_to_micros(t1)),
            Value::from(datetime_to_micros(t1)),
        ],
    ))
    .await
    .unwrap();
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        db.get_database_backend(),
        "INSERT INTO k067_facts VALUES (2, 'm2', ?, ?, NULL, NULL, NULL)",
        [
            Value::from(datetime_to_micros(t2)),
            Value::from(datetime_to_micros(t2)),
        ],
    ))
    .await
    .unwrap();

    let spec = FactSourceSpec::new("k067_facts", "biz")
        .unwrap()
        .with_amount_column("amt")
        .unwrap()
        .with_currency_column("curr")
        .unwrap()
        .with_voided_column("is_voided")
        .unwrap();
    let feed = SourceFacts::new().register("evt", spec).unwrap();

    let round1 = feed
        .list_facts(&db, c1, &FactPageOptions::default())
        .await
        .unwrap();
    assert_eq!(round1.items.len(), 2);
    assert_eq!(round1.items[0].amount, Some(42));
    assert_eq!(round1.items[0].currency.as_deref(), Some("USD"));
    assert!(!round1.items[0].voided);
    assert_eq!(round1.items[1].amount, None);
    assert_eq!(round1.items[1].currency, None);
    assert!(!round1.items[1].voided);

    // 先写入后作废：第二轮更新 is_voided=1 与 updated_at 后必须读出 voided=true。
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        db.get_database_backend(),
        "UPDATE k067_facts SET is_voided = 1, updated_at = ? WHERE id = 1",
        [Value::from(datetime_to_micros(t3))],
    ))
    .await
    .unwrap();
    let round2 = feed
        .list_facts(
            &db,
            c2,
            &FactPageOptions::default().with_since_cursor(SinceCursor::new(c1, None)),
        )
        .await
        .unwrap();
    assert_eq!(round2.items.len(), 1);
    assert_eq!(round2.items[0].source_id, "1");
    assert_eq!(round2.items[0].amount, Some(42));
    assert!(round2.items[0].voided);

    // 无法解码的 amount 列必须报错并指出列名 `amt`。
    db.execute_unprepared(
        "CREATE TABLE k067_bad_amt (\
         id INTEGER PRIMARY KEY, member_id TEXT NOT NULL, \
         occurred_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, \
         amt TEXT, is_voided INTEGER)",
    )
    .await
    .unwrap();
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        db.get_database_backend(),
        "INSERT INTO k067_bad_amt VALUES (1, 'm1', ?, ?, 'not_a_number', 0)",
        [
            Value::from(datetime_to_micros(t1)),
            Value::from(datetime_to_micros(t1)),
        ],
    ))
    .await
    .unwrap();
    let bad_amt_feed = SourceFacts::new()
        .register(
            "evt",
            FactSourceSpec::new("k067_bad_amt", "biz")
                .unwrap()
                .with_amount_column("amt")
                .unwrap(),
        )
        .unwrap();
    let err = bad_amt_feed
        .list_facts(&db, c1, &FactPageOptions::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RollupError::Storage(msg) if msg.contains("amt")),
        "expected Storage error naming `amt`, got {err:?}"
    );

    // 无法解码的 voided 列必须报错并指出列名 `is_voided`。
    db.execute_unprepared(
        "CREATE TABLE k067_bad_void (\
         id INTEGER PRIMARY KEY, member_id TEXT NOT NULL, \
         occurred_at BIGINT NOT NULL, updated_at BIGINT NOT NULL, \
         is_voided TEXT)",
    )
    .await
    .unwrap();
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        db.get_database_backend(),
        "INSERT INTO k067_bad_void VALUES (1, 'm1', ?, ?, 'yes_invalid')",
        [
            Value::from(datetime_to_micros(t1)),
            Value::from(datetime_to_micros(t1)),
        ],
    ))
    .await
    .unwrap();
    let bad_void_feed = SourceFacts::new()
        .register(
            "evt",
            FactSourceSpec::new("k067_bad_void", "biz")
                .unwrap()
                .with_voided_column("is_voided")
                .unwrap(),
        )
        .unwrap();
    let err = bad_void_feed
        .list_facts(&db, c1, &FactPageOptions::default())
        .await
        .unwrap_err();
    assert!(
        matches!(&err, RollupError::Storage(msg) if msg.contains("is_voided")),
        "expected Storage error naming `is_voided`, got {err:?}"
    );
}

/// K-068：同时间戳多来源、大小写混合 ID 跨页归并与客户端字节序完全一致，无重复无遗漏。
#[tokio::test]
async fn k068_multi_source_same_timestamp_mixed_case_ids_paginate_consistently() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    for table in ["k068_a", "k068_b"] {
        db.execute_unprepared(&format!(
            "CREATE TABLE {table} (\
             id TEXT PRIMARY KEY, member_id TEXT NOT NULL, \
             occurred_at BIGINT NOT NULL, updated_at BIGINT NOT NULL)"
        ))
        .await
        .unwrap();
    }
    let day = UtcDay::from_ymd(2026, 12, 16).unwrap();
    let t1 = add_duration(day.start_datetime(), Duration::from_secs(60));
    let cutoff = add_duration(day.start_datetime(), Duration::from_secs(120));
    let ts = datetime_to_micros(t1);

    for id in ["b", "A", "a", "B"] {
        for table in ["k068_a", "k068_b"] {
            db.execute_raw(sea_orm::Statement::from_sql_and_values(
                db.get_database_backend(),
                format!("INSERT INTO {table} VALUES (?, 'm1', ?, ?)"),
                [Value::from(id), Value::from(ts), Value::from(ts)],
            ))
            .await
            .unwrap();
        }
    }

    let feed = SourceFacts::new()
        .register("alpha", FactSourceSpec::new("k068_a", "biz").unwrap())
        .unwrap()
        .register("beta", FactSourceSpec::new("k068_b", "biz").unwrap())
        .unwrap();

    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let mut opts = FactPageOptions::new(2);
        if let Some(c) = cursor {
            opts = opts.with_since_cursor(c);
        }
        let page = feed.list_facts(&db, cutoff, &opts).await.unwrap();
        seen.extend(
            page.items
                .into_iter()
                .map(|item| (item.fact, item.source_id)),
        );
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }

    let expected: Vec<(String, String)> = [
        ("alpha", "A"),
        ("alpha", "B"),
        ("alpha", "a"),
        ("alpha", "b"),
        ("beta", "A"),
        ("beta", "B"),
        ("beta", "a"),
        ("beta", "b"),
    ]
    .into_iter()
    .map(|(f, id)| (f.to_owned(), id.to_owned()))
    .collect();
    assert_eq!(seen, expected);
}

/// K-069：游标生成与接收共用同一 256 字节限制，覆盖 255/256/257 字节与多字节 UTF-8 字符。
#[tokio::test]
async fn k069_cursor_generation_enforces_256_byte_limit_including_multibyte_chars() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE k069_events (\
         id VARCHAR(300) PRIMARY KEY, member_id TEXT NOT NULL, \
         occurred_at BIGINT NOT NULL, updated_at BIGINT NOT NULL)",
    )
    .await
    .unwrap();

    let day = UtcDay::from_ymd(2026, 12, 17).unwrap();
    let t1 = add_duration(day.start_datetime(), Duration::from_secs(60));
    let t2 = add_duration(day.start_datetime(), Duration::from_secs(120));
    let cutoff = add_duration(day.start_datetime(), Duration::from_secs(180));

    let feed = SourceFacts::new()
        .register("event", FactSourceSpec::new("k069_events", "biz").unwrap())
        .unwrap();

    let cases = [
        ("a".repeat(249), true),
        ("a".repeat(250), true),
        ("a".repeat(251), false),
        ("测".repeat(83) + "a", true),
        ("测".repeat(83) + "ab", false),
        ("测".repeat(84), false),
    ];

    for (first_id, should_succeed) in cases {
        db.execute_unprepared("DELETE FROM k069_events")
            .await
            .unwrap();
        for (id, at) in [(first_id.as_str(), t1), ("second", t2)] {
            db.execute_raw(sea_orm::Statement::from_sql_and_values(
                db.get_database_backend(),
                "INSERT INTO k069_events VALUES (?, 'm1', ?, ?)",
                [
                    Value::from(id),
                    Value::from(datetime_to_micros(at)),
                    Value::from(datetime_to_micros(at)),
                ],
            ))
            .await
            .unwrap();
        }

        let res = feed.list_facts(&db, cutoff, &FactPageOptions::new(1)).await;
        if should_succeed {
            let page1 = res.unwrap();
            let next = page1.next_cursor.expect("must have next cursor");
            let page2 = feed
                .list_facts(
                    &db,
                    cutoff,
                    &FactPageOptions::new(1).with_since_cursor(next),
                )
                .await
                .unwrap();
            assert_eq!(page2.items.len(), 1);
            assert_eq!(page2.items[0].source_id, "second");
            assert!(page2.next_cursor.is_none());
        } else {
            let err = res.unwrap_err();
            assert!(
                matches!(&err, RollupError::InvalidRequest(msg) if msg.contains("256")),
                "expected InvalidRequest mentioning 256 bytes, got {err:?}"
            );
        }
    }
}

/// K-070：核对分页默认 200、上限 1000 以及拒绝 1001 和 5000。
#[test]
fn k070_fact_page_options_defaults_and_bounds_match_docs() {
    assert_eq!(DEFAULT_FACT_PAGE_LIMIT, 200);
    assert_eq!(MAX_FACT_PAGE_LIMIT, 1_000);
    assert_eq!(FactPageOptions::default().limit, 200);
    assert!(FactPageOptions::default().validate().is_ok());
    assert!(FactPageOptions::new(1_000).validate().is_ok());
    assert!(FactPageOptions::new(1_001).validate().is_err());
    assert!(FactPageOptions::new(5_000).validate().is_err());
}
