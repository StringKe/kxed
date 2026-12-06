//! 命令树的帮助、用法错误与按 plugin 注册出现的命令。

use crate::support::{cli, cli_with, Workdir, PROBE_ENV};

const ANSI: &str = "\u{1b}[";

fn lists(help: &str, name: &str) -> bool {
    help.lines()
        .any(|line| line.split_whitespace().next() == Some(name))
}

#[test]
fn help_lists_builtin_and_application_groups_without_color_off_a_terminal() {
    let work = Workdir::create();
    let help = cli(&work, &["--help"]);
    help.expect_code(0);
    for group in [
        "task", "cron", "event", "config", "routes", "about", "stat", "smoke",
    ] {
        assert!(lists(&help.stdout, group), "{group} is missing from {help}");
    }
    assert!(
        !lists(&help.stdout, "migrate"),
        "no SeaOrmPlugin is registered: {help}"
    );
    assert!(!help.stdout.contains(ANSI), "{help}");
    // 组说明各由声明它的 crate 登记：内建的、capability 的与应用自己的都在。
    for about in [
        "Check and show the configuration that serve uses",
        "Commands of the smoke app",
    ] {
        assert!(
            help.stdout.contains(about),
            "{about} is missing from {help}"
        );
    }
    let task = cli(&work, &["task", "--help"]);
    task.expect_code(0);
    assert!(
        task.stdout.contains("List, requeue and purge dead letters"),
        "{task}"
    );

    let colored = cli(&work, &["--color", "always", "--help"]);
    colored.expect_code(0);
    assert!(colored.stdout.contains(ANSI), "{colored}");

    let version = cli(&work, &["--version"]);
    version.expect_code(0);
    assert!(
        version.stdout.contains(env!("CARGO_PKG_VERSION")),
        "{version}"
    );
}

#[test]
fn an_unknown_command_or_a_bad_argument_exits_64_with_the_reason() {
    let work = Workdir::create();
    let unknown = cli(&work, &["tsak", "list"]);
    unknown.expect_code(64);
    assert!(unknown.stdout.is_empty(), "{unknown}");
    assert!(
        unknown.stderr.contains("'task'"),
        "no suggestion: {unknown}"
    );

    let mistyped = cli(&work, &["smoke", "greet", "ann", "--times", "many"]);
    mistyped.expect_code(64);
    assert!(mistyped.stderr.contains("many"), "{mistyped}");
    assert!(mistyped.stderr.contains("times"), "{mistyped}");
    let missing = cli(&work, &["smoke", "greet"]);
    missing.expect_code(64);
    let refused = cli(&work, &["smoke", "greet", "ann", "--times", "99"]);
    refused.expect_code(64);
    assert!(refused.stderr.contains("1..=16"), "{refused}");
    assert!(refused.stderr.contains("--times"), "{refused}");
    let usage = cli(&work, &["smoke", "greet", "--help"]);
    usage.expect_code(0);
    assert!(usage.stdout.contains("[range: 1..=16]"), "{usage}");

    // `--color` 后面不是取值时不吞掉它：`--json` 仍生效，clap 的用法错误也写成 JSON。
    let unparsed = cli(&work, &["task", "list", "--color", "--json"]);
    unparsed.expect_code(64);
    assert!(unparsed.stderr.trim_start().starts_with('{'), "{unparsed}");

    let greeted = cli(
        &work,
        &["smoke", "greet", "ann", "--times", "2", "--shout", "--json"],
    );
    greeted.expect_code(0);
    assert_eq!(
        greeted.json()["message"],
        "HELLO, ANN HELLO, ANN",
        "{greeted}"
    );
}

#[test]
fn a_plugin_command_appears_only_when_its_plugin_is_registered() {
    let work = Workdir::create();
    let without = cli(&work, &["--help"]);
    without.expect_code(0);
    assert!(!lists(&without.stdout, "canary"), "{without}");
    let unregistered = cli(&work, &["canary", "ping"]);
    unregistered.expect_code(64);
    assert!(
        unregistered
            .stderr
            .contains("\"canary ping\" belongs to ProbePlugin, which this app does not register"),
        "{unregistered}"
    );

    let probe = [(PROBE_ENV, "1")];
    let with = cli_with(&work, &["--help"], &probe);
    with.expect_code(0);
    assert!(lists(&with.stdout, "canary"), "{with}");
    let pinged = cli_with(&work, &["canary", "ping"], &probe);
    pinged.expect_code(0);
    assert_eq!(pinged.stdout.trim_end(), "pong", "{pinged}");
}
