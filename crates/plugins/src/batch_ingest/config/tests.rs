use super::{BatchIngestConfig, BatchPipelineOptions, DeadLetterPolicy, validate_pipeline_name};
use kxed_core::ConfigLoader;

#[test]
fn loaded_defaults_match_default_batch_ingest_config() {
    let loaded = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<BatchIngestConfig>()
        .unwrap();
    assert_eq!(*loaded, BatchIngestConfig::default());
    assert_eq!(loaded.dead_letter_policy, DeadLetterPolicy::LogAndDrop);
}

#[test]
fn pipeline_options_override_dead_letter_policy() {
    let base = BatchIngestConfig::default();
    let resolved = BatchPipelineOptions::new()
        .with_dead_letter_policy(DeadLetterPolicy::RequireSink)
        .resolve(&base)
        .unwrap();
    assert_eq!(resolved.dead_letter_policy, DeadLetterPolicy::RequireSink);
}

#[test]
fn pipeline_builders_replace_only_the_requested_field() {
    use super::{BackpressurePolicy, BatchIngestBackendKind};
    use crate::batch_ingest::disk_spool::DiskSpoolOptions;
    use std::time::Duration;

    let base = BatchIngestConfig {
        redis_key_prefix: "tenant:".to_owned(),
        ..Default::default()
    };
    assert_eq!(BatchPipelineOptions::new().resolve(&base).unwrap(), base);
    macro_rules! check {
        ($method:ident, $field:ident, $value:expr) => {{
            let mut expected = base.clone();
            expected.$field = $value;
            assert_ne!(expected, base);
            let options = BatchPipelineOptions::new().$method($value);
            assert_eq!(options.resolve(&base).unwrap(), expected);
        }};
    }
    check!(with_backend, backend, BatchIngestBackendKind::Redis);
    check!(with_max_batch_items, max_batch_items, 17);
    check!(with_max_batch_bytes, max_batch_bytes, 512);
    check!(
        with_flush_interval,
        flush_interval,
        Duration::from_millis(13)
    );
    check!(with_max_buffered_items, max_buffered_items, 1024);
    check!(with_max_buffered_bytes, max_buffered_bytes, 2 << 20);
    check!(with_backpressure, backpressure, BackpressurePolicy::Wait);
    check!(with_wait_timeout, wait_timeout, Duration::from_secs(11));
    check!(with_max_retries, max_retries, 0);
    check!(
        with_initial_backoff,
        initial_backoff,
        Duration::from_millis(8)
    );
    check!(with_max_backoff, max_backoff, Duration::from_secs(4));
    check!(with_isolate_poisoned, isolate_poisoned, false);
    check!(
        with_dead_letter_policy,
        dead_letter_policy,
        DeadLetterPolicy::RequireSink
    );
    check!(with_drain_timeout, drain_timeout, Duration::from_secs(7));
    check!(with_redis_stream_max_len, redis_stream_max_len, 847);
    check!(
        with_redis_consumer_group,
        redis_consumer_group,
        "group-a".to_owned()
    );
    check!(
        with_redis_claim_idle_timeout,
        redis_claim_idle_timeout,
        Duration::from_secs(2)
    );
    check!(
        with_redis_poll_interval,
        redis_poll_interval,
        Duration::from_millis(43)
    );
    let disk = DiskSpoolOptions::new("spool");
    let options = BatchPipelineOptions::new().with_disk_spool(disk.clone());
    assert_eq!(
        options.resolve(&base).unwrap().backend,
        BatchIngestBackendKind::DiskSpool
    );
    assert_eq!(options.disk_spool, Some(disk));
    assert!(
        options
            .with_redis_consumer_group("bad name")
            .resolve(&base)
            .is_err()
    );
}

#[test]
fn pipeline_options_reject_buffer_smaller_than_batch() {
    let base = BatchIngestConfig::default();
    let bad = BatchPipelineOptions::new()
        .with_max_batch_items(200)
        .with_max_buffered_items(100);
    assert!(bad.resolve(&base).is_err());
}

#[test]
fn backend_kind_accepts_valkey_alias() {
    use super::BatchIngestBackendKind;
    for (value, expected) in [
        ("memory", BatchIngestBackendKind::Memory),
        ("redis", BatchIngestBackendKind::Redis),
        ("valkey", BatchIngestBackendKind::Redis),
    ] {
        let loaded = ConfigLoader::testing()
            .with_override("batch_ingest.backend", value)
            .unwrap()
            .load()
            .unwrap()
            .config::<BatchIngestConfig>()
            .unwrap();
        assert_eq!(loaded.backend, expected, "value={value}");
    }
}

#[test]
fn pipeline_name_validation_accepts_safe_slugs_and_rejects_invalid_ones() {
    assert!(validate_pipeline_name("events").is_ok());
    assert!(validate_pipeline_name("audit_log-1").is_ok());
    assert!(validate_pipeline_name("").is_err());
    assert!(validate_pipeline_name("Events").is_err());
    assert!(validate_pipeline_name("_leading").is_err());
    assert!(validate_pipeline_name("bad space").is_err());
}
