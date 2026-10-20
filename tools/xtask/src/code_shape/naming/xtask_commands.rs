//! xtask 命令名以实现模块名开头、入口函数叫 `run`：贡献者按命令名就能找到实现，确属例外的分支登记在 `exceptions::XTASK_COMMANDS`。

use super::exceptions::XTASK_COMMANDS;

pub(super) const MAIN: &str = "tools/xtask/src/main.rs";

/// `"code-shape" => code_shape::run(args)` 一类分支：命令名以模块名开头，入口函数叫 `run`。
pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some((command, rest)) = branch(line) else {
            continue;
        };
        let Some(path) = rest
            .split(|character: char| {
                !(character.is_ascii_alphanumeric() || character == '_' || character == ':')
            })
            .find(|token| token.contains("::"))
        else {
            continue;
        };
        if XTASK_COMMANDS.contains(&(command, path)) {
            continue;
        }
        let module = path
            .split("::")
            .next()
            .unwrap_or_default()
            .replace('_', "-");
        let entry = path.rsplit("::").next().unwrap_or_default();
        if !command.starts_with(&module) || entry != "run" {
            failures.push(format!("{name}:{}: `{command}` dispatches to `{path}`; name the command after its module `{module}` and call the module's `run`", index + 1));
        }
    }
    failures
}

/// `"<command>" => <rest>` 的命令名与箭头后的文本。
fn branch(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix('"')?;
    let (command, rest) = rest.split_once('"')?;
    let rest = rest.trim_start().strip_prefix("=>")?;
    let kebab = !command.is_empty()
        && command
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    kebab.then_some((command, rest))
}
