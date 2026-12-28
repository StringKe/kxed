use super::globals::{ColorMode, Scanned};
use super::render::Console;
use super::text::{cell, printable};
use kxed_core::command::{Cell, Output, Record, Table};
use std::ffi::OsString;

mod check;
mod render;

fn scan(args: &[&str]) -> Scanned {
    let argv: Vec<OsString> = std::iter::once("app")
        .chain(args.iter().copied())
        .map(OsString::from)
        .collect();
    Scanned::scan(&argv)
}

#[test]
fn the_scan_finds_json_color_and_the_command_words() {
    let scanned = scan(&[
        "--env",
        "prod",
        "--config-dir",
        "./cfg",
        "--env-file",
        "/srv/app/.env",
        "task",
        "dead",
        "list",
        "--json",
    ]);
    assert!(scanned.json);
    assert_eq!(scanned.words, ["task", "dead", "list"]);
    assert!(scanned.names(&["task", "dead"]));
    assert!(!scanned.names(&["task", "list"]));

    let colored = scan(&["--color", "always", "about"]);
    assert_eq!(colored.color, ColorMode::Always);
    assert_eq!(colored.words, ["about"]);
    assert_eq!(scan(&["--color=never"]).color, ColorMode::Never);
}

/// `--color` 后面不是合法取值时不消费它：后面的 `--json` 仍生效，clap 的用法错误才会写成 JSON。
#[test]
fn color_does_not_swallow_an_argument_that_is_not_a_mode() {
    let scanned = scan(&["task", "list", "--color", "--json"]);
    assert!(scanned.json);
    assert_eq!(scanned.color, ColorMode::Auto);
    let word = scan(&["--color", "about"]);
    assert_eq!(word.words, ["about"]);
}

#[test]
fn nothing_after_a_double_dash_is_scanned() {
    let scanned = scan(&["orders", "--", "--json", "extra"]);
    assert!(!scanned.json);
    assert_eq!(scanned.words, ["orders"]);
}

/// 不经 `#[kxed::main]` 的进程只对「本 App 的命令」提示分发没有发生：`serve` 与测试过滤条件这类参数不算。
#[test]
fn only_the_first_word_of_a_known_command_counts_as_a_command() {
    let tree = super::tree::Tree::collect(&[]);
    for root in ["about", "config", "routes", "stat"] {
        assert!(tree.has_root(root), "{root}");
    }
    for word in ["serve", "help", "check", "the_scan_finds_json"] {
        assert!(!tree.has_root(word), "{word}");
    }
}

/// 键值结果的 note 写 stderr，日志级别管不到它；`--json` 下 stderr 不写，原因由命令放进结果文档。
#[test]
fn record_notes_go_to_stderr_in_text_mode_only() {
    let record = Record::new()
        .field("dead_letters", Cell::Null)
        .note("reading dead letters failed: connection refused");
    let output = Output::from(record).failed();

    let (mut console, captured) = Console::buffered();
    console.output(&output);
    assert!(captured.stdout().contains("dead_letters"));
    assert_eq!(
        captured.stderr(),
        "note: reading dead letters failed: connection refused\n"
    );

    let (mut console, captured) = Console::buffered();
    console.configure(true, ColorMode::Auto);
    console.output(&output);
    assert_eq!(captured.stderr(), "");
}

/// 远端节点与存储里的文本可能带转义序列：文本输出里控制字符都换成 U+FFFD，换行与制表符保留。
#[test]
fn control_characters_never_reach_the_terminal() {
    let hostile = "v1\u{1b}[2J\u{1b}]0;title\u{7}\u{9b}31m\r\nnext\tcell\u{7f}";
    let shown = printable(hostile);
    assert!(
        shown
            .chars()
            .all(|c| !c.is_control() || c == '\n' || c == '\t')
    );
    assert_eq!(
        shown,
        "v1\u{fffd}[2J\u{fffd}]0;title\u{fffd}\u{fffd}31m\u{fffd}\nnext\tcell\u{fffd}"
    );
    assert_eq!(printable("订单 7 已提交"), "订单 7 已提交");
    assert_eq!(printable("a\u{202e}b\u{2067}c"), "a\u{fffd}b\u{fffd}c");
}

/// 文本模式下的 `Output::Value` 同样清理：serde_json 不转义的 C1 控制符、DEL 与方向控制符到不了终端，键也一样；
/// `--json` 的文档原样给脚本。
#[test]
fn a_value_document_is_cleaned_in_text_mode_only() {
    let hostile = serde_json::json!({
        "note\u{9b}31m": ["ok", "a\u{202e}b", { "inner": "x\u{7f}y\u{85}z" }],
        "count": 7,
    });
    let output = Output::value(&hostile).expect("a JSON value");

    let (mut console, captured) = Console::buffered();
    console.output(&output);
    let shown = captured.stdout();
    assert!(
        shown.chars().all(|c| !c.is_control() || c == '\n'),
        "{shown:?}"
    );
    assert!(!shown.contains('\u{202e}'), "{shown:?}");
    assert!(shown.contains("a\u{fffd}b"), "{shown:?}");
    assert!(shown.contains("x\u{fffd}y\u{fffd}z"), "{shown:?}");
    assert!(shown.contains("note\u{fffd}31m"), "{shown:?}");
    assert!(shown.contains("\"count\": 7"), "{shown:?}");

    let (mut console, captured) = Console::buffered();
    console.configure(true, ColorMode::Auto);
    console.output(&output);
    let document: serde_json::Value = serde_json::from_str(&captured.stdout()).expect("JSON");
    assert_eq!(document, hostile);
}

