use super::support::*;
use axum::http::{Method, StatusCode};
use kxed_core::ConfigLoader;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_plugins::site_mount::{
    SiteMountArtifact, SiteMountError, SiteMountPlugin, SiteMountRegistry,
};

const INDEX: &[u8] = b"<html>home</html>";
const NOT_FOUND: &[u8] = b"<html>missing</html>";
const SCRIPT: &[u8] = b"console.log(1);";

fn probe(key: &str, value: &str) -> ProcessLocalProbe {
    let config = ConfigLoader::testing()
        .with_override(key, value)
        .and_then(|loader| loader.load())
        .expect("config");
    ProcessLocalProbe::new(config, Vec::new())
}

#[tokio::test]
async fn path_traversal_and_encoded_segments_are_rejected() {
    let (stores, _store_dir) = local_stores();
    put_site(
        &stores,
        "sites/demo",
        "v1",
        &[
            ("index.html", INDEX),
            ("404.html", NOT_FOUND),
            ("assets/app.js", SCRIPT),
        ],
    )
    .await;
    let registry = SiteMountRegistry::new();
    registry
        .set(
            "demo.test",
            SiteMountArtifact::new("sites/demo", "v1").unwrap(),
        )
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut running = boot(stores, site_plugin(&registry, &cache), axum::Router::new()).await;
    let http = running.http().unwrap();

    for uri in [
        "/assets/..%2f..%2fsecret.txt",
        "/assets/%2e%2e/release.json",
        "/%2e%2e",
        "/assets/%2E%2E/index.html",
        "/../index.html",
        "/a//b",
        "/a%5cb",
        "/a%00b",
    ] {
        let (status, _, body) = send(&http, Method::GET, uri, Some("demo.test"), &[]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(error_code(&body), "invalid_path", "{uri}");
    }

    let (status, _, body) =
        send(&http, Method::GET, "/assets/app.js", Some("demo.test"), &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, SCRIPT);

    let (status, _, body) = send(&http, Method::GET, "/", None, &[]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "not_found");
    running.shutdown().await.unwrap();
}

#[test]
fn registry_validates_hosts_and_artifacts() {
    let artifact = SiteMountArtifact::new("sites/demo", "v1").unwrap();
    assert_eq!(artifact.prefix(), "sites/demo");
    assert_eq!(artifact.version(), "v1");

    for (prefix, version) in [
        ("", "v1"),
        ("sites/demo", ""),
        ("/sites", "v1"),
        ("sites/", "v1"),
        ("sites/../x", "v1"),
        ("sites/demo", "v1/.."),
        ("sites/demo", "v1/./x"),
        ("sites\\demo", "v1"),
        ("sites/demo", "v1\n"),
    ] {
        let error = SiteMountArtifact::new(prefix, version).expect_err("invalid artifact");
        assert!(
            matches!(error, SiteMountError::Artifact(_)),
            "{prefix:?} {version:?}: {error}"
        );
    }

    let registry = SiteMountRegistry::new();
    registry.set("Demo.Test", artifact.clone()).unwrap();
    assert_eq!(registry.hosts(), vec!["demo.test".to_owned()]);
    assert_eq!(registry.get("demo.test"), Some(artifact.clone()));
    for host in [
        "demo.test:8080",
        "bad host",
        "*.test",
        "http://a",
        "",
        "demo.test.",
    ] {
        let error = registry
            .set(host, artifact.clone())
            .expect_err("invalid host");
        assert!(
            matches!(error, SiteMountError::Host(_)),
            "{host:?}: {error}"
        );
    }
    assert_eq!(registry.remove("DEMO.TEST"), Some(artifact));
    assert_eq!(registry.get("demo.test"), None);
    assert_eq!(registry.remove("demo.test"), None);

    registry.set_fallback_host(Some("Fallback.Test")).unwrap();
    assert_eq!(registry.fallback_host(), Some("fallback.test".to_owned()));
    assert!(matches!(
        registry.set_fallback_host(Some("bad host")),
        Err(SiteMountError::Host(_))
    ));
    registry.set_fallback_host(None).unwrap();
    assert_eq!(registry.fallback_host(), None);
}

#[tokio::test]
async fn config_check_and_start_agree_on_invalid_values() {
    let bad_fallback = probe("site_mount.fallback_host", "bad host");
    let checked = SiteMountPlugin::new()
        .check_config(&bad_fallback)
        .expect_err("check_config rejects an invalid fallback host");
    assert!(
        checked.to_string().contains("invalid site mount host"),
        "{checked}"
    );
    let (stores, _store_dir) = local_stores();
    let cache = tempfile::tempdir().unwrap();
    let registry = SiteMountRegistry::new();
    let started = match boot_with_config(
        stores.clone(),
        site_plugin(&registry, &cache),
        &[("site_mount.fallback_host", "bad host")],
        axum::Router::new(),
    )
    .await
    {
        Ok(_) => panic!("start rejects an invalid fallback host"),
        Err(error) => error,
    };
    assert!(
        started.to_string().contains("invalid site mount host"),
        "{started}"
    );

    let empty_cache = probe("site_mount.cache_dir", "");
    let checked = SiteMountPlugin::new()
        .check_config(&empty_cache)
        .expect_err("check_config rejects an empty cache_dir");
    assert!(
        checked.to_string().contains("cache_dir must not be empty"),
        "{checked}"
    );
    let started = match boot_with_config(
        stores,
        site_plugin(&registry, &cache),
        &[("site_mount.cache_dir", "")],
        axum::Router::new(),
    )
    .await
    {
        Ok(_) => panic!("start rejects an empty cache_dir"),
        Err(error) => error,
    };
    assert!(
        started.to_string().contains("cache_dir must not be empty"),
        "{started}"
    );

    let empty_override = SiteMountPlugin::new()
        .with_cache_dir("")
        .check_config(&probe("site_mount.cache_dir", "storage/site-cache"))
        .expect_err("builder cache_dir is validated");
    assert!(
        empty_override
            .to_string()
            .contains("cache_dir must not be empty"),
        "{empty_override}"
    );
}
