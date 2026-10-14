use super::config_check_tests::{runtime_with, start_outcome};
use crate::App;
use kxed_core::{AppCtxAccess as _, ConfigError, ConfigRepository};
use serde_json::json;

#[derive(serde::Deserialize)]
struct AppOwned {
    limit: u32,
}

impl kxed_core::ConfigSection for AppOwned {
    const NAMESPACE: &'static str = "app_owned";

    fn defaults() -> serde_json::Value {
        json!({ "limit": 1 })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::ensure_range(Self::NAMESPACE, "limit", self.limit.into(), 1, 10)
    }
}

kxed_core::config_section!(AppOwned);

struct Limit(u32);

fn limit_state(config: &ConfigRepository) -> crate::Result<Limit> {
    let limit = config.config::<AppOwned>()?.limit;
    if limit == 7 {
        return Err("limit 7 is reserved".into());
    }
    Ok(Limit(limit))
}

/// 应用自己的 section 没有 owner，不论 main 读没读过、有没有配置值，预检与 start 都按同一 schema 校验。
#[tokio::test]
async fn application_sections_are_always_checked() {
    let expected = "limit must be between 1 and 10";
    let overrides = [("app_owned.limit", json!(11))];
    let report = App::new().config(runtime_with(&overrides)).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{report}"
    );
    let error = start_outcome(App::new().config(runtime_with(&overrides)))
        .await
        .unwrap_err();
    assert!(error.contains(expected), "{error}");
}

/// `provide_with` 在预检与 start 各执行一次，错误带调用位置且两边相同；成功时值经 `state` 读到。
#[tokio::test]
async fn provide_with_runs_in_the_check_and_in_start() {
    let reserved = [("app_owned.limit", json!(7))];
    let app = || {
        App::new()
            .config(runtime_with(&reserved))
            .provide_with(limit_state)
    };
    let line = line!() - 2;
    let report = app().check_config();
    let located = format!("App::provide_with at {}:{line}:", file!());
    let named = |error: &String| error.contains(&located) && error.contains("limit 7 is reserved");
    assert!(report.errors.iter().any(named), "{report}");
    let started = start_outcome(app()).await.unwrap_err();
    assert!(named(&started), "{started}");

    let running = App::new()
        .config(runtime_with(&[("app_owned.limit", json!(3))]))
        .provide_with(limit_state)
        .start()
        .await
        .expect("a valid section starts");
    assert_eq!(running.require_state::<Limit>().expect("provided").0, 3);
    running.shutdown().await.expect("app shutdown");
}

/// 同一类型提供两次、或与框架自带的 state 同类型时，预检报出 `start` 注入时的同一条错误。
#[tokio::test]
async fn duplicate_state_types_fail_the_check_like_start() {
    let cases: [(fn() -> App, String); 3] = [
        (
            || {
                App::new()
                    .config(runtime_with(&[]))
                    .provide(Limit(1))
                    .provide_with(limit_state)
            },
            format!(
                "plugin state {} is provided by both assembly and assembly",
                std::any::type_name::<Limit>()
            ),
        ),
        (
            || {
                App::new()
                    .config(runtime_with(&[]))
                    .provide(kxed_core::HttpDrainSignal::default())
            },
            format!(
                "plugin state {} is provided by both kxed and assembly",
                std::any::type_name::<kxed_core::HttpDrainSignal>()
            ),
        ),
        (
            || {
                App::new()
                    .config(runtime_with(&[]))
                    .provide(kxed_core::crypto::WebhookSources::default())
            },
            format!(
                "plugin state {} is provided by both kxed and assembly",
                std::any::type_name::<kxed_core::crypto::WebhookSources>()
            ),
        ),
    ];
    for (app, expected) in cases {
        let report = app().check_config();
        assert!(report.errors.contains(&expected), "{report}");
        let started = start_outcome(app()).await.unwrap_err();
        assert!(started.contains(&expected), "{started}");
    }
}

/// `App::config_rule` 在预检与 start 各执行一次，失败时两边报同一条带调用位置的错误，通过时正常启动。
#[tokio::test]
async fn config_rule_runs_in_the_check_and_in_start() {
    let app = |limit: u32| {
        App::new()
            .config(runtime_with(&[("app_owned.limit", json!(limit))]))
            .config_rule(|config| limit_state(config).map(drop))
    };
    let line = line!() - 2;
    let located = format!("App::config_rule at {}:{line}:", file!());
    let named = |error: &String| error.contains(&located) && error.contains("limit 7 is reserved");
    let report = app(7).check_config();
    assert!(report.errors.iter().any(named), "{report}");
    let started = start_outcome(app(7)).await.unwrap_err();
    assert!(named(&started), "{started}");

    assert!(app(3).check_config().is_ok());
    start_outcome(app(3)).await.expect("a passing check starts");
}

