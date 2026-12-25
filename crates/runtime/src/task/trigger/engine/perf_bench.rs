use super::Schedule;
use jiff::civil::DateTime;
use std::hint::black_box;
use std::str::FromStr;
use std::time::Instant;

fn at(text: &str) -> DateTime {
    DateTime::from_str(text).unwrap()
}

fn next(expression: &str, start: &str) -> Vec<String> {
    let schedule = Schedule::parse(expression).unwrap();
    let mut cursor = at(start);
    let mut out = Vec::new();
    for _ in 0..4 {
        let Some(found) = schedule.next_after(cursor) else {
            break;
        };
        out.push(found.to_string());
        cursor = found;
    }
    out
}

#[test]
fn a_seven_field_expression_advances_to_the_next_value() {
    assert_eq!(
        next("0 0 9 * * * *", "2026-09-26T12:00:00")[0],
        "2026-09-27T09:00:00"
    );
}

#[test]
fn an_unrestricted_day_of_week_does_not_narrow_the_day() {
    assert_eq!(
        next("0 0 0 1 1 * *", "2026-06-01T00:00:00"),
        [
            "2027-01-01T00:00:00",
            "2028-01-01T00:00:00",
            "2029-01-01T00:00:00",
            "2030-01-01T00:00:00"
        ]
    );
}

#[test]
fn day_and_weekday_must_both_match() {
    // 2026-09-26 是周六；每月 26 日里最近的一个周一是 2026-10-26。
    let fires = next("0 0 0 26 * MON *", "2026-09-01T00:00:00");
    assert_eq!(fires[0], "2026-10-26T00:00:00");
    // 去掉星期限制后每个月的 26 日都触发，证明前一个用例里星期确实在收窄结果。
    assert_eq!(
        next("0 0 0 26 * * *", "2026-09-01T00:00:00"),
        [
            "2026-09-26T00:00:00",
            "2026-10-26T00:00:00",
            "2026-11-26T00:00:00",
            "2026-12-26T00:00:00"
        ]
    );
}

#[test]
fn stepped_fields_advance_by_the_step() {
    assert_eq!(
        next("0 */15 * * * * *", "2026-09-26T12:07:00"),
        [
            "2026-09-26T12:15:00",
            "2026-09-26T12:30:00",
            "2026-09-26T12:45:00",
            "2026-09-26T13:00:00"
        ]
    );
}

#[test]
fn previous_walks_backwards_to_the_same_values() {
    let schedule = Schedule::parse("0 */15 * * * * *").unwrap();
    let mut cursor = at("2026-09-26T13:00:00");
    let mut back = Vec::new();
    for _ in 0..4 {
        let found = schedule
            .previous_at_or_before(
                cursor
                    .checked_sub(jiff::SignedDuration::from_secs(1))
                    .unwrap(),
            )
            .unwrap();
        back.push(found.to_string());
        cursor = found;
    }
    assert_eq!(
        back,
        [
            "2026-09-26T12:45:00",
            "2026-09-26T12:30:00",
            "2026-09-26T12:15:00",
            "2026-09-26T12:00:00"
        ]
    );
}

#[test]
fn a_year_field_bounds_the_search() {
    assert_eq!(
        next("0 0 0 1 1 * 2027", "2026-06-01T00:00:00"),
        ["2027-01-01T00:00:00"]
    );
}

#[test]
fn leap_day_future_year_and_impossible_dates_match_exact_calendar() {
    assert_eq!(
        next("0 0 0 29 2 * *", "2026-06-01T00:00:00"),
        [
            "2028-02-29T00:00:00",
            "2032-02-29T00:00:00",
            "2036-02-29T00:00:00",
            "2040-02-29T00:00:00"
        ]
    );
    assert_eq!(
        next("0 0 0 1 1 * 2099", "2026-06-01T00:00:00"),
        ["2099-01-01T00:00:00"]
    );
    assert!(
        Schedule::parse("0 0 0 31 2 * *")
            .unwrap()
            .next_after(at("2026-06-01T00:00:00"))
            .is_none()
    );
    assert_eq!(
        Schedule::parse("0 0 0 29 2 * *")
            .unwrap()
            .previous_at_or_before(at("2026-06-01T00:00:00"))
            .unwrap()
            .to_string(),
        "2024-02-29T00:00:00"
    );
}

#[test]
fn equivalent_spellings_fire_at_the_same_times() {
    let stepped = Schedule::parse("0 */2 * * * * *").unwrap();
    let listed = Schedule::parse("0 0,2,4,6,8,10,12,14,16,18,20,22,24,26,28,30,32,34,36,38,40,42,44,46,48,50,52,54,56,58 * * * * *").unwrap();
    assert!(stepped.same_occurrences(&listed));
    let other = Schedule::parse("0 */3 * * * * *").unwrap();
    assert!(!stepped.same_occurrences(&other));
}

/// INV-05b 反例：4 月无 31 日，两表达式触发集合完全一致，但按字段相等判定的 same_occurrences 返回 false。
#[test]
fn counterexample_calendar_equivalent_schedules_report_not_same_occurrences() {
    let april_30 = Schedule::parse("0 0 0 30 4 * *").unwrap();
    let april_30_31 = Schedule::parse("0 0 0 30,31 4 * *").unwrap();
    assert_eq!(
        next("0 0 0 30 4 * *", "2026-01-01T00:00:00"),
        next("0 0 0 30,31 4 * *", "2026-01-01T00:00:00")
    );
    assert!(!april_30.same_occurrences(&april_30_31));
}

#[test]
#[ignore = "manual release microbenchmark for cron schedule advancement"]
fn bench_cron_schedule_hotpaths() {
    let start = at("2026-06-01T09:00:01");
    let cases: [(&str, &str, usize, bool); 6] = [
        ("CRON_DAILY_NEXT", "0 0 9 * * * *", 50_000, true),
        ("CRON_YEARLY_NEXT", "0 0 0 1 1 * *", 5_000, true),
        ("CRON_LEAP_NEXT", "0 0 0 29 2 * *", 1_000, true),
        ("CRON_FUTURE_YEAR", "0 0 0 1 1 * 2099", 200, true),
        ("CRON_IMPOSSIBLE", "0 0 0 31 2 * *", 50, true),
        ("CRON_YEARLY_PREV", "0 0 0 1 1 * *", 5_000, false),
    ];
    for (label, expr, iters, forward) in cases {
        let schedule = Schedule::parse(expr).unwrap();
        let started = Instant::now();
        for _ in 0..iters {
            let out = if forward {
                schedule.next_after(black_box(start))
            } else {
                schedule.previous_at_or_before(black_box(start))
            };
            black_box(out);
        }
        let ms = started.elapsed().as_secs_f64() * 1_000.0;
        println!(
            "{label} iters={iters} total_ms={ms:.3} per_op_us={:.4}",
            ms * 1_000.0 / iters as f64
        );
    }
}
