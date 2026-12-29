use crate::App;
use crate::app::config_check_tests::{runtime_with, start_outcome};

fn misregistered() -> App {
    App::new()
        .config(runtime_with(&[]))
        .version("1.0.0")
        .version("1.0.1")
        .routes(|router| {
            router
                .get("/healthz", || async { "shadowed" })
                .get("/metrics", || async { "shadowed" });
        })
}

/// `start` 在第一条登记错误处停下；预检把 App 与路由表的登记错误一次列全，且同一条只列一次。
#[tokio::test]
async fn every_registration_error_is_listed_once() {
    let report = misregistered().check_config();
    let expected = [
        "App::version was called more than once; each App takes a single version",
        "/healthz is reserved by kxed",
        "/metrics is reserved by kxed",
    ];
    for error in expected {
        let listed = report.errors.iter().filter(|listed| *listed == error);
        assert_eq!(listed.count(), 1, "{error}: {report}");
    }

    let started = misregistered().start().await;
    let message = started.err().expect("start fails").to_string();
    assert!(message.contains(expected[0]), "{message}");
}

/// 顶层、组、嵌套组、域名组与挂载的底层路由树各登记一条，`declared` 决定是否写授权声明。
fn strict_routes(declared: bool) -> App {
    use kxed_core::http::Router as CoreRouter;
    let page = move || {
        let page = crate::http::get(|| async { "ok" });
        if declared { page.public("demo") } else { page }
    };
    App::new().config(runtime_with(&[])).routes(move |router| {
        router
            .require_route_auth_decls()
            .route("/plain", page())
            .group("/admin", |admin| {
                admin.route("/users", page()).group("/reports", |reports| {
                    reports.route("/daily", page());
                });
            })
            .host("a.example.com", |site| {
                site.route("/home", page());
            })
            .host_pattern("{slug}.example.org", |site| {
                site.route("/shop", page());
            });
        let core = CoreRouter::new().route("/tree", kxed_core::http::get(|| async { "ok" }));
        let mounted = router.nest_http("/mounted", core);
        if declared {
            mounted.public("demo");
        }
    })
}

/// 严格模式下缺授权声明时，预检与 `start` 都失败并列出全部缺声明的路由；补上声明后两边都通过。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn undeclared_routes_in_strict_mode_fail_the_check_and_start() {
    let report = strict_routes(false).check_config();
    let started = start_outcome(strict_routes(false)).await;
    let message = started.expect_err("start fails");
    for route in [
        "GET /plain",
        "GET /admin/users",
        "GET /admin/reports/daily",
        "GET host \"a.example.com\" /home",
        "GET host_pattern \"{slug}.example.org\" /shop",
        "* /mounted/tree",
    ] {
        let expected = format!("HTTP route `{route}` is missing RouteAuthDecl");
        assert!(
            report.errors.iter().any(|error| error.contains(&expected)),
            "{expected}: {report}"
        );
        assert!(message.contains(&expected), "{expected}: {message}");
    }

    let report = strict_routes(true).check_config();
    assert!(report.is_ok(), "{report}");
    let started = start_outcome(strict_routes(true)).await;
    assert!(started.is_ok(), "{started:?}");
}

/// 只在 `declare` 里发布登录页、`build` 什么也不做：AuthPlugin 的结论只能来自预检读到的发布值。
#[cfg(feature = "auth")]
struct OpsLoginPage;

#[cfg(feature = "auth")]
impl crate::plugin::Plugin for OpsLoginPage {
    fn declare(&self, declaration: &mut crate::plugin::PluginDeclaration) {
        use crate::plugins::auth::{AuthCapability, LoginPageRegistration};
        declaration.require_capability::<AuthCapability>();
        let ops = kxed_core::GuardName::new("ops").expect("guard name");
        declaration.publish(LoginPageRegistration::new(Some(ops), "/ops/sign-in"));
    }
}

