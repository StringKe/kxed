//! `ViewerTimezone` 时区计算原语单测与 proptest：覆盖 DST 春跳/秋回/子夜跳变、旧 IANA 别名、服务端格式化与双向换算。

use super::ViewerTimezone;
use jiff::civil::Date;
use proptest::prelude::*;

#[test]
fn legacy_iana_aliases_normalize_to_canonical_names() {
    let cases = [
        ("Asia/Calcutta", "Asia/Kolkata"),
        ("asia/calcutta", "Asia/Kolkata"),
        ("Asia/Saigon", "Asia/Ho_Chi_Minh"),
        ("Asia/Katmandu", "Asia/Kathmandu"),
        ("Asia/Rangoon", "Asia/Yangon"),
        ("Asia/Chungking", "Asia/Shanghai"),
        ("Asia/Chongqing", "Asia/Shanghai"),
        ("PRC", "Asia/Shanghai"),
        ("US/Eastern", "America/New_York"),
        ("US/Pacific", "America/Los_Angeles"),
        ("US/Central", "America/Chicago"),
        ("US/Mountain", "America/Denver"),
        ("Europe/Kiev", "Europe/Kyiv"),
        ("America/Buenos_Aires", "America/Argentina/Buenos_Aires"),
        ("Etc/UTC", "UTC"),
        ("GMT", "UTC"),
    ];
    for (raw, expected) in cases {
        let tz = ViewerTimezone::new(raw).expect(raw);
        assert_eq!(tz.as_str(), expected, "raw={raw}");
    }
    assert!(ViewerTimezone::new("Mars/Olympus_Mons").is_err());
    assert!(ViewerTimezone::new("../etc/passwd").is_err());
    assert!(ViewerTimezone::new("").is_err());
}

#[test]
fn from_query_reads_tz_and_falls_back_on_missing_or_invalid_values() {
    for (query, expected) in [
        (Some("tz=Asia%2FDubai"), "Asia/Dubai"),
        (Some("?a=1&tz=UTC&tz=Asia/Calcutta"), "Asia/Kolkata"),
        (Some("tz=Etc/GMT+3"), "Etc/GMT+3"),
        (Some("tz=Mars/Olympus_Mons"), "UTC"),
        (Some("tz="), "UTC"),
        (None, "UTC"),
    ] {
        let tz = ViewerTimezone::from_query(query);
        assert_eq!(tz.as_str(), expected, "query={query:?}");
    }
}

#[tokio::test]
async fn scope_makes_the_timezone_current_only_while_the_future_runs() {
    let dubai = ViewerTimezone::new("Asia/Dubai").unwrap();
    let inside = dubai
        .clone()
        .scope(async { ViewerTimezone::current() })
        .await;
    assert_eq!(inside, dubai);
    assert_eq!(ViewerTimezone::current(), ViewerTimezone::utc());
}

#[test]
fn day_utc_range_handles_dst_spring_forward_and_fall_back() {
    let ny = ViewerTimezone::new("America/New_York").unwrap();

    // 2026-03-08 春跳（02:00->03:00），全天 23 小时
    let spring = ny.day_utc_range("2026-03-08").unwrap();
    assert_eq!(spring.start_iso(), "2026-03-08T05:00:00Z");
    assert_eq!(spring.end_iso(), "2026-03-09T04:00:00Z");
    assert_eq!(spring.end_unix_secs() - spring.start_unix_secs(), 23 * 3600);

    // 2026-11-01 秋回（02:00->01:00），全天 25 小时
    let fall = ny.day_utc_range("2026-11-01").unwrap();
    assert_eq!(fall.start_iso(), "2026-11-01T04:00:00Z");
    assert_eq!(fall.end_iso(), "2026-11-02T05:00:00Z");
    assert_eq!(fall.end_unix_secs() - fall.start_unix_secs(), 25 * 3600);

    // 多日闭区间与顺序校验
    let multi = ny.date_range_utc("2026-03-07", "2026-03-09").unwrap();
    assert_eq!(multi.start_iso(), "2026-03-07T05:00:00Z");
    assert_eq!(multi.end_iso(), "2026-03-10T04:00:00Z");
    assert_eq!(multi.end_unix_secs() - multi.start_unix_secs(), 71 * 3600);
    assert!(ny.date_range_utc("2026-03-09", "2026-03-07").is_err());
}

