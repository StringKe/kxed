use super::*;

fn rejection(overrides: &[(&str, serde_json::Value)]) -> String {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap())
        .err()
        .unwrap_or_else(|| panic!("{overrides:?} must be rejected"))
        .to_string()
}

#[test]
fn telemetry_is_claimed_and_off_by_default() {
    let repository = ConfigLoader::testing().load().unwrap();
    let runtime = RuntimeConfig::from_repository(repository).unwrap();
    assert!(!runtime
        .repository()
        .unclaimed_namespaces()
        .contains(&"telemetry".to_owned()));
    let settings = runtime
        .repository()
        .section::<crate::telemetry::TelemetrySection>()
        .unwrap()
        .settings()
        .unwrap();
    assert!(settings.is_none());
}

#[test]
fn unknown_telemetry_keys_fail_closed() {
    let error = rejection(&[("telemetry.otlp.endpont", "http://collector:4318".into())]);
    assert!(error.contains("endpont"), "{error}");
}

#[cfg(not(feature = "otel"))]
#[test]
fn otlp_without_the_feature_fails_closed() {
    let error = rejection(&[
        ("telemetry.otlp.enabled", true.into()),
        ("telemetry.service_name", "orders".into()),
    ]);
    assert!(error.contains("feature otel"), "{error}");
}

#[cfg(feature = "otel")]
#[test]
fn telemetry_settings_layer_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/telemetry.toml"),
        "service_name = \"orders-file\"\n[otlp]\nenabled = true\nendpoint = \"http://collector:4318/\"\nprotocol = \"http/json\"\n[traces]\nsample_ratio = 0.25\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__TELEMETRY__SERVICE_NAME=orders-env\nKXED__TELEMETRY__TRACES__SAMPLE_RATIO=0.5\nKXED__TELEMETRY__METRICS__ENABLED=false\n",
    )
    .unwrap();
    let settings = |dotenv: bool| {
        ConfigLoader::testing()
            .root(root.path())
            .read_files(true)
            .read_dotenv(dotenv)
            .load()
            .unwrap()
            .section::<crate::telemetry::TelemetrySection>()
            .unwrap()
            .settings()
            .unwrap()
            .expect("OTLP enabled")
    };
    let file = settings(false);
    assert_eq!(file.service_name, "orders-file");
    assert_eq!(file.endpoint, "http://collector:4318");
    assert_eq!(file.protocol, crate::telemetry::OtlpProtocol::HttpJson);
    assert_eq!(file.traces, Some(0.25));
    assert_eq!(file.metrics, Some(Duration::from_secs(60)));
    let env = settings(true);
    assert_eq!(env.service_name, "orders-env");
    assert_eq!(env.traces, Some(0.5));
    assert_eq!(env.metrics, None);
}

#[cfg(feature = "otel")]
#[test]
fn invalid_telemetry_fails_closed_without_echoing_values() {
    let enabled = || ("telemetry.otlp.enabled", serde_json::Value::from(true));
    let named = || ("telemetry.service_name", serde_json::Value::from("orders"));
    let error = rejection(&[enabled()]);
    assert!(error.contains("service_name is required"), "{error}");
    for (path, value) in [
        (
            "telemetry.otlp.endpoint",
            serde_json::json!("ftp://user:secret@collector"),
        ),
        (
            "telemetry.otlp.headers",
            serde_json::json!({ "x-api-key": "bad\nsecret" }),
        ),
        ("telemetry.traces.sample_ratio", serde_json::json!(1.5)),
        ("telemetry.metrics.interval", serde_json::json!("1s")),
    ] {
        let error = rejection(&[enabled(), named(), (path, value)]);
        assert!(error.contains("telemetry"), "{path}: {error}");
        assert!(
            !error.contains("secret") && !error.contains("1.5"),
            "{path}: {error}"
        );
    }
}
