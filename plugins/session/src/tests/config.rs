use crate::{SessionConfig, SessionExpiry};
use kxed_core::ConfigLoader;
use std::time::Duration;
use time::OffsetDateTime;
use tower_sessions::Expiry;

#[test]
fn zero_memory_capacity_is_rejected() {
    let repository = ConfigLoader::testing()
        .with_override("session.memory.max_capacity", 0)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<SessionConfig>()
        .err()
        .expect("zero memory capacity must fail");
    assert!(error.to_string().contains("memory.max_capacity"));
}

#[test]
fn anonymous_settings_have_precedence_bounds_and_redacted_errors() {
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.section::<SessionConfig>().unwrap();
    assert_eq!(config.anonymous.ttl, Duration::from_secs(3_600));
    assert_eq!(config.memory.max_capacity, 12_288);
    assert_eq!(config.memory.anonymous_max_capacity, 4_096);

    let layered = ConfigLoader::testing()
        .with_default("session.anonymous.ttl", "10m")
        .unwrap()
        .with_override("session.anonymous.ttl", "1m")
        .unwrap()
        .with_default("session.memory.anonymous_max_capacity", 128)
        .unwrap()
        .load()
        .unwrap();
    let config = layered.section::<SessionConfig>().unwrap();
    assert_eq!(config.anonymous.ttl, Duration::from_secs(60));
    assert_eq!(config.memory.anonymous_max_capacity, 128);

    for (path, value) in [
        ("session.anonymous.ttl", serde_json::json!("0s")),
        ("session.anonymous.ttl", serde_json::json!("366days")),
        ("session.anonymous.ttl", serde_json::json!(60)),
        (
            "session.memory.anonymous_max_capacity",
            serde_json::json!(0),
        ),
        (
            "session.memory.anonymous_max_capacity",
            serde_json::json!(1_000_001),
        ),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, &value)
            .unwrap()
            .load()
            .unwrap();
        assert!(
            repository.section::<SessionConfig>().is_err(),
            "{path}={value}"
        );
    }

    let secret = "confidential-anonymous-setting";
    for path in [
        "session.anonymous.ttl",
        "session.memory.anonymous_max_capacity",
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, secret)
            .unwrap()
            .load()
            .unwrap();
        let message = repository
            .section::<SessionConfig>()
            .err()
            .expect("a non-numeric anonymous setting must fail")
            .to_string();
        assert!(!message.contains(secret), "{message}");
    }

    let typo = ConfigLoader::testing()
        .with_override("session.anonymous.ttl_second", 60)
        .unwrap()
        .load()
        .unwrap();
    assert!(typo.section::<SessionConfig>().is_err());
}

#[test]
fn unit_suffixed_duration_keys_are_rejected() {
    for (path, value) in [
        ("session.backend_timeout_ms", 5_000_u64),
        ("session.anonymous.ttl_seconds", 3_600),
        ("session.expiry.seconds", 86_400),
    ] {
        let message = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap()
            .section::<SessionConfig>()
            .err()
            .unwrap_or_else(|| panic!("{path} must fail closed"))
            .to_string();
        let leaf = path.rsplit('.').next().unwrap();
        assert!(message.contains(leaf), "{message}");
    }
}

#[test]
fn inactivity_expiry_reads_a_humantime_duration() {
    let repository = ConfigLoader::testing()
        .with_override("session.expiry.duration", "2h")
        .unwrap()
        .load()
        .unwrap();
    let config = repository.section::<SessionConfig>().unwrap();
    let Expiry::OnInactivity(duration) = config.expiry.into_tower().unwrap() else {
        panic!("on_inactivity must map to Expiry::OnInactivity");
    };
    assert_eq!(duration, time::Duration::hours(2));
}

#[test]
fn oversized_cookie_fields_and_noncanonical_domain_are_rejected() {
    for (path, value) in [
        ("session.cookie.name", "n".repeat(129)),
        ("session.cookie.path", format!("/{}", "p".repeat(1_024))),
        ("session.cookie.domain", ".example.com".to_owned()),
        ("session.cookie.domain", "bad_label.example".to_owned()),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.section::<SessionConfig>().is_err(), "{path}");
    }
}

