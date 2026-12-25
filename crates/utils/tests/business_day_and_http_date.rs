use kxed_utils::time::{
    BusinessDay, TimeError, format_http_date, format_http_date_unix_secs, format_rfc3339_utc,
    format_rfc3339_utc_secs, now_unix_micros_i64, parse_http_date, parse_rfc3339,
    system_time_from_unix_micros, system_time_from_unix_secs, system_time_to_unix_micros,
    system_time_to_unix_secs, truncate_micros,
};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn business_day_handles_iana_zones_half_hour_offsets_and_dst() {
    let utc = BusinessDay::utc();
    assert_eq!(utc.iana_name(), Some("UTC"));

    let dubai = BusinessDay::parse("Asia/Dubai").expect("Asia/Dubai");
    assert_eq!(dubai.iana_name(), Some("Asia/Dubai"));

    // 2026-12-05T19:30:00Z -> Dubai 23:30 (2026-12-05)
    // 2026-12-05T20:30:00Z -> Dubai 00:30 (2026-12-06)
    let a = system_time_to_unix_secs(parse_rfc3339("2026-12-05T19:30:00Z").unwrap()).unwrap();
    let b = system_time_to_unix_secs(parse_rfc3339("2026-12-05T20:30:00Z").unwrap()).unwrap();
    assert!(utc.is_same_day(a, b).unwrap());
    assert!(!dubai.is_same_day(a, b).unwrap());
    assert_eq!(dubai.date_string(a).unwrap(), "2026-12-05");
    assert_eq!(dubai.compact_date_code(b).unwrap(), "20261206");

    let (start, end) = dubai.day_bounds_unix(a).unwrap();
    assert_eq!(end - start, 86_400);
    assert_eq!(
        format_rfc3339_utc_secs(start).unwrap(),
        "2026-12-04T20:00:00Z"
    );
    assert_eq!(
        format_rfc3339_utc_secs(end).unwrap(),
        "2026-12-05T20:00:00Z"
    );
    assert_eq!(dubai.date_bounds_unix("2026-12-05").unwrap(), (start, end));
    assert_eq!(dubai.end_of_date_unix("2026-12-05").unwrap(), end);

    // 半小时时区 Asia/Kolkata (+05:30)
    let kolkata = BusinessDay::parse("Asia/Kolkata").expect("Asia/Kolkata");
    let (k_start, k_end) = kolkata.date_bounds_unix("2026-12-05").unwrap();
    assert_eq!(
        format_rfc3339_utc_secs(k_start).unwrap(),
        "2026-12-04T18:30:00Z"
    );
    assert_eq!(k_end - k_start, 86_400);

    // DST 切换：America/New_York 2026-03-08 少 1 小时（23h），2026-11-01 多 1 小时（25h）
    let ny = BusinessDay::parse("America/New_York").expect("America/New_York");
    let (spring_start, spring_end) = ny.date_bounds_unix("2026-03-08").unwrap();
    assert_eq!(spring_end - spring_start, 23 * 3_600);
    let (fall_start, fall_end) = ny.date_bounds_unix("2026-11-01").unwrap();
    assert_eq!(fall_end - fall_start, 25 * 3_600);

    assert!(matches!(
        BusinessDay::parse(""),
        Err(TimeError::InvalidTimeZone(_))
    ));
    assert!(matches!(
        BusinessDay::parse("Mars/Olympus"),
        Err(TimeError::InvalidTimeZone(_))
    ));
    assert!(matches!(
        dubai.date_bounds_unix("2026-02-31"),
        Err(TimeError::InvalidTimestamp(_))
    ));
}

#[test]
fn http_date_formats_and_parses_rfc9110_timestamps() {
    assert_eq!(
        format_http_date_unix_secs(0).as_deref(),
        Some("Thu, 01 Jan 1970 00:00:00 GMT")
    );
    assert_eq!(
        format_http_date_unix_secs(1_794_182_400).as_deref(),
        Some("Mon, 09 Nov 2026 00:00:00 GMT")
    );
    assert_eq!(
        format_http_date_unix_secs(1_709_251_199).as_deref(),
        Some("Thu, 29 Feb 2024 23:59:59 GMT")
    );
    assert!(format_http_date_unix_secs(-1).is_none());
    assert!(format_http_date(UNIX_EPOCH - Duration::from_secs(1)).is_none());

    let parsed = parse_http_date("Mon, 09 Nov 2026 00:00:00 GMT").expect("parse http date");
    assert_eq!(
        format_http_date(parsed).as_deref(),
        Some("Mon, 09 Nov 2026 00:00:00 GMT")
    );
    assert!(matches!(
        parse_http_date("not-an-http-date"),
        Err(TimeError::InvalidTimestamp(_))
    ));
}

#[test]
fn microsecond_truncation_unix_conversion_and_strict_rfc3339_work() {
    assert!(now_unix_micros_i64() > 1_700_000_000_000_000);

    let sub_micro = UNIX_EPOCH + Duration::new(1_797_069_600, 123_456_789);
    let truncated = truncate_micros(sub_micro);
    assert_eq!(
        truncated,
        UNIX_EPOCH + Duration::new(1_797_069_600, 123_456_000)
    );
    assert_eq!(
        format_rfc3339_utc(sub_micro).unwrap(),
        "2026-12-12T10:00:00.123456Z"
    );
    assert_eq!(
        format_rfc3339_utc(UNIX_EPOCH + Duration::new(1_797_069_600, 120_000_000)).unwrap(),
        "2026-12-12T10:00:00.12Z"
    );
    assert_eq!(
        format_rfc3339_utc(UNIX_EPOCH + Duration::new(1_797_069_600, 999)).unwrap(),
        "2026-12-12T10:00:00Z"
    );

    let from_micros = system_time_from_unix_micros(1_797_069_600_123_456).unwrap();
    assert_eq!(
        system_time_to_unix_micros(from_micros).unwrap(),
        1_797_069_600_123_456
    );
    assert_eq!(
        system_time_to_unix_secs(from_micros).unwrap(),
        1_797_069_600
    );

    let neg = system_time_from_unix_secs(-60).unwrap();
    assert_eq!(system_time_to_unix_secs(neg).unwrap(), -60);
    assert_eq!(system_time_to_unix_micros(neg).unwrap(), -60_000_000);

    let parsed = parse_rfc3339("2026-12-12T14:00:00.500+04:00").expect("strict rfc3339");
    assert_eq!(
        format_rfc3339_utc(parsed).unwrap(),
        "2026-12-12T10:00:00.5Z"
    );
    assert!(matches!(
        parse_rfc3339("2026-12-12 10:00:00"),
        Err(TimeError::InvalidTimestamp(_))
    ));
    assert!(matches!(
        parse_rfc3339("2026-12-12"),
        Err(TimeError::InvalidTimestamp(_))
    ));
}
