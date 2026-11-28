#![cfg(all(feature = "testing", feature = "procedure-client"))]

//! `./app rpc list` 与 `./app rpc plan` 按真实命令执行：输出列、放置结论、退出码，以及 `rpc.local` 前缀不匹配时的冲突。

use kxed::config::ConfigLoader;
use kxed::prelude::*;
use serde_json::Value;

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Receipt {
    pub id: u64,
}

#[query(name = "probe.ping", public)]
async fn probe_ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[query(name = "probe.local.receipt")]
async fn probe_receipt(_ctx: &AppCtx) -> Result<Receipt, AppErr> {
    Ok(Receipt { id: 1 })
}

#[mutation(name = "probe.sweep", internal)]
async fn probe_sweep(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

fn app(overrides: &[(&str, Value)]) -> App {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, value.clone()).unwrap();
    }
    App::new().without_logging().config(loader)
}

fn rows(stdout: &str) -> Vec<Value> {
    let document: Value = serde_json::from_str(stdout).expect(stdout);
    document.as_array().cloned().unwrap_or_default()
}

fn row<'a>(rows: &'a [Value], name: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("{name} is listed: {rows:?}"))
}

fn remote(local: &[&str]) -> Vec<(&'static str, Value)> {
    vec![
        ("rpc.remote", Value::from("http://127.0.0.1:1")),
        ("rpc.local", serde_json::json!(local)),
    ]
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn rpc_list_shows_the_access_summary_int64_count_and_placement() {
    let listed = app(&[]).call(["rpc", "list", "--json"]).await;
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    let listed = rows(&listed.stdout);
    let ping = row(&listed, "probe.ping");
    assert_eq!(
        (&ping["kind"], &ping["exposure"], &ping["placement"]),
        (&"query".into(), &"public".into(), &"local".into())
    );
    assert_eq!(
        row(&listed, "probe.local.receipt")["int64_fields"],
        "1",
        "the u64 in the output counts"
    );
    assert_eq!(row(&listed, "probe.sweep")["exposure"], "internal");

    let text = app(&[]).call(["rpc", "list"]).await;
    assert_eq!(text.code, 0, "{}", text.stderr);
    let header = text.stdout.lines().next().unwrap_or_default();
    assert!(
        header.contains("INT64_FIELDS") && header.ends_with("PLACEMENT"),
        "{}",
        text.stdout
    );

    let split = app(&remote(&["probe.local."]))
        .call(["rpc", "list", "--json"])
        .await;
    assert_eq!(split.code, 0, "{}", split.stderr);
    let split = rows(&split.stdout);
    assert_eq!(row(&split, "probe.ping")["placement"], "remote");
    assert_eq!(row(&split, "probe.local.receipt")["placement"], "local");
    assert_eq!(row(&split, "probe.sweep")["placement"], "local");
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn rpc_plan_prints_each_placement_with_its_reason() {
    let planned = app(&remote(&["probe.local."]))
        .call(["rpc", "plan", "--json"])
        .await;
    assert_eq!(planned.code, 0, "{}", planned.stderr);
    let planned = rows(&planned.stdout);
    let ping = row(&planned, "probe.ping");
    assert_eq!(ping["placement"], "remote");
    assert_eq!(ping["reason"], "forwarded to http://127.0.0.1:1");
    let receipt = row(&planned, "probe.local.receipt");
    assert_eq!(receipt["placement"], "local");
    assert_eq!(receipt["reason"], "matches rpc.local prefix `probe.local.`");
    assert_eq!(receipt["position"], "local");
    assert_eq!(
        row(&planned, "probe.sweep")["reason"],
        "internal procedures never leave the process"
    );

    let alone = app(&[]).call(["rpc", "plan", "--json"]).await;
    assert_eq!(alone.code, 0, "{}", alone.stderr);
    assert_eq!(
        row(&rows(&alone.stdout), "probe.ping")["reason"],
        "no rpc.remote, so everything runs here"
    );
}

/// 与启动失败同一口径：`rpc_placement_conflict`，按配置错误以 78 退出，列出每个不匹配的前缀。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn rpc_plan_reports_unmatched_prefixes_as_a_placement_conflict() {
    let conflict = app(&remote(&["probe.local.", "fs.", "probe.sweep"]))
        .call(["rpc", "plan", "--json"])
        .await;
    assert_eq!(
        conflict.code, 78,
        "{}\n{}",
        conflict.stdout, conflict.stderr
    );
    let report: Value = serde_json::from_str(&conflict.stderr)
        .or_else(|_| serde_json::from_str(&conflict.stdout))
        .unwrap_or_else(|_| panic!("a JSON error: {} {}", conflict.stdout, conflict.stderr));
    let error = &report["error"];
    assert_eq!(
        (&error["code"], &error["exit"]),
        (&"rpc_placement_conflict".into(), &78.into()),
        "{report}"
    );
    let message = error["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("`fs.` matches no registered procedure"),
        "{message}"
    );
    assert!(
        message.contains("`probe.sweep` matches no registered procedure"),
        "an internal name does not satisfy a prefix: {message}"
    );
    assert!(!message.contains("`probe.local.`"), "{message}");

    let text = app(&remote(&["fs."])).call(["rpc", "plan"]).await;
    text.assert_code(78)
        .assert_stderr_contains("rpc.local prefix `fs.` matches no registered procedure")
        .assert_stderr_contains("note:")
        .assert_stderr_contains("probe.sweep");

    let check = app(&remote(&["fs."]))
        .call(["config", "check", "--json"])
        .await;
    check.assert_code(78);
    let report: Value = check.json();
    assert_eq!(report["status"], "FAIL");
    assert!(
        report["errors"].as_array().unwrap().iter().any(|err| err
            .as_str()
            .unwrap_or_default()
            .contains("`fs.` matches no registered procedure")),
        "{report}"
    );
}
