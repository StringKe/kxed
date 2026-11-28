//! `config check`、`config show` 与离线应用命令：不监听、不打开 Task 存储；配置错误在预检与 serve 下都退出 78。

use crate::support::{
    cli, cli_with, json_error, row_where, Running, Workdir, SECURITY_ENV, STALL_ENV,
};

const BAD_SURFACE: (&str, &str) = ("KXED__FABRIC__ALLOW_PROCESS_LOCAL", "caches");
const SECRET: &str = "hunter2-must-not-print";

fn untouched(work: &Workdir) {
    assert!(
        !work.addr_file().exists(),
        "an offline command wrote the address file"
    );
    assert!(
        !work.path().join("tasks.sqlite").exists(),
        "an offline command opened the Task storage"
    );
}

#[test]
fn config_check_passes_with_zero_and_fails_with_78_without_starting() {
    let work = Workdir::create();
    let passed = cli(&work, &["config", "check"]);
    passed.expect_code(0);
    assert!(passed.stdout.starts_with("config check: PASS"), "{passed}");

    let failed = cli_with(&work, &["config", "check"], &[BAD_SURFACE]);
    failed.expect_code(78);
    assert!(failed.stdout.starts_with("config check: FAIL"), "{failed}");
    assert!(failed.stdout.contains("allow_process_local"), "{failed}");

    let report = cli_with(&work, &["config", "check", "--json"], &[BAD_SURFACE]);
    report.expect_code(78);
    let report = report.json();
    assert_eq!(report["status"], "FAIL", "{report}");
    assert!(
        !report["errors"].as_array().expect("errors").is_empty(),
        "{report}"
    );
    assert!(report["files"].is_array(), "{report}");
    let consistent = report["cluster_consistent"]
        .as_array()
        .expect("cluster_consistent");
    assert!(
        consistent
            .iter()
            .any(|entry| entry["key"] == "fabric.cluster.id" && entry["fingerprint"].is_string()),
        "{report}"
    );
    untouched(&work);
}

/// 日志变量写错时预检照常给出整份报告并把它列为一条错误；不需要这个变量的命令不受它影响。
#[test]
fn an_invalid_log_variable_is_an_error_inside_the_report() {
    let work = Workdir::create();
    for (variable, value, reason) in [
        ("RUST_LOG", "kxed=[", "log filter is invalid"),
        ("KXED_LOG_FORMAT", "yaml", "KXED_LOG_FORMAT"),
    ] {
        let report = cli_with(&work, &["config", "check", "--json"], &[(variable, value)]);
        report.expect_code(78);
        let report = report.json();
        assert_eq!(report["status"], "FAIL", "{variable}: {report}");
        let errors = report["errors"].as_array().expect("errors");
        assert!(
            errors
                .iter()
                .any(|error| error.as_str().is_some_and(|error| error.contains(reason))),
            "{variable}: {report}"
        );
        assert!(report["names"].is_array(), "{variable}: {report}");
    }
    let verbose = cli_with(
        &work,
        &["smoke", "greet", "ann", "-v", "--json"],
        &[("RUST_LOG", "kxed=[")],
    );
    verbose.expect_code(0);
    assert_eq!(verbose.json()["message"], "hello, ann", "{verbose}");
    untouched(&work);
}

/// `config.strict = false` 下未认领的 namespace 只告警：预检通过，告警写在 stderr，报告仍是 stdout 上的一份文档。
#[test]
fn a_lenient_check_passes_and_still_warns_on_stderr() {
    let work = Workdir::create();
    let lenient = [("KXED__CONFIG__STRICT", "false"), ("KXED__SERVR__X", "1")];
    let report = cli_with(&work, &["config", "check", "--json"], &lenient);
    report.expect_code(0);
    assert!(report.stderr.contains("no schema owner"), "{report}");
    assert!(report.stderr.contains("servr"), "{report}");
    let document = report.json();
    assert_eq!(document["status"], "PASS", "{report}");
    assert_eq!(
        document["unclaimed"],
        kxed::serde_json::json!(["servr"]),
        "{report}"
    );
    untouched(&work);
}

#[test]
fn serve_exits_78_on_the_same_configuration_error() {
    let work = Workdir::create();
    let mut serve = Running::spawn(&work, &[], &[BAD_SURFACE]);
    let status = serve.wait();
    assert_eq!(status.code(), Some(78), "{}", serve.output());
    assert!(
        serve.output().contains("allow_process_local"),
        "{}",
        serve.output()
    );
    assert!(!work.addr_file().exists());
}