#[test]
fn cookie_key_and_expiry_boundaries_are_rejected() {
    let key = ConfigLoader::testing()
        .with_override("session.cookie.protection.mode", "signed")
        .unwrap()
        .with_override("session.cookie.protection.key_base64", "secret key")
        .unwrap()
        .load()
        .unwrap();
    let message = key
        .section::<SessionConfig>()
        .err()
        .expect("whitespace key must fail")
        .to_string();
    assert!(message.contains("contains whitespace"), "{message}");

    let oversized_key = ConfigLoader::testing()
        .with_override("session.cookie.protection.mode", "private")
        .unwrap()
        .with_override("session.cookie.protection.key_base64", "a".repeat(4_097))
        .unwrap()
        .load()
        .unwrap();
    let message = oversized_key
        .section::<SessionConfig>()
        .err()
        .expect("oversized key must fail")
        .to_string();
    assert!(message.contains("exceeds 4096 bytes"), "{message}");

    let relative = ConfigLoader::testing()
        .with_override("session.expiry.duration", "366days")
        .unwrap()
        .load()
        .unwrap();
    assert!(relative.section::<SessionConfig>().is_err());

    let absolute = ConfigLoader::testing()
        .with_override("session.expiry.kind", "at_unix_timestamp")
        .unwrap()
        .with_override(
            "session.expiry.unix_timestamp",
            OffsetDateTime::now_utc().unix_timestamp() + 31_557_601,
        )
        .unwrap()
        .load()
        .unwrap();
    assert!(absolute.section::<SessionConfig>().is_err());
}

#[test]
fn unsafe_same_site_configuration_is_rejected() {
    let repository = ConfigLoader::testing()
        .with_override("session.cookie.same_site", "none")
        .unwrap()
        .with_override("session.cookie.secure", false)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<SessionConfig>()
        .err()
        .expect("unsafe SameSite configuration must fail");
    assert!(error.to_string().contains("SameSite=None"));
}

#[test]
fn expiry_fields_that_do_not_match_the_kind_fail_closed() {
    let mismatched = ConfigLoader::testing()
        .with_override(
            "session.expiry.unix_timestamp",
            OffsetDateTime::now_utc().unix_timestamp() + 600,
        )
        .unwrap()
        .load()
        .unwrap();
    let message = mismatched
        .section::<SessionConfig>()
        .err()
        .expect("unix_timestamp without at_unix_timestamp must fail")
        .to_string();
    assert!(message.contains("session"), "{message}");

    let typo = ConfigLoader::testing()
        .with_override("session.expiry.second", 600)
        .unwrap()
        .load()
        .unwrap();
    assert!(typo.section::<SessionConfig>().is_err());
}

#[test]
fn cookie_protection_key_typo_fails_closed() {
    let repository = ConfigLoader::testing()
        .with_override("session.cookie.protection.mode", "signed")
        .unwrap()
        .with_override("session.cookie.protection.key_base_64", "AAAA")
        .unwrap()
        .load()
        .unwrap();
    assert!(repository.section::<SessionConfig>().is_err());
}

#[test]
fn absolute_expiry_round_trips_into_the_tower_expiry() {
    let unix_timestamp = OffsetDateTime::now_utc().unix_timestamp() + 3_600;
    let repository = ConfigLoader::testing()
        .with_override("session.expiry.kind", "at_unix_timestamp")
        .unwrap()
        .with_override("session.expiry.unix_timestamp", unix_timestamp)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.section::<SessionConfig>().unwrap();
    assert!(matches!(
        config.expiry,
        SessionExpiry::AtUnixTimestamp {
            unix_timestamp: parsed
        } if parsed == unix_timestamp
    ));
    let Expiry::AtDateTime(moment) = config.expiry.into_tower().unwrap() else {
        panic!("at_unix_timestamp must map to Expiry::AtDateTime");
    };
    assert_eq!(moment.unix_timestamp(), unix_timestamp);
}
