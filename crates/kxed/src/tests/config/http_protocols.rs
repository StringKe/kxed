use super::*;
use crate::runtime::HttpServeConfig;

fn serve(repository: ConfigRepository) -> HttpServeConfig {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .serve
}

fn rejection(overrides: &[(&str, &str)]) -> String {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap())
        .err()
        .unwrap_or_else(|| panic!("{overrides:?} must be rejected"))
        .to_string()
}

#[test]
fn tls_and_http2_are_off_by_default() {
    let serve = serve(ConfigLoader::testing().load().unwrap());
    assert!(serve.tls.is_none());
    assert!(serve.h2.is_none());
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
#[test]
fn tls_settings_layer_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[tls]\nenabled = true\ncert_path = \"/etc/tls/file.crt\"\nkey_path = \"/etc/tls/file.key\"\nreload_interval = \"5s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__TLS__CERT_PATH=/etc/tls/env.crt\nKXED__SERVER__TLS__LISTENERS__TCP=true\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);

    let file = serve(loader().load().unwrap()).tls.expect("TLS from file");
    assert_eq!(file.cert_path, std::path::Path::new("/etc/tls/file.crt"));
    assert_eq!(file.reload_interval, Duration::from_secs(5));
    assert!(!file.listeners.tcp);
    let env = serve(loader().read_dotenv(true).load().unwrap())
        .tls
        .expect("TLS from env");
    assert_eq!(env.cert_path, std::path::Path::new("/etc/tls/env.crt"));
    assert_eq!(env.key_path, std::path::Path::new("/etc/tls/file.key"));
    assert!(env.listeners.tcp);
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
#[test]
fn tls_without_paths_or_out_of_range_fails_closed_without_echoing_values() {
    let error = rejection(&[("server.tls.enabled", "true")]);
    assert!(error.contains("tls.cert_path is required"), "{error}");
    let error = rejection(&[
        ("server.tls.enabled", "true"),
        ("server.tls.cert_path", "/secret/a.crt"),
        ("server.tls.key_path", "/secret/a.key"),
        ("server.tls.handshake_timeout", "61s"),
    ]);
    assert!(error.contains("tls.handshake_timeout"), "{error}");
    assert!(!error.contains("61s"), "{error}");
    let error = rejection(&[("server.tls.min_version", "1.1")]);
    assert!(!error.contains("1.1"), "{error}");
    let error = rejection(&[("server.tls.key_exchange_policy", "quantum_magic")]);
    assert!(!error.contains("quantum_magic"), "{error}");
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
#[test]
fn tls_key_exchange_policy_defaults_and_enforces_hybrid_only_constraints() {
    use crate::runtime::TlsKeyExchangePolicy;

    let with_tls = |extra: &[(&str, &str)]| {
        let mut loader = ConfigLoader::testing()
            .with_override("server.tls.enabled", "true")
            .unwrap()
            .with_override("server.tls.cert_path", "/etc/tls/a.crt")
            .unwrap()
            .with_override("server.tls.key_path", "/etc/tls/a.key")
            .unwrap();
        for (path, value) in extra {
            loader = loader.with_override(path, *value).unwrap();
        }
        loader.load().unwrap()
    };

    let default_tls = serve(with_tls(&[])).tls.expect("default TLS");
    assert_eq!(
        default_tls.key_exchange_policy,
        TlsKeyExchangePolicy::HybridPreferred
    );
    let classic_tls = serve(with_tls(&[("server.tls.key_exchange_policy", "classic")]))
        .tls
        .expect("classic TLS");
    assert_eq!(
        classic_tls.key_exchange_policy,
        TlsKeyExchangePolicy::Classic
    );

    #[cfg(feature = "tls")]
    {
        let err = rejection(&[
            ("server.tls.enabled", "true"),
            ("server.tls.cert_path", "/etc/tls/a.crt"),
            ("server.tls.key_path", "/etc/tls/a.key"),
            ("server.tls.key_exchange_policy", "hybrid_only"),
        ]);
        assert!(err.contains("min_version"), "{err}");

        let err = rejection(&[
            ("server.tls.enabled", "true"),
            ("server.tls.cert_path", "/etc/tls/a.crt"),
            ("server.tls.key_path", "/etc/tls/a.key"),
            ("server.tls.min_version", "1.2"),
            ("server.tls.key_exchange_policy", "hybrid_only"),
        ]);
        assert!(err.contains("min_version"), "{err}");

        let hybrid_only = serve(with_tls(&[
            ("server.tls.min_version", "1.3"),
            ("server.tls.key_exchange_policy", "hybrid_only"),
        ]))
        .tls
        .expect("hybrid_only TLS");
        assert_eq!(
            hybrid_only.key_exchange_policy,
            TlsKeyExchangePolicy::HybridOnly
        );
        assert!(hybrid_only.tls13_only());
    }

    #[cfg(all(feature = "tls-ring", not(feature = "tls")))]
    {
        let err = rejection(&[
            ("server.tls.enabled", "true"),
            ("server.tls.cert_path", "/etc/tls/a.crt"),
            ("server.tls.key_path", "/etc/tls/a.key"),
            ("server.tls.min_version", "1.3"),
            ("server.tls.key_exchange_policy", "hybrid_only"),
        ]);
        assert!(err.contains("feature tls"), "{err}");
    }
}

#[cfg(not(any(feature = "tls", feature = "tls-ring")))]
#[test]
fn tls_without_the_feature_fails_closed() {
    let error = rejection(&[
        ("server.tls.enabled", "true"),
        ("server.tls.cert_path", "/etc/tls/a.crt"),
        ("server.tls.key_path", "/etc/tls/a.key"),
    ]);
    assert!(error.contains("feature tls or tls-ring"), "{error}");
}

#[cfg(feature = "http2")]
#[test]
fn http2_settings_layer_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[http.h2]\nenabled = true\nmax_concurrent_streams = 64\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__HTTP__H2__MAX_CONCURRENT_STREAMS=32\nKXED__SERVER__HTTP__H2__H2C=true\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);

    let file = serve(loader().load().unwrap()).h2.expect("h2 from file");
    assert_eq!(file.max_concurrent_streams, 64);
    assert!(!file.h2c);
    let env = serve(loader().read_dotenv(true).load().unwrap())
        .h2
        .expect("h2 from env");
    assert_eq!(env.max_concurrent_streams, 32);
    assert!(env.h2c);
}

#[cfg(feature = "http2")]
#[test]
fn http2_out_of_range_fails_closed_without_echoing_values() {
    for (path, value) in [
        ("server.http.h2.max_concurrent_streams", "4096"),
        ("server.http.h2.initial_stream_window_size", "999999999"),
        ("server.http.h2.idle_timeout", "0ms"),
    ] {
        let error = rejection(&[("server.http.h2.enabled", "true"), (path, value)]);
        assert!(!error.contains(value), "{path}: {error}");
    }
}

#[test]
fn h2c_without_http2_enabled_fails_closed() {
    let error = rejection(&[("server.http.h2.h2c", "true")]);
    assert!(error.contains("h2c requires"), "{error}");
}

#[cfg(not(feature = "http2"))]
#[test]
fn http2_without_the_feature_fails_closed() {
    let error = rejection(&[("server.http.h2.enabled", "true")]);
    assert!(error.contains("feature http2"), "{error}");
}