/// plugin 的配置判定在预检、`serve` 与启动档命令里是同一结论、同一个退出码；启动档命令不把它报成存储不可用的 69。
#[test]
fn a_plugin_configuration_error_exits_78_in_the_check_serve_and_boot_commands() {
    let work = Workdir::create();
    let misconfigured = [(STALL_ENV, "misconfigured")];
    let reason = "the smoke plugin rejects its configuration";
    let report = cli_with(&work, &["config", "check"], &misconfigured);
    report.expect_code(78);
    assert!(report.stdout.contains(reason), "{report}");

    let mut serve = Running::spawn(&work, &[], &misconfigured);
    let status = serve.wait();
    assert_eq!(status.code(), Some(78), "{}", serve.output());
    assert!(serve.output().contains(reason), "{}", serve.output());

    let listed = cli_with(&work, &["task", "list"], &misconfigured);
    listed.expect_code(78);
    assert!(listed.stderr.contains(reason), "{listed}");
    let json = cli_with(&work, &["task", "list", "--json"], &misconfigured);
    json.expect_code(78);
    assert_eq!(json_error(&json)["code"], "config", "{json}");
    assert!(!work.addr_file().exists());
}

/// 官方 plugin 的配置判定与应用 plugin 同一口径：Security 的 `redis` 限流后端缺连接池时，预检、`serve` 与启动档命令都以 78 结束。
#[test]
fn an_official_plugin_configuration_error_exits_78_in_the_check_serve_and_boot_commands() {
    let work = Workdir::create();
    let unbacked = [
        (SECURITY_ENV, "1"),
        ("KXED__SECURITY__RATE_LIMIT__BACKEND", "redis"),
    ];
    let reason = "security.rate_limit.backend = \"redis\" requires";
    let report = cli_with(&work, &["config", "check"], &unbacked);
    report.expect_code(78);
    assert!(report.stdout.contains(reason), "{report}");

    let mut serve = Running::spawn(&work, &[], &unbacked);
    let status = serve.wait();
    assert_eq!(status.code(), Some(78), "{}", serve.output());
    assert!(serve.output().contains(reason), "{}", serve.output());

    let listed = cli_with(&work, &["task", "list", "--json"], &unbacked);
    listed.expect_code(78);
    assert_eq!(json_error(&listed)["code"], "config", "{listed}");
    assert!(!work.addr_file().exists());
}

/// 部署经环境变量给出的集群 PSK 不进启动档命令：离线的 `config show` 证明这一层确实有值，命令进程的配置仓库里已经没有；
/// 同一读法读得到环境变量给出的 `smoke.token`，说明没有不是因为读不到。
#[test]
fn a_boot_command_drops_the_cluster_key_given_through_the_environment() {
    const CLUSTER_PSK: &str = "cluster-psk-0123456789abcdef0123456789abcdef";
    const PREVIOUS_PSK: &str = "previous-psk-0123456789abcdef0123456789abcdef";
    let work = Workdir::create();
    let cluster = [
        ("KXED__FABRIC__PSK", CLUSTER_PSK),
        ("KXED__FABRIC__PSK_ACCEPT", PREVIOUS_PSK),
        ("KXED__SMOKE__TOKEN", SECRET),
    ];
    let shown = cli_with(&work, &["config", "show", "fabric", "--json"], &cluster);
    shown.expect_code(0);
    assert!(!shown.stdout.contains(CLUSTER_PSK), "{shown}");
    let shown = shown.json();
    for key in ["fabric.psk", "fabric.psk_accept"] {
        let row = row_where(&shown, "key", key).unwrap_or_else(|| panic!("{key}: {shown}"));
        assert_eq!(row["value"], "<redacted>", "{shown}");
    }

    let identity = cli_with(&work, &["smoke", "identity", "--json"], &cluster);
    identity.expect_code(0);
    assert!(!identity.stdout.contains(CLUSTER_PSK), "{identity}");
    let identity = identity.json();
    assert_eq!(identity["token_set"], true, "{identity}");
    assert_eq!(identity["psk_set"], false, "{identity}");
    assert_eq!(identity["psk_accept_set"], false, "{identity}");
}

