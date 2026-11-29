//! `Router::host` 与 `ConfigSection` 默认值、`SecurityPlugin::trusted_hosts` 协同及 `config check`/`start` 一致性测试。

use crate::{raw_http, test_config};
use kxed::config::ConfigSection;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

#[derive(serde::Deserialize)]
struct IngestSectionConfig {
    #[serde(rename = "host")]
    _host: String,
}

impl ConfigSection for IngestSectionConfig {
    const NAMESPACE: &'static str = "test_ingest_routing";

    fn defaults() -> Value {
        json!({ "host": "default-ingest.example.com" })
    }
}

kxed_core::config_section!(IngestSectionConfig);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_from_config_falls_back_to_config_section_defaults() {
    let build = || {
        App::new().config(test_config(&[])).routes(|router| {
            router.host_from_config("test_ingest_routing.host", |ingest| {
                ingest.get("/sa", || async { "from-default" });
            });
        })
    };
    let report = build().check_config();
    assert!(report.is_ok(), "{report}");
    let running = build().start().await.expect("start");
    assert_eq!(
        raw_http(
            running.http_addr(),
            "GET",
            "/sa",
            &["default-ingest.example.com"],
            ""
        )
        .await
        .2,
        "from-default"
    );
    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn security_trusted_hosts_enforces_whitelist_before_host_routing() {
    use kxed::plugins::security::SecurityPlugin;

    let running = App::new()
        .config(test_config(&[(
            "security.trusted_hosts",
            json!(["admin.example.com", "ingest.example.com"]),
        )]))
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router
                .get("/admin", || async { "admin-ok" })
                .host("ingest.example.com", |ingest| {
                    ingest.post("/sa", || async { "ingest-ok" });
                });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let (status, _, body) = raw_http(addr, "POST", "/sa", &["evil.example"], "").await;
    assert_eq!(status, 400);
    assert!(body.contains("\"http_host_denied\""), "{body}");

    assert_eq!(
        raw_http(addr, "POST", "/sa", &["ingest.example.com"], "")
            .await
            .2,
        "ingest-ok"
    );
    assert_eq!(
        raw_http(addr, "GET", "/admin", &["ingest.example.com"], "")
            .await
            .0,
        404
    );
    assert_eq!(
        raw_http(addr, "GET", "/admin", &["admin.example.com"], "")
            .await
            .2,
        "admin-ok"
    );
    assert_eq!(
        raw_http(addr, "POST", "/sa", &["admin.example.com"], "")
            .await
            .0,
        404
    );

    let (status, _, metrics) = raw_http(addr, "GET", "/metrics", &["evil.example"], "").await;
    assert_eq!(status, 200);
    assert!(
        metrics.contains("kxed_security_reject_total{reason=\"host\"} 1\n"),
        "{metrics}"
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn config_check_and_start_reject_invalid_missing_and_conflicting_host_bindings() {
    type Case = (&'static str, fn() -> App);
    let cases: [Case; 6] = [
        ("must be a bare host name", || {
            App::new().config(test_config(&[])).routes(|router| {
                router.host("ingest.example.com/sa", |r| {
                    r.get("/x", || async { "x" });
                });
            })
        }),
        ("config key \"routing.missing_host\" is not set", || {
            App::new().config(test_config(&[])).routes(|router| {
                router.host_from_config("routing.missing_host", |r| {
                    r.get("/x", || async { "x" });
                });
            })
        }),
        ("must not include a port", || {
            App::new()
                .config(test_config(&[(
                    "routing.bad_host",
                    json!("ingest.example.com:8080"),
                )]))
                .routes(|router| {
                    router.host_from_config("routing.bad_host", |r| {
                        r.get("/x", || async { "x" });
                    });
                })
        }),
        (
            "expected a host string or empty string to disable, got number",
            || {
                App::new()
                    .config(test_config(&[("routing.num_host", json!(12345))]))
                    .routes(|router| {
                        router.host_from_config("routing.num_host", |r| {
                            r.get("/x", || async { "x" });
                        });
                    })
            },
        ),
        ("conflicting routes for host \"ingest.example.com\"", || {
            App::new()
                .config(test_config(&[(
                    "routing.ingest_host",
                    json!("ingest.example.com"),
                )]))
                .routes(|router| {
                    router
                        .host("ingest.example.com", |r| {
                            r.get("/dup", || async { "a" });
                        })
                        .host_from_config("routing.ingest_host", |r| {
                            r.get("/dup", || async { "b" });
                        });
                })
        }),
        ("routing.ingest_hsot", || {
            App::new()
                .config(test_config(&[
                    ("routing.ingest_host", json!("ingest.example.com")),
                    ("routing.ingest_hsot", json!("typo.example.com")),
                ]))
                .routes(|router| {
                    router.host_from_config("routing.ingest_host", |r| {
                        r.get("/sa", || async { "ok" });
                    });
                })
        }),
    ];

    for (expected, build) in cases {
        let report = build().check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{expected}: {report}"
        );
        let error = build()
            .start()
            .await
            .err()
            .expect("start must fail")
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}
