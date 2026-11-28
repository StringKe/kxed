use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::object_store::{ObjectStoreConfig, ObjectStorePlugin, S3Config};
use std::time::Duration;

const SECRET: &str = "wJalrXUtnFEMI-super-secret";

fn section_error(overrides: &[(&str, serde_json::Value)]) -> String {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader
        .load()
        .unwrap()
        .config::<S3Config>()
        .expect_err("the section must fail closed")
        .to_string()
}

#[test]
fn defaults_target_aws_with_a_ten_second_timeout_and_no_bucket() {
    let error = section_error(&[]);
    assert!(error.contains("bucket is required"), "{error}");
    let config = ConfigLoader::testing()
        .with_override("object_store.s3.bucket", "media")
        .unwrap()
        .load()
        .unwrap()
        .config::<S3Config>()
        .unwrap();
    assert_eq!(config.region, "us-east-1");
    assert_eq!(config.endpoint, "");
    assert!(!config.allow_http);
    assert!(!config.virtual_hosted_style);
    assert_eq!(config.timeout, Duration::from_secs(10));
}

/// `.env` 的 `KXED__OBJECT_STORE__S3__BUCKET` 覆盖 `config/object_store.toml`，文件里的其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/object_store.toml"),
        "[s3]\nbucket = \"from-file\"\nregion = \"eu-west-1\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__OBJECT_STORE__S3__BUCKET=from-env\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader().load().unwrap().config::<S3Config>().unwrap();
    assert_eq!(file.bucket, "from-file");
    assert_eq!(file.region, "eu-west-1");
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<S3Config>()
        .unwrap();
    assert_eq!(env.bucket, "from-env");
    assert_eq!(env.region, "eu-west-1");
}

#[test]
fn credentials_never_reach_debug_output_or_errors() {
    let missing = section_error(&[("object_store.s3.secret_access_key", SECRET.into())]);
    assert!(!missing.contains(SECRET), "{missing}");
    let config = ConfigLoader::testing()
        .with_override("object_store.s3.bucket", "media")
        .and_then(|loader| loader.with_override("object_store.s3.access_key_id", "AKIAEXAMPLE"))
        .and_then(|loader| loader.with_override("object_store.s3.secret_access_key", SECRET))
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.config::<S3Config>())
        .unwrap();
    let debug = format!("{config:?}");
    assert!(
        !debug.contains(SECRET) && !debug.contains("AKIAEXAMPLE"),
        "{debug}"
    );
    #[cfg(feature = "object-store-s3")]
    s3_client_never_echoes_the_credentials(&config);
}

#[cfg(feature = "object-store-s3")]
fn s3_client_never_echoes_the_credentials(config: &S3Config) {
    use kxed_plugins::object_store::ObjectStoreClient;
    let stores = ObjectStoreClient::s3(config).unwrap();
    assert!(stores.signer().is_some());
    let debug = format!("{stores:?}");
    assert!(
        !debug.contains(SECRET) && !debug.contains("AKIAEXAMPLE"),
        "{debug}"
    );
    let unvalidated = S3Config::default()
        .with_bucket("")
        .with_region("us-east-1")
        .with_endpoint("")
        .with_access_key_id("AKIAEXAMPLE")
        .with_secret_access_key(SECRET)
        .with_allow_http(false)
        .with_virtual_hosted_style(false)
        .with_timeout(Duration::from_secs(10));
    let error = ObjectStoreClient::s3(&unvalidated).unwrap_err().to_string();
    assert!(
        error.contains("bucket is required") && !error.contains(SECRET),
        "{error}"
    );
}

/// `object_store` section 接住整棵 `s3` 子树，它的 Debug 与越界报错同样不带出凭据。
#[test]
fn the_parent_section_never_echoes_the_s3_credentials() {
    let loader = || {
        ConfigLoader::testing()
            .with_override("object_store.s3.bucket", "media")
            .and_then(|loader| loader.with_override("object_store.s3.secret_access_key", SECRET))
    };
    let settings = loader()
        .and_then(|loader| loader.load())
        .and_then(|repository| repository.config::<ObjectStoreConfig>())
        .unwrap();
    let debug = format!("{settings:?}");
    assert!(!debug.contains(SECRET), "{debug}");
    for key in ["read_buffer_bytes", "write_buffer_bytes"] {
        let error = loader()
            .and_then(|loader| loader.with_override(&format!("object_store.{key}"), 0))
            .and_then(|loader| loader.load())
            .and_then(|repository| repository.config::<ObjectStoreConfig>())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("{key} must be between")) && !error.contains(SECRET),
            "{error}"
        );
    }
}

#[test]
fn misspelled_keys_empty_values_and_out_of_range_timeouts_are_rejected() {
    let bucket = ("object_store.s3.bucket", serde_json::json!("media"));
    assert!(
        section_error(&[bucket.clone(), ("object_store.s3.bukket", "x".into())]).contains("bukket")
    );
    assert!(
        section_error(&[bucket.clone(), ("object_store.s3.region", " ".into())])
            .contains("region is required")
    );
    for timeout in ["0s", "301s"] {
        section_error(&[bucket.clone(), ("object_store.s3.timeout", timeout.into())]);
    }
}

#[test]
fn a_plain_http_endpoint_requires_allow_http() {
    let bucket = ("object_store.s3.bucket", serde_json::json!("media"));
    for endpoint in ["http://minio:9000", "HTTP://minio:9000"] {
        let error = section_error(&[
            bucket.clone(),
            ("object_store.s3.endpoint", endpoint.into()),
        ]);
        assert!(error.contains("allow_http = true"), "{endpoint}: {error}");
    }
    let accepted = |endpoint: &str, allow_http: bool| {
        ConfigLoader::testing()
            .with_override("object_store.s3.bucket", "media")
            .and_then(|loader| loader.with_override("object_store.s3.endpoint", endpoint))
            .and_then(|loader| loader.with_override("object_store.s3.allow_http", allow_http))
            .and_then(|loader| loader.load())
            .and_then(|repository| repository.config::<S3Config>())
            .is_ok()
    };
    assert!(accepted("http://minio:9000", true));
    assert!(accepted("https://minio:9000", false));
}

#[test]
fn bucket_region_and_endpoint_must_match_across_the_cluster() {
    let check = kxed_core::section_checks()
        .into_iter()
        .find(|check| check.namespace == "object_store.s3")
        .expect("object_store.s3 is registered");
    assert_eq!(check.cluster_consistent, ["bucket", "region", "endpoint"]);
}

/// 部署漏配整段 `object_store.s3` 时 section 没有任何取值，`config check` 预检与 build 要给出同一个结论。
#[tokio::test]
async fn a_missing_bucket_fails_the_config_check_and_the_build_alike() {
    let probe = ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), Vec::new());
    let checked = ObjectStorePlugin::new()
        .check_config(&probe)
        .expect_err("the config check rejects a missing bucket")
        .to_string();
    assert!(checked.contains("bucket is required"), "{checked}");
    let error = PluginHarness::new()
        .plugin(ObjectStorePlugin::new())
        .boot()
        .await
        .err()
        .expect("a missing bucket fails closed");
    assert!(error.to_string().contains("bucket is required"), "{error}");
    assert!(error.is_configuration(), "{error}");
    crate::in_memory()
        .check_config(&probe)
        .expect("supplied stores skip object_store.s3");
}