#[test]
fn day_utc_range_handles_midnight_dst_gap_fold_and_skipped_day() {
    // 圣保罗 2018-11-04 子夜春跳（00:00->01:00），00:00 不存在
    let sp = ViewerTimezone::new("America/Sao_Paulo").unwrap();
    let sp_prev = sp.day_utc_range("2018-11-03").unwrap();
    let sp_gap = sp.day_utc_range("2018-11-04").unwrap();
    let sp_next = sp.day_utc_range("2018-11-05").unwrap();
    assert_eq!(sp_prev.end_timestamp(), sp_gap.start_timestamp());
    assert_eq!(sp_gap.end_timestamp(), sp_next.start_timestamp());
    assert_eq!(sp_gap.start_iso(), "2018-11-04T03:00:00Z");
    assert_eq!(sp_gap.end_iso(), "2018-11-05T02:00:00Z");
    assert_eq!(sp_gap.end_unix_secs() - sp_gap.start_unix_secs(), 23 * 3600);

    // 哈瓦那 2024-03-10 子夜春跳（00:00->01:00）与 2024-11-03 子夜秋回（01:00->00:00 重复）
    let havana = ViewerTimezone::new("America/Havana").unwrap();
    let h_spring = havana.day_utc_range("2024-03-10").unwrap();
    assert_eq!(
        h_spring.end_unix_secs() - h_spring.start_unix_secs(),
        23 * 3600
    );
    let h_fall = havana.day_utc_range("2024-11-03").unwrap();
    assert_eq!(h_fall.end_unix_secs() - h_fall.start_unix_secs(), 25 * 3600);
    assert_eq!(
        havana.day_utc_range("2024-11-02").unwrap().end_timestamp(),
        h_fall.start_timestamp()
    );

    // 萨摩亚 2011-12-30 跨越国际日期变更线整日跳过，得空区间 [t, t) 且前后严格拼接
    let apia = ViewerTimezone::new("Pacific/Apia").unwrap();
    let a_prev = apia.day_utc_range("2011-12-29").unwrap();
    let a_skip = apia.day_utc_range("2011-12-30").unwrap();
    let a_next = apia.day_utc_range("2011-12-31").unwrap();
    assert_eq!(a_prev.end_timestamp(), a_skip.start_timestamp());
    assert_eq!(a_skip.start_timestamp(), a_skip.end_timestamp());
    assert_eq!(a_skip.end_timestamp(), a_next.start_timestamp());
}

#[test]
fn server_side_formatting_and_local_utc_round_trip() {
    let sh = ViewerTimezone::new("Asia/Shanghai").unwrap();
    // 2026-09-05T11:22:33Z -> 1788607353
    assert_eq!(sh.format_datetime(1_788_607_353), "2026-09-05 19:22:33");
    assert_eq!(sh.format_date(1_788_607_353), "2026-09-05");
    assert_eq!(sh.format_millis(1_788_607_353_500), "2026-09-05 19:22:33");
    assert_eq!(
        sh.format_iso("2026-09-05T20:00:00Z").unwrap(),
        "2026-09-06 04:00:00"
    );
    assert_eq!(
        sh.format_strftime(1_788_607_353, "%m/%d %H:%M").unwrap(),
        "09/05 19:22"
    );

    // 表单双向转换与幂等性
    assert_eq!(
        sh.utc_iso_to_local_datetime("2026-09-05T11:22:00Z", false)
            .as_deref(),
        Some("2026-09-05T19:22")
    );
    assert_eq!(
        sh.utc_iso_to_local_datetime("2026-09-05T11:22:33Z", false)
            .as_deref(),
        Some("2026-09-05T19:22:33")
    );
    assert_eq!(
        sh.local_datetime_to_utc_iso("2026-09-05T19:22:33").unwrap(),
        "2026-09-05T11:22:33Z"
    );
    assert_eq!(
        sh.local_datetime_to_utc_iso("2026-09-05T11:22:33Z")
            .unwrap(),
        "2026-09-05T11:22:33Z"
    );
    assert_eq!(
        sh.utc_iso_to_local_date("2026-09-05T20:00:00Z").as_deref(),
        Some("2026-09-06")
    );
    assert_eq!(
        sh.local_date_to_utc_iso("2026-09-06").unwrap(),
        "2026-09-05T16:00:00Z"
    );

    // DST 春跳不存在时刻（2026-03-08T02:30 在纽约顺延至 03:30 EDT = 07:30Z）与秋回重复时刻（取早 EDT = 05:30Z）
    let ny = ViewerTimezone::new("America/New_York").unwrap();
    assert_eq!(
        ny.local_datetime_to_utc_iso("2026-03-08T02:30").unwrap(),
        "2026-03-08T07:30:00Z"
    );
    assert_eq!(
        ny.local_datetime_to_utc_iso("2026-11-01T01:30").unwrap(),
        "2026-11-01T05:30:00Z"
    );
}

