use crate::app::config_check_tests::runtime_with;
use crate::App;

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
    use kxed_runtime::resident::{claim_span, ResidentSettings};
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
