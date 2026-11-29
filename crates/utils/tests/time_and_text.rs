use kxed_utils::text::{
    clean_identifier, is_formula_like_cell, mask_email, mask_phone, mask_token,
    mask_url_credentials, normalize_host, normalize_nfkc, normalize_url, sanitize_spreadsheet_cell,
    slugify, truncate_bytes, truncate_chars, truncate_chars_with_ellipsis,
};
use kxed_utils::time::{
    clamp_event_time, clamp_event_time_secs, floor_bucket, floor_bucket_secs, format_duration,
    format_timestamp, parse_duration, parse_rfc3339_lenient, start_of_utc_day,
    start_of_utc_day_secs, utc_day_range, utc_day_range_secs, BucketIter, TimeError,
    SECONDS_PER_DAY,
};
use proptest::prelude::*;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn utc_day_boundaries_and_buckets_handle_positive_and_negative_epochs() {
    assert_eq!(start_of_utc_day_secs(0), 0);
    assert_eq!(start_of_utc_day_secs(86_399), 0);
    assert_eq!(start_of_utc_day_secs(86_400), 86_400);
    assert_eq!(start_of_utc_day_secs(-1), -SECONDS_PER_DAY);
    assert_eq!(utc_day_range_secs(-1), (-SECONDS_PER_DAY, 0));

    let ts = UNIX_EPOCH + Duration::from_secs(SECONDS_PER_DAY as u64 + 725);
    let (day_start, day_end) = utc_day_range(ts);
    assert_eq!(day_start, start_of_utc_day(ts));
    assert_eq!(
        day_end.duration_since(day_start).unwrap(),
        Duration::from_secs(SECONDS_PER_DAY as u64)
    );

    let five_min = Duration::from_secs(300);
    assert_eq!(floor_bucket_secs(725, five_min), Some(600));
    assert_eq!(floor_bucket_secs(-1, five_min), Some(-300));
    assert_eq!(floor_bucket_secs(10, Duration::ZERO), None);
    assert_eq!(floor_bucket(ts, Duration::ZERO), None);

    let start = UNIX_EPOCH + Duration::from_secs(350);
    let end = UNIX_EPOCH + Duration::from_secs(1_000);
    let buckets: Vec<u64> = BucketIter::new(start, end, five_min)
        .unwrap()
        .map(|point| point.duration_since(UNIX_EPOCH).unwrap().as_secs())
        .collect();
    assert_eq!(buckets, vec![300, 600, 900]);
    assert!(matches!(
        BucketIter::new(start, end, Duration::ZERO),
        Err(TimeError::InvalidStep(_))
    ));
}

#[test]
fn lenient_timestamp_parsing_duration_and_event_time_clamping_work() {
    assert_eq!(parse_duration("5m").unwrap(), Duration::from_secs(300));
    assert_eq!(
        format_duration(Duration::from_secs(90)).to_string(),
        "1m 30s"
    );

    let expected = UNIX_EPOCH + Duration::from_secs(1_790_000_000);
    assert_eq!(format_timestamp(expected), "2026-09-21T14:13:20Z");
    assert_eq!(
        parse_rfc3339_lenient("2026-09-21T14:13:20Z").unwrap(),
        expected
    );
    assert_eq!(
        parse_rfc3339_lenient("2026-09-21 14:13:20").unwrap(),
        expected
    );
    assert_eq!(
        parse_rfc3339_lenient("2026-09-21T22:13:20+08:00").unwrap(),
        expected
    );
    assert_eq!(
        format_timestamp(parse_rfc3339_lenient("2026-09-21").unwrap()),
        "2026-09-21T00:00:00Z"
    );
    assert!(matches!(
        parse_rfc3339_lenient("not-a-time"),
        Err(TimeError::InvalidTimestamp(_))
    ));

    let server = UNIX_EPOCH + Duration::from_secs(10_000);
    let past = Duration::from_secs(600);
    let future = Duration::from_secs(60);
    assert_eq!(
        clamp_event_time(
            UNIX_EPOCH + Duration::from_secs(1_000),
            server,
            past,
            future
        ),
        UNIX_EPOCH + Duration::from_secs(9_400)
    );
    assert_eq!(
        clamp_event_time(
            UNIX_EPOCH + Duration::from_secs(20_000),
            server,
            past,
            future
        ),
        UNIX_EPOCH + Duration::from_secs(10_060)
    );
    assert_eq!(clamp_event_time_secs(1_000, 10_000, past, future), 9_400);
}

