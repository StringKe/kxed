use super::*;

#[test]
fn iana_timezone_validation_and_normalization_work_for_common_zones() {
    assert_eq!(normalize_iana_timezone("Asia/Dubai").unwrap(), "Asia/Dubai");
    assert_eq!(normalize_iana_timezone("  UTC  ").unwrap(), "UTC");
    assert_eq!(
        normalize_iana_timezone("America/New_York").unwrap(),
        "America/New_York"
    );
    assert!(is_valid_iana_timezone("Asia/Kolkata"));
    assert!(!is_valid_iana_timezone(""));
    assert!(!is_valid_iana_timezone("   "));
    assert!(!is_valid_iana_timezone("Mars/Phobos"));
}

#[test]
fn now_unix_secs_i64_matches_u64_clock() {
    let before = now_unix_secs_u64();
    let current = now_unix_secs_i64();
    let after = now_unix_secs_u64();
    assert!(current > 0);
    let current_u64 = u64::try_from(current).unwrap();
    assert!((before..=after).contains(&current_u64));
}