struct Billing;

impl kxed_core::crypto::WebhookSource for Billing {
    const NAME: &'static str = "billing";
    const SCHEME: kxed_core::crypto::WebhookScheme = kxed_core::crypto::WebhookScheme::Stripe;
}

struct Clerk;

impl kxed_core::crypto::WebhookSource for Clerk {
    const NAME: &'static str = "clerk";
    const SCHEME: kxed_core::crypto::WebhookScheme =
        kxed_core::crypto::WebhookScheme::StandardWebhooks;
}

struct Peer;

impl kxed_core::crypto::WebhookSource for Peer {
    const NAME: &'static str = "peer";
}

/// `App::webhook` 按代码声明的 `SCHEME` 检查密钥：缺 `secret`、解不开、`kxed` 格式没有 `app.key` 时预检与 start 报同一条错误。
#[tokio::test]
async fn webhook_sources_are_checked_by_their_scheme_in_the_check_and_in_start() {
    let app = |overrides: &[(&str, serde_json::Value)]| {
        App::new()
            .config(runtime_with(overrides))
            .webhook::<Billing>()
            .webhook::<Clerk>()
            .webhook::<Peer>()
    };
    let line = line!() - 4;
    let expected = [
        (
            line,
            "webhooks.billing uses scheme `stripe`: webhook secret is missing or invalid",
        ),
        (
            line + 1,
            "webhooks.clerk uses scheme `standard_webhooks`: webhook secret is missing or invalid",
        ),
        (
            line + 2,
            "webhooks.peer uses scheme `kxed`: webhook `peer` has no secret",
        ),
    ];
    let report = app(&[]).check_config();
    let named = |at: u32, problem: &str, error: &str| {
        error.contains(&format!("App::webhook at {}:{at}:", file!())) && error.contains(problem)
    };
    for (at, problem) in expected {
        assert!(
            report
                .errors
                .iter()
                .any(|error| named(at, problem, error.as_str())),
            "{report}"
        );
    }
    let started = start_outcome(app(&[])).await.unwrap_err();
    let (at, problem) = expected[0];
    assert!(named(at, problem, started.as_str()), "{started}");

    let undecodable = [
        ("webhooks.billing.secret", json!("whsec_billing")),
        ("webhooks.clerk.secret", json!("whsec_not base64!")),
        ("webhooks.peer.secret", json!("peer secret")),
    ];
    let report = app(&undecodable).check_config();
    assert_eq!(report.errors.len(), 1, "{report}");
    let (at, problem) = expected[1];
    assert!(named(at, problem, report.errors[0].as_str()), "{report}");
    assert!(!report.errors[0].contains("not base64"), "{report}");
    let started = start_outcome(app(&undecodable)).await.unwrap_err();
    assert!(started.contains(&report.errors[0]), "{started}");

    let valid = [
        ("webhooks.billing.secret", json!("whsec_billing")),
        (
            "webhooks.clerk.secret",
            json!("whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"),
        ),
        ("webhooks.peer.secret", json!("peer secret")),
    ];
    assert!(app(&valid).check_config().is_ok());
    start_outcome(app(&valid))
        .await
        .expect("configured sources start");
}

/// 已登记来源之外的 `webhooks.<name>` 段（来源名拼错）在预检里告警而不失败，登记过的来源不告警。
#[tokio::test]
async fn config_check_warns_about_webhook_sections_no_registered_source_reads() {
    let (capture, events) = crate::protocol::test_support::Capture::new();
    let report = tracing::subscriber::with_default(capture, || {
        kxed_core::testing::pin_callsite_interest();
        App::new()
            .config(runtime_with(&[
                ("webhooks.peer.secret", json!("peer secret")),
                ("webhooks.peeer.secret", json!("typo secret")),
            ]))
            .webhook::<Peer>()
            .check_config()
    });
    assert!(report.is_ok(), "{report}");
    let events = events.lock();
    let warned: Vec<_> = events
        .iter()
        .filter(|event| event.level == tracing::Level::WARN)
        .filter_map(|event| event.fields.get("source"))
        .collect();
    assert_eq!(warned, ["peeer"], "{events:?}");
    assert!(!format!("{events:?}").contains("typo secret"), "{events:?}");
}
