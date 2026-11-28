//! 模块名说清职责，测试文件只有三种形状：单文件 `tests.rs`、`tests/mod.rs` 加主题文件、紧挨被测模块的 `<x>_tests.rs`。

use super::{identifier, is_comment, is_test_path};
use std::collections::BTreeSet;

const BANNED: &[&str] = &["errors", "utils", "util", "helpers", "misc", "common"];
const TEST_HELPERS: &[&str] = &["helpers.rs", "helper.rs", "fixture.rs"];
const ITEMS: &[&str] = &["pub struct ", "pub enum ", "pub trait "];

pub(super) fn path_failures(names: &[String]) -> Vec<String> {
    let all: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let mut dirs = BTreeSet::new();
    for name in &all {
        let mut rest = *name;
        while let Some((parent, _)) = rest.rsplit_once('/') {
            dirs.insert(parent);
            rest = parent;
        }
    }
    let mut failures = Vec::new();
    let mut reported = BTreeSet::new();
    for name in names.iter().filter(|name| name.ends_with(".rs")) {
        let (dir, file) = name.rsplit_once('/').unwrap_or(("", name.as_str()));
        let module = module_name(dir, file);
        if !is_test_path(name) && BANNED.contains(&module) {
            failures.push(format!("{name}:1: module `{module}` does not say what it owns; name it after its main type or concern"));
        }
        if let Some(subject) = file.strip_suffix("_tests.rs") {
            let paired = [
                format!("{dir}/{subject}.rs"),
                format!("{dir}/{subject}/mod.rs"),
            ];
            if !paired.iter().any(|path| all.contains(path.as_str())) {
                failures.push(format!("{name}:1: {file} mirrors no module {subject}.rs or {subject}/mod.rs beside it; move it to tests/<topic>.rs"));
            }
            if name.contains("/src/") && dir.split('/').any(|segment| segment == "tests") {
                failures.push(format!("{name}:1: a *_tests.rs file inside a tests/ directory; name the topic file without the _tests suffix"));
            }
        }
        if file == "tests.rs" && dirs.contains(format!("{dir}/tests").as_str()) {
            failures.push(format!(
                "{name}:1: {dir} has both tests.rs and tests/; keep one of them"
            ));
        }
        if is_test_path(name) && (TEST_HELPERS.contains(&file) || file.starts_with("test_")) {
            failures.push(format!("{name}:1: shared test code lives in support.rs or <topic>_support.rs; fixtures/ holds data files"));
        }
        let suffixed = dir.split('/').find(|segment| segment.ends_with("_tests"));
        if let Some(segment) = suffixed {
            let at = &dir[..dir.find(segment).unwrap_or(0) + segment.len()];
            if reported.insert(at.to_owned()) {
                failures.push(format!(
                    "{at}/: test directories are named tests/, not *_tests/"
                ));
            }
        }
    }
    failures
}

/// `x.rs` 的模块名是 `x`，`x/mod.rs` 的是 `x`。
fn module_name<'a>(dir: &'a str, file: &'a str) -> &'a str {
    match file {
        "mod.rs" => dir.rsplit('/').next().unwrap_or(dir),
        _ => file.strip_suffix(".rs").unwrap_or(file),
    }
}

/// 模块名是主类型名去掉下划线连写时（`codeeditor` 对 `CodeEditor`），要写成 `code_editor`。
pub(super) fn concatenated(name: &str, lines: &[&str]) -> Vec<String> {
    let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
    let module = module_name(dir, file);
    if module.contains('_') || matches!(module, "lib" | "main" | "build") {
        return Vec::new();
    }
    let mut failures = Vec::new();
    for (index, line) in lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !is_comment(line))
    {
        let trimmed = line.trim_start();
        let Some(rest) = ITEMS.iter().find_map(|item| trimmed.strip_prefix(item)) else {
            continue;
        };
        let snake = snake_case(identifier(rest));
        if snake.contains('_') && snake.replace('_', "") == module {
            failures.push(format!(
                "{name}:{}: module `{module}` spells `{}` without underscores; name the module `{snake}`",
                index + 1,
                identifier(rest)
            ));
        }
    }
    failures
}

/// `CodeEditor` -> `code_editor`，`HTTPClient` -> `http_client`。
pub(super) fn snake_case(name: &str) -> String {
    let characters: Vec<char> = name.chars().collect();
    let mut snake = String::with_capacity(name.len() + 4);
    for (index, character) in characters.iter().enumerate() {
        if character.is_ascii_uppercase() && index > 0 {
            let previous = characters[index - 1];
            let next_lower = characters
                .get(index + 1)
                .is_some_and(char::is_ascii_lowercase);
            if previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_lower)
            {
                snake.push('_');
            }
        }
        snake.push(character.to_ascii_lowercase());
    }
    snake
}
