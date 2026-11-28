use super::super::ai::{CREATE, DESCRIBE};
use super::super::routes::ROUTES;
use super::{call, json_of};
use crate::app::config_check_tests::runtime_with;
use crate::App;
use kxed_core::command::{Output, ParsedArgs};
use serde_json::json;

#[tokio::test]
async fn ai_describe_exports_summary_and_full_contract_graph() {
    let summary = call(
        &DESCRIBE,
        App::new().config(runtime_with(&[])),
        ParsedArgs::new(),
    )
    .await;
    assert_eq!(summary.code, 0);
    let record = summary.output.to_json();
    assert_eq!(record["config_status"], "PASS", "{record}");

    let mut args = ParsedArgs::new();
    args.set_flag("json");
    let full = json_of(&DESCRIBE, App::new().config(runtime_with(&[])), args).await;
    assert!(full["about"]["kxed_version"].is_string(), "{full}");
    assert!(full["routes"]["items"].is_array(), "{full}");
    assert!(full["procedures"].is_array(), "{full}");
    assert!(full["tasks"].is_array(), "{full}");
    assert!(full["events"].is_array(), "{full}");
    assert!(full["residents"].is_array(), "{full}");
    assert_eq!(full["config_check"]["status"], "PASS", "{full}");
}

#[tokio::test]
async fn ai_create_generates_and_checks_tailored_guidelines() {
    let mut stdout_args = ParsedArgs::new();
    stdout_args.set_flag("stdout");
    let printed = call(&CREATE, App::new().config(runtime_with(&[])), stdout_args).await;
    assert_eq!(printed.code, 0);
    let Output::Text(markdown) = printed.output else {
        panic!("expected text output");
    };
    assert!(markdown.contains("# AGENTS.md - kxed Application Guidelines"));
    assert!(markdown.contains("cargo run -- ai describe --json"));

    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("AGENTS.md");
    let path_str = target.to_str().expect("utf8 path").to_owned();

    let mut write_args = ParsedArgs::new();
    write_args.push("out", &path_str);
    let written = call(&CREATE, App::new().config(runtime_with(&[])), write_args).await;
    assert_eq!(written.code, 0);

    let mut check_args = ParsedArgs::new();
    check_args.push("out", &path_str);
    check_args.set_flag("check");
    let matched = call(&CREATE, App::new().config(runtime_with(&[])), check_args).await;
    assert_eq!(matched.code, 0);

    std::fs::write(&target, "outdated").expect("tamper");
    let mut drift_args = ParsedArgs::new();
    drift_args.push("out", &path_str);
    drift_args.set_flag("check");
    let drifted = call(&CREATE, App::new().config(runtime_with(&[])), drift_args).await;
    assert_eq!(drifted.code, 1);
}

#[tokio::test]
async fn config_check_and_ai_describe_surface_typo_hints_and_route_prefix_guidance() {
    let typo_app = App::new().config(runtime_with(&[("servr.http.bind", json!("127.0.0.1:0"))]));
    let report = typo_app.check_config();
    assert!(!report.is_ok());
    assert!(
        report
            .hints
            .iter()
            .any(|hint| hint.contains("`servr` is close to `server`")),
        "{report:?}"
    );

    let described = call(&DESCRIBE, typo_app, ParsedArgs::new()).await;
    let Output::Record(record) = described.output else {
        panic!("expected record output");
    };
    assert!(
        record
            .notes()
            .iter()
            .any(|note| note.contains("config error:")),
        "{:?}",
        record.notes()
    );
    assert!(
        record
            .notes()
            .iter()
            .any(|note| note.contains("`servr` is close to `server`")),
        "{:?}",
        record.notes()
    );

    let mut no_slash = ParsedArgs::new();
    no_slash.push("path", "orders");
    let filtered = call(&ROUTES, App::new().config(runtime_with(&[])), no_slash).await;
    let Output::Table(table) = filtered.output else {
        panic!("expected table");
    };
    assert!(table.rows().is_empty());
    assert!(
        table.empty_message().contains("--path /orders"),
        "{}",
        table.empty_message()
    );
}
