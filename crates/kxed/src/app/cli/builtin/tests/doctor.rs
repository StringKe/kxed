use super::super::doctor::DOCTOR;
use super::super::redact::{scrub, secret_values};
use super::call;
use crate::app::cli::exit::{CONFIG_CODE, UNAVAILABLE};
use crate::app::config_check_tests::runtime_with;
use crate::plugin::{Plugin, PluginError, PluginResult, PluginRun};
use crate::{App, AppErr};
use kxed_core::command::{Output, ParsedArgs};
use kxed_core::http::StatusCode;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const PSK: &str = "doctor-cluster-psk-7f3a9c-0123456789";

fn json_args() -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.set_flag("json");
    args
}

fn row<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no row named {name}: {report}"))
}

fn app() -> App {
    App::new()
        .config(runtime_with(&[("fabric.psk", json!(PSK))]))
        .health_check("cache", |_| async { Ok(()) })
}

#[tokio::test]
async fn doctor_passes_and_exits_0_when_every_plugin_starts_and_every_check_passes() {
    let outcome = call(&DOCTOR, app(), json_args()).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, 0, "{report}");
    assert_eq!(report["status"], "PASS", "{report}");
    assert_eq!(row(&report, "TaskPlugin")["kind"], "plugin");
    assert_eq!(row(&report, "TaskPlugin")["status"], "PASS");
    assert_eq!(row(&report, "cache")["kind"], "health_check");
    assert_eq!(row(&report, "cache")["status"], "PASS");
    let names: Vec<&Value> = report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .map(|row| &row["name"])
        .collect();
    assert!(!names.contains(&&json!("HealthChecks")), "{report}");
}

/// 依赖不可达的那项检查 FAIL，其余照常 PASS；原文里的连接串密码与配置里的 secret 值都不出现在结果里。
#[tokio::test]
async fn an_unreachable_dependency_fails_its_row_redacted_and_exits_69() {
    let app = app().health_check("orders-db", |_| async {
        Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "connect postgres://orders:hunter2@127.0.0.1:1/orders refused; cluster key {PSK}"
            ),
        ))
    });
    let outcome = call(&DOCTOR, app, json_args()).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, UNAVAILABLE, "{report}");
    assert_eq!(report["status"], "FAIL");
    let failed = row(&report, "orders-db");
    assert_eq!(failed["status"], "FAIL");
    let reason = failed["reason"].as_str().expect("reason");
    assert!(reason.contains("127.0.0.1:1/orders"), "{reason}");
    assert!(
        !reason.contains("hunter2") && !reason.contains(PSK),
        "{reason}"
    );
    assert_eq!(row(&report, "cache")["status"], "PASS");
    assert_eq!(row(&report, "TaskPlugin")["status"], "PASS");
}

/// 命令进程不启动 `/readyz` 后台轮询，`doctor` 结束时每个健康检查恰好执行一次。
#[tokio::test]
async fn doctor_calls_each_health_check_exactly_once() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let app = App::new()
        .config(runtime_with(&[]))
        .health_check("counted", move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }
        });
    let outcome = call(&DOCTOR, app, json_args()).await;
    assert_eq!(outcome.code, 0, "{}", outcome.output.to_json());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

struct Orders;

impl Plugin for Orders {
    async fn start(&mut self, _: PluginRun) -> PluginResult {
        Err(PluginError::message(
            "database connection failed: mysql://orders:hunter2@127.0.0.1:1/orders",
        ))
    }
}

/// 启动停在连不上依赖的 plugin 上：它那一行 FAIL，没轮到的 plugin 与检查记 UNKNOWN，命令照常给出整张表。
#[tokio::test]
async fn a_plugin_that_cannot_reach_its_database_is_a_fail_row_not_a_crash() {
    let outcome = call(&DOCTOR, app().plugin(Orders), json_args()).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, UNAVAILABLE, "{report}");
    let failed = row(&report, "Orders");
    assert_eq!(
        (&failed["kind"], &failed["status"]),
        (&json!("plugin"), &json!("FAIL"))
    );
    let reason = failed["reason"].as_str().expect("reason");
    assert!(reason.contains("database connection failed"), "{reason}");
    assert!(!reason.contains("hunter2"), "{reason}");
    let config_row = row(&report, "config_check");
    assert_eq!(config_row["kind"], "config", "{report}");
    assert_eq!(config_row["status"], "PASS", "{report}");
    for name in ["TaskPlugin", "cache"] {
        assert_eq!(row(&report, name)["status"], "UNKNOWN", "{report}");
        let reason = row(&report, name)["reason"].as_str().expect("reason");
        assert!(reason.contains("startup stopped at Orders"), "{reason}");
    }

    let Output::Table(table) = call(&DOCTOR, app().plugin(Orders), ParsedArgs::new())
        .await
        .output
    else {
        panic!("doctor renders a table in text mode");
    };
    assert_eq!(table.columns(), ["check", "kind", "status", "reason"]);
}

/// 驱动报错可能只回显密码本身：配置里连接串的密码与按名字判为 secret 的值，在没有登记 section 的 namespace 里同样遮掉。
#[test]
fn bare_passwords_from_configured_connection_strings_are_redacted() {
    let repository = kxed_core::ConfigLoader::testing()
        .with_override(
            "orders_db.url",
            "postgres://orders:pw-0f3e9a7b2c@db.internal:5432/orders",
        )
        .and_then(|loader| loader.with_override("orders_db.api_token", "tok-77c1d0"))
        .and_then(|loader| loader.with_override("orders_db.host", "db.internal"))
        .and_then(|loader| {
            loader.with_override(
                "local_db.url",
                "postgres://postgres:postgres@localhost/postgres",
            )
        })
        .expect("override")
        .load()
        .expect("load");
    let secrets = secret_values(&repository);
    let text = scrub(
        "login rejected pw-0f3e9a7b2c with tok-77c1d0 at db.internal",
        &secrets,
    );
    assert_eq!(
        text,
        "login rejected <redacted> with <redacted> at db.internal"
    );
    // 本地缺省口令不按整词替换，否则 scheme 与库名也被遮掉；连接串里的它照样遮掉。
    let local = scrub(
        "postgres refused postgres://postgres:postgres@localhost/postgres",
        &secrets,
    );
    assert_eq!(
        local,
        "postgres refused postgres://postgres:<redacted>@localhost/postgres"
    );
}

struct Misconfigured;

impl Plugin for Misconfigured {
    async fn start(&mut self, _: PluginRun) -> PluginResult {
        Err(PluginError::config("orders.limit must be at least 1"))
    }
}

/// 配置错误不是依赖不可达：与其他启动档命令一样以 78 结束，交给 `config check` 去报告。
#[tokio::test]
async fn a_configuration_error_still_exits_78_instead_of_a_table() {
    let error = (DOCTOR.run)(app().plugin(Misconfigured), json_args())
        .await
        .err()
        .expect("doctor reports a configuration error");
    assert_eq!(error.code(), Some(CONFIG_CODE));
}
