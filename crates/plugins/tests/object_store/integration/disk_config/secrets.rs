use super::{repository, SECRET};
use kxed_plugins::object_store::ObjectStoreConfig;
use serde_json::json;

/// disk 的凭据与 `object_store.s3` 一样是 `SecretString`：section 报错与 Debug 都不带出原值，写进非字符串键时也不回显。
#[test]
fn disk_credentials_never_reach_errors_or_debug_output() {
    let secret = (
        "object_store.disks.media.s3.secret_access_key",
        json!(SECRET),
    );
    let invalid = repository(&[
        secret.clone(),
        ("object_store.disks.media.s3.bucket", json!("media")),
        ("object_store.disks.media.s3.region", json!(" ")),
    ])
    .config::<ObjectStoreConfig>()
    .unwrap_err()
    .to_string();
    assert!(
        invalid.contains("disks.media.s3: region is required") && !invalid.contains(SECRET),
        "{invalid}"
    );
    let mistyped = repository(&[("object_store.disks.media.read_only", json!(SECRET))])
        .config::<ObjectStoreConfig>()
        .unwrap_err()
        .to_string();
    assert!(
        mistyped.contains("disks.media.read_only") && !mistyped.contains(SECRET),
        "{mistyped}"
    );
    let settings = repository(&[
        secret,
        ("object_store.disks.media.s3.bucket", json!("media")),
    ])
    .config::<ObjectStoreConfig>()
    .unwrap();
    let debug = format!("{settings:?}");
    assert!(
        debug.contains("media") && !debug.contains(SECRET),
        "{debug}"
    );
}

#[test]
fn disk_credentials_are_secret_and_disk_endpoints_are_cluster_consistent() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == "object_store")
        .expect("object_store is registered");
    let secret = |field: &str| {
        check
            .secret_keys
            .iter()
            .any(|key| kxed_core::SectionCheck::matches_key(key, field))
    };
    assert!(secret("disks.media.s3.access_key_id") && secret("disks.media.s3.secret_access_key"));
    assert!(!secret("disks.media.s3.bucket") && !secret("disks.media.prefix"));

    let configured = repository(&[
        ("object_store.default", json!("media")),
        ("object_store.disks.media.s3.bucket", json!("media")),
        (
            "object_store.disks.media.s3.secret_access_key",
            json!(SECRET),
        ),
        ("object_store.disks.media.prefix", json!("tenant-a")),
        ("object_store.disks.exports.local.root", json!("storage")),
    ]);
    let values = check.cluster_values(&configured);
    let keys: Vec<&str> = values.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "object_store.default",
            "object_store.disks.exports.mirror_to",
            "object_store.disks.media.mirror_to",
            "object_store.disks.exports.mirror_policy",
            "object_store.disks.media.mirror_policy",
            "object_store.disks.exports.prefix",
            "object_store.disks.media.prefix",
            "object_store.disks.exports.read_only",
            "object_store.disks.media.read_only",
            "object_store.disks.exports.s3.bucket",
            "object_store.disks.media.s3.bucket",
            "object_store.disks.exports.s3.region",
            "object_store.disks.media.s3.region",
            "object_store.disks.exports.s3.endpoint",
            "object_store.disks.media.s3.endpoint",
        ]
    );
    assert!(values.contains(&(
        "object_store.disks.media.s3.bucket".to_owned(),
        json!("media")
    )));
    assert!(values.contains(&(
        "object_store.disks.media.prefix".to_owned(),
        json!("tenant-a")
    )));
    assert!(!values.iter().any(|(_, value)| value == &json!(SECRET)));
}