/// `config check` 把 `declare` 里发布的值交给 plugin 的预检：登录页登记给未声明的 guard 时，报告与 `start` 的失败是同一条。
#[cfg(feature = "auth")]
#[tokio::test]
async fn the_config_check_reads_values_published_in_declare() {
    use crate::plugins::auth::AuthPlugin;
    let app = || {
        App::new()
            .config(runtime_with(&[]))
            .plugin(AuthPlugin::new())
            .plugin(OpsLoginPage)
    };
    let expected =
        "login page /ops/sign-in is registered for authentication guard ops, which is not declared";
    let report = app().check_config();
    let reported = report
        .errors
        .iter()
        .filter(|error| error.contains(expected));
    assert_eq!(reported.count(), 1, "{report}");
    let started = app().start().await;
    let message = started.err().expect("start fails").to_string();
    assert!(message.contains(expected), "{message}");
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
#[test]
fn config_check_emits_non_blocking_post_quantum_readiness_hints() {
    let generated =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("certificate");
    let dir = tempfile::tempdir().expect("tempdir");
    let cert_path = dir.path().join("tls.crt");
    let key_path = dir.path().join("tls.key");
    std::fs::write(&cert_path, generated.cert.pem()).expect("write cert");
    std::fs::write(&key_path, generated.signing_key.serialize_pem()).expect("write key");
    let cert = cert_path.display().to_string();
    let key = key_path.display().to_string();

    let check = |extra: &[(&str, serde_json::Value)]| {
        let mut overrides = vec![
            ("server.tls.enabled", serde_json::json!(true)),
            ("server.tls.cert_path", serde_json::json!(cert)),
            ("server.tls.key_path", serde_json::json!(key)),
        ];
        overrides.extend_from_slice(extra);
        App::new().config(runtime_with(&overrides)).check_config()
    };

    let tls12 = check(&[]);
    assert!(tls12.is_ok(), "{tls12}");
    assert!(
        tls12
            .hints
            .iter()
            .any(|hint| hint.contains("post-quantum ready") && hint.contains("TLS 1.2")),
        "{tls12}"
    );

    let classic = check(&[
        ("server.tls.min_version", serde_json::json!("1.3")),
        (
            "server.tls.key_exchange_policy",
            serde_json::json!("classic"),
        ),
    ]);
    assert!(classic.is_ok(), "{classic}");
    assert!(
        classic
            .hints
            .iter()
            .any(|hint| hint.contains("post-quantum ready") && hint.contains("classic")),
        "{classic}"
    );

    let tls13_hybrid = check(&[
        ("server.tls.min_version", serde_json::json!("1.3")),
        (
            "server.tls.key_exchange_policy",
            serde_json::json!("hybrid_preferred"),
        ),
    ]);
    assert!(tls13_hybrid.is_ok(), "{tls13_hybrid}");
    #[cfg(feature = "tls")]
    assert!(
        !tls13_hybrid
            .hints
            .iter()
            .any(|hint| hint.contains("post-quantum ready")),
        "{tls13_hybrid}"
    );
    #[cfg(all(feature = "tls-ring", not(feature = "tls")))]
    assert!(
        tls13_hybrid
            .hints
            .iter()
            .any(|hint| hint.contains("post-quantum ready") && hint.contains("tls-ring")),
        "{tls13_hybrid}"
    );
}

#[test]
fn default_timeout_covers_claim_span_and_hint_changes_at_boundary() {
    use super::resident_call_timeout_hint;
    use kxed_runtime::resident::{ResidentSettings, claim_span};
    use std::time::Duration;

    let defaults = ResidentSettings::default();
    let span = claim_span(&defaults);
    assert!(defaults.call_timeout >= span);
    assert!(resident_call_timeout_hint(&defaults).is_none());
    for grace in [0, 1, 5, 9] {
        for interval in [200, 500, 850] {
            let mut settings = defaults.clone();
            settings.placement_claim_grace = Duration::from_secs(grace);
            settings.placement_lease_renew_interval = Duration::from_millis(interval);
            let span = claim_span(&settings);
            let tick = Duration::from_millis(1);
            for (budget, expect_hint) in [(span - tick, true), (span, false), (span + tick, false)]
            {
                settings.call_timeout = budget;
                let hinted = resident_call_timeout_hint(&settings).is_some();
                assert_eq!(
                    hinted, expect_hint,
                    "grace={grace}, interval={interval}, budget={budget:?}"
                );
            }
        }
    }
}
