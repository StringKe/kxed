use super::{format_duration, parse_duration, Error};
use std::time::Duration;

fn parsed(text: &str) -> Duration {
    parse_duration(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[test]
fn units_accept_short_and_long_spellings() {
    assert_eq!(parsed("17ns"), Duration::new(0, 17));
    assert_eq!(parsed("17nanos"), Duration::new(0, 17));
    assert_eq!(parsed("3usec"), Duration::new(0, 3_000));
    assert_eq!(parsed("78us"), Duration::new(0, 78_000));
    assert_eq!(parsed("163µs"), Duration::new(0, 163_000));
    assert_eq!(parsed("31msec"), Duration::new(0, 31_000_000));
    assert_eq!(parsed("6ms"), Duration::new(0, 6_000_000));
    assert_eq!(parsed("3000s"), Duration::new(3000, 0));
    assert_eq!(parsed("50seconds"), Duration::new(50, 0));
    assert_eq!(parsed("12min"), Duration::new(720, 0));
    assert_eq!(parsed("7hrs"), Duration::new(25_200, 0));
    assert_eq!(parsed("2days"), Duration::new(172_800, 0));
    assert_eq!(parsed("7weeks"), Duration::new(4_233_600, 0));
    assert_eq!(parsed("3months"), Duration::new(3 * 2_630_016, 0));
    assert_eq!(parsed("15yrs"), Duration::new(15 * 31_557_600, 0));
}

#[test]
fn spans_concatenate_with_or_without_spaces() {
    assert_eq!(parsed("2h 37min"), Duration::new(9_420, 0));
    assert_eq!(parsed("2h37min"), Duration::new(9_420, 0));
    assert_eq!(parsed("1day 2h 3m 4s"), Duration::new(93_784, 0));
    assert_eq!(parsed("0"), Duration::ZERO);
    assert_eq!(parsed("0s"), Duration::ZERO);
}

#[test]
fn fractional_values_truncate_to_nanoseconds() {
    assert_eq!(parsed("4.2s"), Duration::new(4, 200_000_000));
    assert_eq!(parsed("0.5ms"), Duration::new(0, 500_000));
    assert_eq!(parsed("1.5min"), Duration::new(90, 0));
}

#[test]
fn invalid_text_names_the_reason() {
    assert!(matches!(parse_duration(""), Err(Error::Empty)));
    assert!(matches!(parse_duration("  "), Err(Error::Empty)));
    assert!(matches!(parse_duration("s"), Err(Error::NumberExpected(0))));
    assert!(matches!(parse_duration("5x"), Err(Error::UnknownUnit(_))));
    assert!(matches!(
        parse_duration("1."),
        Err(Error::InvalidCharacter(_))
    ));
    assert!(matches!(
        parse_duration("0.5ns"),
        Err(Error::NumberOverflow)
    ));
}

#[test]
fn integers_past_u64_overflow_instead_of_wrapping() {
    assert!(matches!(
        parse_duration("18446744073709551616s"),
        Err(Error::NumberOverflow)
    ));
    assert!(matches!(
        parse_duration("18446744073709551615y"),
        Err(Error::NumberOverflow)
    ));
}

#[test]
fn formatting_is_the_inverse_of_parsing() {
    for text in [
        "2h 37m",
        "32ms",
        "1year",
        "1day 2h 3m 4s",
        "5m 1ms",
        "1h 30m",
        "500ms",
        "24h",
    ] {
        let formatted = format_duration(parsed(text)).to_string();
        assert_eq!(parsed(&formatted), parsed(text), "{text} -> {formatted}");
    }
    assert_eq!(format_duration(Duration::ZERO).to_string(), "0s");
    assert_eq!(
        format_duration(Duration::new(9_420, 0)).to_string(),
        "2h 37m"
    );
    assert_eq!(
        format_duration(Duration::new(0, 32_000_000)).to_string(),
        "32ms"
    );
    assert_eq!(
        format_duration(Duration::new(31_557_600, 0)).to_string(),
        "1year"
    );
}

#[test]
#[ignore = "manual release microbenchmark for parse_duration"]
fn bench_parse_duration_hotpaths() {
    use std::hint::black_box;
    use std::time::Instant;
    let inputs = ["1h 30m 45s", "250ms", "1.5s", "7d 12h", "163µs"];
    let iters = 200_000usize;
    let started = Instant::now();
    for _ in 0..iters {
        for input in inputs {
            let parsed = parse_duration(black_box(input)).unwrap();
            black_box(parsed);
        }
    }
    let total_ops = iters * inputs.len();
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "PARSE_DURATION ops={total_ops} total_ms={ms:.3} per_op_ns={:.2}",
        ms * 1_000_000.0 / total_ops as f64
    );
}