#[test]
fn spreadsheet_cell_sanitization_neutralizes_formulas_and_keeps_plain_decimals() {
    for dangerous in [
        "=SUM(A1:A2)",
        "@SUM(A1)",
        "\t=1+1",
        "\r=1+1",
        "\n=1+1",
        "+cmd|'/C calc'!A0",
        "-1+1",
        "+inf",
        "-infinity",
        "+NaN",
        "+1e309",
        "+1e5",
        "+",
        "-",
        "+.5",
        "+5.",
    ] {
        assert!(is_formula_like_cell(dangerous), "{dangerous:?}");
        assert_eq!(
            sanitize_spreadsheet_cell(dangerous),
            format!("'{dangerous}"),
            "{dangerous:?}"
        );
    }
    for safe in [
        "",
        "plain text",
        "42",
        "-42",
        "+3.14",
        "-0.001",
        "Order #10",
    ] {
        assert!(!is_formula_like_cell(safe), "{safe:?}");
        assert_eq!(sanitize_spreadsheet_cell(safe), safe, "{safe:?}");
    }
}

#[test]
fn text_normalization_truncation_masking_and_url_helpers_behave_consistently() {
    assert_eq!(normalize_nfkc("ＡＢＣ１２３"), "ABC123");
    assert_eq!(clean_identifier("  User-Name / ４２ "), "user_name_42");
    assert_eq!(slugify("Hello, ＫＸＥＤ 2026!"), "hello-kxed-2026");

    assert_eq!(truncate_chars("你好世界kxed", 3), "你好世");
    assert_eq!(truncate_bytes("你好世界", 7), "你好");
    assert_eq!(truncate_chars_with_ellipsis("hello world", 6), "hello...");
    assert_eq!(truncate_chars_with_ellipsis("short", 10), "short");

    assert_eq!(mask_phone("13812345678"), "138****5678");
    assert_eq!(mask_phone("12345"), "***");
    assert_eq!(mask_email("alice@example.com"), "a***e@example.com");
    assert_eq!(mask_email("ab@example.com"), "a***@example.com");
    assert_eq!(mask_token("kxed_secret_token_9988"), "kxed***9988");
    assert_eq!(mask_token("short"), "***");
    assert_eq!(
        mask_url_credentials("postgres://admin:s3cr3t@db.internal:5432/app?sslmode=require"),
        "postgres://admin:***@db.internal:5432/app?sslmode=require"
    );

    assert_eq!(
        normalize_host("API.Example.COM.:443"),
        Some("api.example.com:443".to_owned())
    );
    assert_eq!(
        normalize_host("[2001:DB8::1]:8080"),
        Some("[2001:db8::1]:8080".to_owned())
    );
    assert_eq!(normalize_host("bad host/path"), None);
    assert_eq!(
        normalize_url("HTTPS://API.Example.COM:443//v1//events?a=1#top"),
        Some("https://api.example.com/v1/events?a=1#top".to_owned())
    );
    assert_eq!(
        normalize_url("http://example.com:80"),
        Some("http://example.com/".to_owned())
    );
}

proptest! {
    #[test]
    fn floor_bucket_secs_stays_within_one_bucket_below_input(
        ts in -1_000_000_000i64..1_000_000_000i64,
        step_secs in 1u64..86_400u64,
    ) {
        let bucket = Duration::from_secs(step_secs);
        let floored = floor_bucket_secs(ts, bucket).unwrap();
        let step_i64 = step_secs as i64;
        prop_assert!(floored <= ts);
        prop_assert!(ts - floored < step_i64);
        prop_assert_eq!(floored.rem_euclid(step_i64), 0);
    }

    #[test]
    fn utf8_truncation_preserves_prefix_and_respects_bounds(
        text in ".*",
        limit in 0usize..64usize,
    ) {
        let by_chars = truncate_chars(&text, limit);
        prop_assert!(text.starts_with(by_chars));
        prop_assert!(by_chars.chars().count() <= limit);

        let by_bytes = truncate_bytes(&text, limit);
        prop_assert!(text.starts_with(by_bytes));
        prop_assert!(by_bytes.len() <= limit);
    }
}