#[test]
fn week_month_ranges_and_utc_bucket_rollups_handle_india_half_hour_and_dst() {
    let ny = ViewerTimezone::new("America/New_York").unwrap();
    // 2026-03-08（周日）所在自然周含春跳：周一 03-02 00:00 EST -> 下周一 03-09 00:00 EDT = 167 小时
    let spring_week = ny.week_utc_range("2026-03-08").unwrap();
    assert_eq!(spring_week.start_iso(), "2026-03-02T05:00:00Z");
    assert_eq!(spring_week.end_iso(), "2026-03-09T04:00:00Z");
    assert_eq!(
        spring_week.end_unix_secs() - spring_week.start_unix_secs(),
        167 * 3600
    );

    // 2026-11-01（周日）所在自然周含秋回：169 小时
    let fall_week = ny.week_utc_range("2026-11-01").unwrap();
    assert_eq!(
        fall_week.end_unix_secs() - fall_week.start_unix_secs(),
        169 * 3600
    );

    // 闰年 2 月与跨年 12 月
    let leap_feb = ViewerTimezone::utc().month_utc_range(2024, 2).unwrap();
    assert_eq!(leap_feb.start_iso(), "2024-02-01T00:00:00Z");
    assert_eq!(leap_feb.end_iso(), "2024-03-01T00:00:00Z");
    let dec = ViewerTimezone::utc().month_utc_range(2025, 12).unwrap();
    assert_eq!(dec.end_iso(), "2026-01-01T00:00:00Z");

    // 印度 UTC+05:30：30 分钟 UTC 桶重聚合自然日（2026-09-05 从 09-04T18:30Z 起共 48 个半小时桶）
    let ist = ViewerTimezone::new("Asia/Kolkata").unwrap();
    let ist_buckets = ist.day_utc_bucket_starts("2026-09-05", 1800).unwrap();
    assert_eq!(ist_buckets.len(), 48);
    assert_eq!(
        ist.bucket_local_date(ist_buckets[0] - 1800).unwrap(),
        "2026-09-04"
    );
    assert_eq!(ist.bucket_local_date(ist_buckets[0]).unwrap(), "2026-09-05");
    assert_eq!(
        ist.bucket_local_date(*ist_buckets.last().unwrap()).unwrap(),
        "2026-09-05"
    );

    // 混合两天半小时桶按印度时区重聚合
    let stream = vec![
        (ist_buckets[0] - 1800, 10_i64),
        (ist_buckets[0], 20_i64),
        (ist_buckets[1], 30_i64),
        (*ist_buckets.last().unwrap() + 1800, 40_i64),
    ];
    let rolled = ist
        .rollup_utc_buckets_by_day(stream, |acc, v| *acc += v)
        .unwrap();
    assert_eq!(rolled.get("2026-09-04"), Some(&10));
    assert_eq!(rolled.get("2026-09-05"), Some(&50));
    assert_eq!(rolled.get("2026-09-06"), Some(&40));

    // DST 春跳 23h 与秋回 25h 小时桶计数
    assert_eq!(
        ny.day_utc_bucket_starts("2026-03-08", 3600).unwrap().len(),
        23
    );
    assert_eq!(
        ny.day_utc_bucket_starts("2026-11-01", 3600).unwrap().len(),
        25
    );
}

const SAMPLE_ZONES: &[&str] = &[
    "UTC",
    "Asia/Shanghai",
    "Asia/Kolkata",
    "Asia/Kathmandu",
    "America/New_York",
    "America/Los_Angeles",
    "America/Sao_Paulo",
    "America/Havana",
    "Europe/London",
    "Australia/Sydney",
    "Pacific/Apia",
];

proptest! {
    #[test]
    fn consecutive_days_partition_utc_without_gaps_or_overlaps(
        zone_idx in 0usize..SAMPLE_ZONES.len(),
        year in 2010i16..=2035i16,
        ordinal in 1i16..=364i16,
    ) {
        let tz = ViewerTimezone::new(SAMPLE_ZONES[zone_idx]).unwrap();
        let d1 = Date::new(year, 1, 1)
            .unwrap()
            .checked_add(jiff::Span::new().days(i64::from(ordinal - 1)))
            .unwrap();
        let d2 = d1.tomorrow().unwrap();
        let s1 = format!("{:04}-{:02}-{:02}", d1.year(), d1.month(), d1.day());
        let s2 = format!("{:04}-{:02}-{:02}", d2.year(), d2.month(), d2.day());

        let r1 = tz.day_utc_range(&s1).unwrap();
        let r2 = tz.day_utc_range(&s2).unwrap();
        let both = tz.date_range_utc(&s1, &s2).unwrap();

        prop_assert!(r1.start_timestamp() <= r1.end_timestamp());
        prop_assert_eq!(r1.end_timestamp(), r2.start_timestamp());
        prop_assert_eq!(both.start_timestamp(), r1.start_timestamp());
        prop_assert_eq!(both.end_timestamp(), r2.end_timestamp());
    }
}
