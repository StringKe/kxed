use super::globals::{ColorMode, Scanned};
use super::render::{printable, Console};
use kxed_core::command::{Cell, Output, Record};
use std::ffi::OsString;

fn scan(args: &[&str]) -> Scanned {
    let argv: Vec<OsString> = std::iter::once("app")
        .chain(args.iter().copied())
        .map(OsString::from)
        .collect();
    Scanned::scan(&argv)
}

#[test]
fn the_scan_finds_json_color_and_the_command_words() {
    let scanned = scan(&["--env", "prod", "task", "dead", "list", "--json"]);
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
    assert!(shown
        .chars()
        .all(|c| !c.is_control() || c == '\n' || c == '\t'));
    assert_eq!(
        shown,
        "v1\u{fffd}[2J\u{fffd}]0;title\u{fffd}\u{fffd}31m\u{fffd}\nnext\tcell\u{fffd}"
    );
    assert_eq!(printable("订单 7 已提交"), "订单 7 已提交");
}