/// 单元格里的换行、制表与方向控制符都换掉：账户自己能改的显示名伪造不出表格里的另一行。
#[test]
fn a_cell_never_spans_lines_or_columns() {
    assert_eq!(cell("x\n1\troot\r"), "x\u{fffd}1\u{fffd}root\u{fffd}");
    let forged = "x\n9  root  Root  false  true";
    let mut table = Table::new(["user", "display_name"]).paged(Some("7\n8".to_owned()));
    table.push((7_i64, forged));
    let record = Record::new().field("display_name", forged);
    for output in [Output::from(table), Output::from(record)] {
        let (mut console, captured) = Console::buffered();
        console.output(&output);
        let shown = captured.stdout();
        assert!(shown.contains("x\u{fffd}9  root"), "{shown}");
        assert!(!shown.lines().any(|line| line.starts_with('9')), "{shown}");
    }
}

/// `migrate` 是未知命令时，只有注册了 SeaOrmPlugin 而没编入迁移命令的 binary 得到指向 feature 的说明。
#[test]
fn a_missing_migrate_command_names_the_feature_that_adds_it() {
    let note = super::tree::migrate_note("migrate", true, false).expect("a note");
    assert!(note.contains("seaorm-migration"), "{note}");
    assert_eq!(super::tree::migrate_note("migrate", false, false), None);
    assert_eq!(super::tree::migrate_note("migrate", true, true), None);
    assert_eq!(super::tree::migrate_note("migrat", true, false), None);
}

#[tokio::test]
async fn global_config_dir_and_env_file_options_apply_and_keep_service_env_file_intact() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_dir = dir.path().join("custom-config");
    std::fs::create_dir_all(cfg_dir.join("environments/production")).unwrap();
    std::fs::write(
        cfg_dir.join("server.toml"),
        "http.bind = \"127.0.0.1:4100\"\n",
    )
    .unwrap();
    std::fs::write(
        cfg_dir.join("environments/production/server.toml"),
        "http.bind = \"127.0.0.1:4200\"\n",
    )
    .unwrap();
    let env_file = dir.path().join("shared.env");
    std::fs::write(
        &env_file,
        "KXED_ENV=production\nKXED__SERVER__HTTP__BIND=127.0.0.1:4300\n",
    )
    .unwrap();

    let (mut console, captured) = Console::buffered();
    let argv: Vec<OsString> = [
        "app",
        "config",
        "show",
        "--json",
        "--config-dir",
        cfg_dir.to_str().unwrap(),
        "--env-file",
        env_file.to_str().unwrap(),
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let outcome = super::dispatch::dispatch(
        crate::App::new().config(kxed_core::ConfigLoader::new().read_process_environment(false)),
        argv,
        &mut console,
    )
    .await;
    assert!(matches!(outcome, super::dispatch::Dispatched::Exit(0)));
    let rows: serde_json::Value = serde_json::from_str(&captured.stdout()).expect("json");
    let bind = rows
        .as_array()
        .expect("config show table")
        .iter()
        .find(|row| row["key"] == "server.http.bind")
        .expect("server.http.bind row");
    assert_eq!(bind["value"], "127.0.0.1:4300", "{rows}");

    // `serve --config-dir ... --env-file ...` 同样透传进 ConfigLoader。
    let (mut console, _) = Console::buffered();
    let serve_argv: Vec<OsString> = [
        "app",
        "serve",
        "--config-dir",
        cfg_dir.to_str().unwrap(),
        "--env-file",
        env_file.to_str().unwrap(),
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let serve_outcome = super::dispatch::dispatch(
        crate::App::new().config(kxed_core::ConfigLoader::new().read_process_environment(false)),
        serve_argv,
        &mut console,
    )
    .await;
    let super::dispatch::Dispatched::Serve(served_app) = serve_outcome else {
        panic!("expected Dispatched::Serve");
    };
    let repo = served_app.loader().load().expect("load served config");
    assert_eq!(repo.environment(), "production");
    assert_eq!(
        repo.get::<String>("server.http.bind").unwrap(),
        "127.0.0.1:4300"
    );

    // `service show --env-file` 的值写进 unit 的 `EnvironmentFile=`，不与全局 `--env-file` 冲突。
    let (mut console, captured) = Console::buffered();
    let service_argv: Vec<OsString> = [
        "app",
        "service",
        "show",
        "--format",
        "systemd",
        "--env-file",
        "/etc/kxed/future.env",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let outcome = super::dispatch::dispatch(crate::App::new(), service_argv, &mut console).await;
    assert!(matches!(outcome, super::dispatch::Dispatched::Exit(0)));
    assert!(
        captured
            .stdout()
            .contains("EnvironmentFile=/etc/kxed/future.env"),
        "{}",
        captured.stdout()
    );
}
