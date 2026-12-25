use super::options::parse;
use super::rate_limit::{
    BatchAction, DEFAULT_RETRY_WAIT_SECS, EXISTING_CRATE_BURST_LIMIT, EXISTING_CRATE_PACING_SECS,
    NEW_CRATE_BURST_LIMIT, NEW_CRATE_PACING_SECS, PacingState, RETRY_SAFETY_BUFFER_SECS,
    compute_retry_wait, decide_after_rate_limit, is_already_uploaded, is_rate_limited,
    parse_try_again_after, start_after_wait,
};
use super::registry::sparse_index_url;
use super::summary::{PublishSummary, write_github_output, write_github_summary};
use crate::manifest_check::version::ReleaseStage;
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn sparse_index_urls_follow_cargo_prefix_rules() {
    assert_eq!(
        sparse_index_url("kxed"),
        "https://index.crates.io/kx/ed/kxed"
    );
    assert_eq!(
        sparse_index_url("kxed-core"),
        "https://index.crates.io/kx/ed/kxed-core"
    );
}

#[test]
fn options_parse_all_three_stages_budget_flags_and_reject_conflicts() {
    let to_args = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let alpha = parse(&to_args(&[
        "--alpha",
        "--dry-run",
        "--from-layer",
        "3",
        "--tag",
        "v0.0.1-alpha",
        "--max-runtime-minutes",
        "300",
        "--max-new-crates",
        "5",
        "--start-after-epoch",
        "1795778428",
    ]))
    .unwrap();
    assert_eq!(alpha.stage, Some(ReleaseStage::Alpha));
    assert!(alpha.dry_run);
    assert_eq!(alpha.from_layer, 3);
    assert_eq!(alpha.max_runtime_minutes, 300);
    assert_eq!(alpha.max_new_crates, Some(5));
    assert_eq!(alpha.start_after_epoch, 1_795_778_428);

    assert_eq!(
        parse(&to_args(&["--alpha", "--start-after-epoch", ""]))
            .unwrap()
            .start_after_epoch,
        0
    );
    assert_eq!(
        parse(&to_args(&["--beta"])).unwrap().stage,
        Some(ReleaseStage::Beta)
    );
    assert_eq!(
        parse(&to_args(&["--stable"])).unwrap().stage,
        Some(ReleaseStage::Stable)
    );
    assert_eq!(
        parse(&to_args(&["--stage", "beta"])).unwrap().stage,
        Some(ReleaseStage::Beta)
    );
    assert!(parse(&to_args(&["--alpha", "--stable"])).is_err());
    assert!(parse(&to_args(&["--alpha", "--max-new-crates", "0"])).is_err());
}

#[test]
fn parses_rfc2822_and_iso_try_again_after_timestamps() {
    let rfc_err = "error: the remote server responded with an error (status 429 Too Many Requests): You have published too many new crates in a short period of time. Please try again after Sat, 28 Nov 2026 11:20:28 GMT or email help@crates.io";
    assert!(is_rate_limited(rfc_err));
    let (rfc_time, rfc_label) = parse_try_again_after(rfc_err).expect("RFC2822 timestamp");
    assert_eq!(rfc_label, "28 Nov 2026 11:20:28 GMT");

    let iso_err = "status 429 Too Many Requests: Please try again after 2026-11-28 11:20:28 GMT.";
    assert!(is_rate_limited(iso_err));
    let (iso_time, iso_label) = parse_try_again_after(iso_err).expect("ISO GMT timestamp");
    assert_eq!(iso_label, "2026-11-28 11:20:28 GMT");
    assert_eq!(rfc_time, iso_time);

    let now = rfc_time - Duration::from_secs(300);
    let wait = compute_retry_wait(rfc_err, now);
    assert!(wait.parsed);
    assert_eq!(
        wait.wait,
        Duration::from_secs(300 + RETRY_SAFETY_BUFFER_SECS)
    );
    assert!(wait.retry_epoch > 0);
}

#[test]
fn falls_back_to_default_wait_when_timestamp_is_unparseable() {
    let err = "error: status 429 Too Many Requests: rate limit exceeded";
    assert!(is_rate_limited(err));
    assert!(!is_rate_limited(
        "error: status 403 Forbidden: invalid token"
    ));
    assert!(is_already_uploaded(
        "crate version `0.0.1-alpha` is already uploaded"
    ));

    let wait = compute_retry_wait(err, UNIX_EPOCH + Duration::from_secs(1_000_000));
    assert!(!wait.parsed);
    assert_eq!(
        wait.wait,
        Duration::from_secs(DEFAULT_RETRY_WAIT_SECS + RETRY_SAFETY_BUFFER_SECS)
    );
    assert_eq!(
        wait.retry_epoch,
        1_000_000 + DEFAULT_RETRY_WAIT_SECS + RETRY_SAFETY_BUFFER_SECS
    );
}

