use super::globals::{ColorMode, Scanned};
use super::render::printable;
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
