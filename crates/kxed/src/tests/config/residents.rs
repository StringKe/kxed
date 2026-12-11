use super::*;

#[test]
fn residents_defaults_match_the_crate_level_defaults() {
    let repository = ConfigLoader::testing().load().unwrap();
    let resident = RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .resident;
    assert_eq!(
        resident,
        kxed_runtime::resident::ResidentSettings::default()
    );
}

#[test]
fn residents_source_precedence_layers_defaults_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/residents.toml"),
        "[capacity]\ninstances = 2000\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__RESIDENTS__CAPACITY__INSTANCES=3000\n",
    )
    .unwrap();

    // 只有 defaults：内置默认值。
    let defaults_only = ConfigLoader::testing().root(root.path()).load().unwrap();
    assert_eq!(
        RuntimeConfig::from_repository(defaults_only)
            .unwrap()
            .into_parts()
            .resident
            .capacity_instances,
        kxed_runtime::resident::ResidentSettings::default().capacity_instances
    );

    // defaults -> 文件：文件层覆盖内置默认值。
    let with_file = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();
    assert_eq!(
        RuntimeConfig::from_repository(with_file)
            .unwrap()
            .into_parts()
            .resident
            .capacity_instances,
        2000
    );

    // defaults -> 文件 -> KXED__RESIDENTS__*：环境变量覆盖文件层。
    let with_env = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .load()
        .unwrap();
    assert_eq!(
        RuntimeConfig::from_repository(with_env)
            .unwrap()
            .into_parts()
            .resident
            .capacity_instances,
        3000
    );
}

#[test]
fn residents_out_of_range_settings_are_rejected_fail_closed() {
    for (path, value) in [
        ("residents.capacity.instances", serde_json::json!(0)),
        (
            "residents.capacity.instances",
            serde_json::json!(MAX_RESIDENT_INSTANCES + 1),
        ),
        ("residents.capacity.mailbox", serde_json::json!(0)),
        ("residents.capacity.id_bytes", serde_json::json!(255)),
        ("residents.capacity.id_bytes", serde_json::json!("8MiB")),
        ("residents.call_timeout", serde_json::json!("0s")),
        ("residents.call_timeout", serde_json::json!("61s")),
        ("residents.idle_timeout", serde_json::json!("25h")),
        ("residents.deactivate_timeout", serde_json::json!("31s")),
        // call_timeout + deactivate_timeout 必须装进停机窗口。
        ("residents.call_timeout", serde_json::json!("10s")),
        (
            "residents.placement.lease_renew_interval",
            serde_json::json!("10ms"),
        ),
        // lease_duration 必须 >= 4 * lease_renew_interval，默认 lease_renew_interval 是 500ms。
        (
            "residents.placement.lease_duration",
            serde_json::json!("1s"),
        ),
        ("residents.placement.claim_grace", serde_json::json!("31s")),
        // release_timeout 必须 < call_timeout（默认 7500ms）。
        (
            "residents.placement.release_timeout",
            serde_json::json!("7500ms"),
        ),
        ("residents.placement.max_redirects", serde_json::json!(9)),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(
            RuntimeConfig::from_repository(repository).is_err(),
            "{path}"
        );
    }
}

#[test]
fn residents_documented_capacity_boundaries_are_accepted() {
    let repository = ConfigLoader::testing()
        .with_override("residents.capacity.instances", MAX_RESIDENT_INSTANCES)
        .unwrap()
        .with_override("residents.capacity.mailbox", MAX_RESIDENT_MAILBOX)
        .unwrap()
        .with_override("residents.placement.max_redirects", MAX_RESIDENT_REDIRECTS)
        .unwrap()
        .load()
        .unwrap();
    assert!(RuntimeConfig::from_repository(repository).is_ok());
}

#[test]
fn residents_validation_error_does_not_echo_the_configured_value() {
    let sentinel = "262145999";
    let repository = ConfigLoader::testing()
        .with_override(
            "residents.capacity.instances",
            serde_json::json!(sentinel.parse::<u64>().unwrap()),
        )
        .unwrap()
        .load()
        .unwrap();
    let error = RuntimeConfig::from_repository(repository)
        .err()
        .expect("out-of-range capacity.instances must fail closed");
    let message = error.to_string();
    assert!(
        !message.contains(sentinel),
        "error must not echo the configured value: {message}"
    );
    assert!(
        message.contains("residents.capacity.instances"),
        "{message}"
    );
    assert!(!message.contains("capacity_instances"), "{message}");
}

#[test]
fn residents_hosting_can_be_disabled_without_touching_other_fields() {
    let repository = ConfigLoader::testing()
        .with_override("residents.hosting.enabled", false)
        .unwrap()
        .load()
        .unwrap();
    let resident = RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .resident;
    assert!(!resident.hosting_enabled);
    assert_eq!(
        resident.capacity_instances,
        kxed_runtime::resident::ResidentSettings::default().capacity_instances
    );
}