#[test]
fn leaky_bucket_pacing_gates_new_and_existing_crates_and_start_after() {
    let base = UNIX_EPOCH + Duration::from_secs(2_000_000);
    assert!(start_after_wait(0, base).is_none());
    assert!(start_after_wait(1_999_999, base).is_none());
    let handoff = start_after_wait(2_000_120, base).unwrap();
    assert_eq!(handoff.wait, Duration::from_secs(120));
    assert_eq!(handoff.retry_epoch, 2_000_120);

    let mut pacing = PacingState::default();
    for i in 0..NEW_CRATE_BURST_LIMIT {
        assert!(
            pacing
                .pacing_wait(true, base + Duration::from_secs(i as u64))
                .is_none()
        );
        pacing.record_success(true, base + Duration::from_secs(i as u64));
    }
    let after_burst = base + Duration::from_secs(NEW_CRATE_BURST_LIMIT as u64 + 10);
    let pace = pacing.pacing_wait(true, after_burst).unwrap();
    assert_eq!(pace.wait, Duration::from_secs(NEW_CRATE_PACING_SECS - 11));

    assert!(pacing.pacing_wait(false, after_burst).is_none());
    pacing.record_rate_limit(false);
    pacing.record_success(false, after_burst);
    let existing_pace = pacing
        .pacing_wait(false, after_burst + Duration::from_secs(20))
        .unwrap();
    assert_eq!(
        existing_pace.wait,
        Duration::from_secs(EXISTING_CRATE_PACING_SECS - 20)
    );

    let mut existing_burst = PacingState::default();
    for i in 0..EXISTING_CRATE_BURST_LIMIT {
        existing_burst.record_success(false, base + Duration::from_secs(i as u64));
        if i + 1 < EXISTING_CRATE_BURST_LIMIT {
            assert!(
                existing_burst
                    .pacing_wait(false, base + Duration::from_secs(i as u64 + 1))
                    .is_none()
            );
        }
    }
    let after_existing_burst = base + Duration::from_secs(EXISTING_CRATE_BURST_LIMIT as u64);
    let burst_pace = existing_burst
        .pacing_wait(false, after_existing_burst + Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        burst_pace.wait,
        Duration::from_secs(EXISTING_CRATE_PACING_SECS - 11)
    );
}

#[test]
fn decides_wait_or_graceful_stop_against_runtime_budget() {
    let err = "status 429 Too Many Requests: Please try again after 2026-11-28 11:20:28 GMT";
    let (target, _) = parse_try_again_after(err).unwrap();
    let retry = compute_retry_wait(err, target - Duration::from_secs(600));
    assert_eq!(retry.wait, Duration::from_secs(610));

    let unlimited = decide_after_rate_limit(Duration::from_secs(7200), None, &retry);
    assert!(matches!(unlimited, BatchAction::WaitAndRetry { .. }));

    let within = decide_after_rate_limit(
        Duration::from_secs(1000),
        Some(Duration::from_secs(18_000)),
        &retry,
    );
    assert!(matches!(within, BatchAction::WaitAndRetry { .. }));

    let exceeded = decide_after_rate_limit(
        Duration::from_secs(17_500),
        Some(Duration::from_secs(18_000)),
        &retry,
    );
    assert!(matches!(
        exceeded,
        BatchAction::StopGracefully {
            retry_epoch: Some(_),
            ..
        }
    ));
}

#[test]
fn writes_github_output_and_step_summary_for_partial_and_complete_runs() {
    let dir = tempfile::tempdir().unwrap();
    let output_path = dir.path().join("github_output.txt");
    let summary_path = dir.path().join("step_summary.md");
    let partial = PublishSummary {
        version: "0.0.1-alpha".to_owned(),
        stage: "alpha".to_owned(),
        all_published: false,
        published_count: 5,
        skipped_count: 2,
        remaining: vec!["kxed-i18n".to_owned(), "kxed".to_owned()],
        stop_reason: Some("budget reached".to_owned()),
        next_retry_after: Some("2026-11-28 11:20:28 GMT".to_owned()),
        next_retry_epoch: Some(1_795_778_438),
    };
    write_github_output(&output_path, &partial).unwrap();
    write_github_summary(&summary_path, &partial).unwrap();

    let out = std::fs::read_to_string(&output_path).unwrap();
    assert!(out.contains("all_published=false\n"), "{out}");
    assert!(out.contains("published_count=5\n"), "{out}");
    assert!(out.contains("skipped_count=2\n"), "{out}");
    assert!(out.contains("remaining_count=2\n"), "{out}");
    assert!(
        out.contains("next_retry_after=2026-11-28 11:20:28 GMT\n"),
        "{out}"
    );
    assert!(out.contains("next_retry_epoch=1795778438\n"), "{out}");

    let md = std::fs::read_to_string(&summary_path).unwrap();
    assert!(md.contains("`kxed-i18n`"), "{md}");
    assert!(md.contains("`kxed`"), "{md}");
    assert!(md.contains("budget reached"), "{md}");
}
