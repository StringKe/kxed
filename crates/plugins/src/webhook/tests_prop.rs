use super::*;
use crate::proptest_support::run_cases;
use kxed_core::http::{HeaderMap, HeaderName, HeaderValue};
use std::time::Duration;

#[test]
fn prop_webhook_signer_round_trip() {
    run_cases(256, 0x5748_5349_474e, |rng, seed| {
        let secret = rng.ident(12, 48);
        let body = rng.bytes(512);
        let ts = 1_000_000_000u64 + (rng.next_u64() % 1_000_000_000u64);
        let signer = WebhookSigner::new(&secret).expect("signer");
        let headers = signer.sign_at(&body, ts, "msg_prop");
        assert!(
            signer.verify_at(&headers, &body, ts).is_ok(),
            "signature verification failed for seed {seed}"
        );
    });
}

#[test]
fn prop_mask_headers_redacts_sensitive_values() {
    run_cases(256, 0x4d41_534b_4844, |rng, seed| {
        let secret_val = rng.ident(12, 48);
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("authorization"),
            HeaderValue::from_str(&format!("Bearer {secret_val}")).unwrap(),
        );
        headers.insert(
            HeaderName::from_static("x-webhook-secret"),
            HeaderValue::from_str(&secret_val).unwrap(),
        );
        headers.insert(
            HeaderName::from_static("x-custom-id"),
            HeaderValue::from_static("ok-value"),
        );
        let masked = mask_headers(&headers);
        assert_eq!(
            masked.get("authorization").map(String::as_str),
            Some(REDACTED_HEADER_VALUE),
            "authorization leaked for seed {seed}"
        );
        assert_eq!(
            masked.get("x-webhook-secret").map(String::as_str),
            Some(REDACTED_HEADER_VALUE),
            "secret leaked for seed {seed}"
        );
        assert_eq!(
            masked.get("x-custom-id").map(String::as_str),
            Some("ok-value")
        );
    });
}

#[test]
fn prop_backoff_is_monotonic_and_capped() {
    run_cases(256, 0x4241_434b_4f46, |rng, seed| {
        let base_ms = rng.range(1, 10_000) as u64;
        let max_ms = rng.range(10_000, 120_000) as u64;
        let attempt = rng.range(1, 16) as u32;
        let policy = WebhookBackoffPolicy {
            base_delay: Duration::from_millis(base_ms),
            max_delay: Duration::from_millis(max_ms),
            ..WebhookBackoffPolicy::default()
        };
        let current = policy.delay_for_attempt(attempt);
        let next = policy.delay_for_attempt(attempt + 1);
        assert!(current <= policy.max_delay, "seed {seed}");
        assert!(next <= policy.max_delay, "seed {seed}");
        assert!(current <= next, "seed {seed}");
    });
}