/// HTTP 与 management 写成同一个地址是 transport 在绑定前拒绝的配置错误：预检与 `serve` 都以 78 结束，不报成端口被占用。
#[test]
fn serve_exits_78_when_two_listeners_share_an_address() {
    let work = Workdir::create();
    let picked = std::net::TcpListener::bind("127.0.0.1:0").expect("pick a port");
    let shared = picked.local_addr().expect("picked address").to_string();
    drop(picked);
    let clash = [
        ("KXED__SERVER__HTTP__BIND", shared.as_str()),
        ("KXED__SERVER__MANAGEMENT__BIND", shared.as_str()),
    ];
    let reason = "both bind TCP";
    let report = cli_with(&work, &["config", "check"], &clash);
    report.expect_code(78);
    assert!(report.stdout.contains(reason), "{report}");

    let mut serve = Running::spawn(&work, &[], &clash);
    let status = serve.wait();
    assert_eq!(status.code(), Some(78), "{}", serve.output());
    assert!(serve.output().contains(reason), "{}", serve.output());
    assert!(!work.addr_file().exists());
}

/// 业务端口离开回环又没有运维端口，是 transport 在 build 阶段拒绝的配置错误：预检与 `serve` 都以 78 结束。
#[test]
fn serve_exits_78_when_a_public_bind_has_no_management_listener() {
    let work = Workdir::create();
    let exposed = [
        ("KXED__SERVER__HTTP__BIND", "0.0.0.0:0"),
        ("KXED__SERVER__MANAGEMENT__BIND", ""),
    ];
    let reason = "server.management.bind is required";
    let report = cli_with(&work, &["config", "check"], &exposed);
    report.expect_code(78);
    assert!(report.stdout.contains(reason), "{report}");

    let mut serve = Running::spawn(&work, &[], &exposed);
    let status = serve.wait();
    assert_eq!(status.code(), Some(78), "{}", serve.output());
    assert!(serve.output().contains(reason), "{}", serve.output());
    assert!(!work.addr_file().exists());
}

#[test]
fn config_show_redacts_secrets_and_follows_the_selected_environment() {
    let work = Workdir::create();
    let config = work.path().join("config");
    std::fs::create_dir_all(config.join("environments/staging")).expect("config directories");
    std::fs::write(config.join("smoke.toml"), "greeting = \"base\"\n").expect("base file");
    std::fs::write(
        config.join("environments/staging/smoke.toml"),
        "greeting = \"staged\"\n",
    )
    .expect("staging file");
    let secret = [("KXED__SMOKE__TOKEN", SECRET)];

    let text = cli_with(&work, &["config", "show", "smoke"], &secret);
    text.expect_code(0);
    assert!(!text.stdout.contains(SECRET), "{text}");
    assert!(!text.stderr.contains(SECRET), "{text}");
    assert!(text.stdout.contains("<redacted>"), "{text}");

    let shown = cli_with(&work, &["config", "show", "smoke", "--json"], &secret);
    shown.expect_code(0);
    assert!(!shown.stdout.contains(SECRET), "{shown}");
    let shown = shown.json();
    let token = row_where(&shown, "key", "smoke.token").expect("smoke.token is listed");
    assert_eq!(token["value"], "<redacted>", "{shown}");
    let greeting = row_where(&shown, "key", "smoke.greeting").expect("smoke.greeting is listed");
    assert!(greeting["value"].to_string().contains("base"), "{shown}");

    let staged = cli_with(
        &work,
        &["--env", "staging", "config", "show", "smoke", "--json"],
        &secret,
    );
    staged.expect_code(0);
    let staged = staged.json();
    let greeting = row_where(&staged, "key", "smoke.greeting").expect("smoke.greeting is listed");
    assert!(greeting["value"].to_string().contains("staged"), "{staged}");

    let greeted = cli_with(
        &work,
        &["--env", "staging", "smoke", "greet", "ann", "--json"],
        &secret,
    );
    greeted.expect_code(0);
    assert!(!greeted.stdout.contains(SECRET), "{greeted}");
    let greeted = greeted.json();
    assert_eq!(greeted["message"], "staged, ann", "{greeted}");
    assert_eq!(greeted["environment"], "staging", "{greeted}");
    assert_eq!(greeted["token_set"], true, "{greeted}");
    untouched(&work);
}
