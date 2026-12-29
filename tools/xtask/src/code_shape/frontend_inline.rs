use crate::rust_lines::RustLines;
use std::path::Path;

pub(super) const SCOPES: &[&str] = &[
    "crates/livecell/src/",
    "crates/plugins/src/livecell/",
    "crates/plugins/src/settings/fly/",
];
/// 指令入口本身，以及只喂给检查器与模糊测试的反例。
pub(super) const EXEMPT: &[&str] = &[
    "crates/livecell/src/sdui/directive.rs",
    "crates/livecell/src/sdui/csp_subset.rs",
    "crates/plugins/src/livecell/fuzz_entry.rs",
];
/// 立检查时已有的写法，每行是「路径、制表符、源码行」，一处一行，只减不增。
pub(super) const BASELINE: &str = include_str!("frontend_inline.baseline");
/// 前两个参数是（名字, 值）的属性写入。
const CALLS: &[&str] = &[
    ".attr(",
    ".attr_static(",
    ".attr_cow(",
    ".push_attr(",
    ".alpine(",
    ".extra_attribute(",
    ".extra_input_attribute(",
];
const STYLE_CALL: &str = ".base_style(";
const DATA_SCRIPTS: &[&str] = &["application/json", "application/ld+json", "src="];

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let Some(name) = path.to_str() else {
        return Vec::new();
    };
    if !in_scope(name) {
        return Vec::new();
    }
    let mut allowed: Vec<&str> = BASELINE
        .lines()
        .filter_map(|entry| entry.split_once('\t'))
        .filter(|(file, _)| *file == name)
        .map(|(_, snippet)| snippet)
        .collect();
    let text = production(lines);
    let mut failures = Vec::new();
    for (name_at, value_at) in findings(&text) {
        let snippet = snippet(&text, name_at, value_at);
        if let Some(at) = allowed.iter().position(|entry| *entry == snippet) {
            allowed.swap_remove(at);
            continue;
        }
        let line = text[..name_at].matches('\n').count() + 1;
        failures.push(format!(
            "{name}:{line}: `{snippet}` writes inline front-end code; use `Directive::directive` with a component method call for Alpine directives, classes or `--kxed-*` custom properties for styles, and `script!(file:)` for scripts"
        ));
    }
    failures.extend(allowed.iter().map(|entry| {
        format!("{name}:1: nothing matches the baseline entry `{entry}`; remove it from frontend_inline.baseline")
    }));
    failures
}

fn in_scope(name: &str) -> bool {
    name.ends_with(".rs")
        && SCOPES.iter().any(|scope| name.starts_with(scope))
        && !EXEMPT.contains(&name)
        && !name.contains("/tests/")
        && !name.ends_with("/tests.rs")
        && !name.ends_with("_tests.rs")
}

/// 测试代码与整行注释换成空行，行号不变。
fn production(lines: &[&str]) -> String {
    let mut state = RustLines::default();
    let kept: Vec<&str> = lines
        .iter()
        .map(|line| {
            let (_, _, testing) = state.split(line);
            if testing || line.trim_start().starts_with("//") {
                ""
            } else {
                line
            }
        })
        .collect();
    kept.join("\n")
}

/// 违规处的（名字位置, 值位置），按出现顺序。
fn findings(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    calls(text, &mut found);
    attributes(text, &mut found);
    for (at, _) in text.match_indices("<script") {
        let line = text[at..].lines().next().unwrap_or_default();
        if !DATA_SCRIPTS.iter().any(|kind| line.contains(kind)) {
            found.push((at, at));
        }
    }
    found.sort_unstable();
    found
}

/// `.attr("名字", 值)` 这类调用，参数可以换行。
fn calls(text: &str, found: &mut Vec<(usize, usize)>) {
    for call in CALLS {
        for (at, _) in text.match_indices(call) {
            let rest = text[at + call.len()..].trim_start();
            let Some((name, after)) = rest.strip_prefix('"').and_then(|r| r.split_once('"')) else {
                continue;
            };
            let Some(value) = after.trim_start().strip_prefix(',') else {
                continue;
            };
            let value = value.trim_start();
            if is_handler(name) || rejects(name, value) {
                found.push((text.len() - rest.len(), text.len() - value.len()));
            }
        }
    }
    for (at, _) in text.match_indices(STYLE_CALL) {
        let value = text[at + STYLE_CALL.len()..].trim_start();
        if rejects("style", value) {
            found.push((at, text.len() - value.len()));
        }
    }
}

/// `view!` 与字符串里手写的 `名字=值`，`=` 两侧没有空格。
fn attributes(text: &str, found: &mut Vec<(usize, usize)>) {
    let bytes = text.as_bytes();
    for (at, _) in text.match_indices('=') {
        if matches!(bytes.get(at + 1), None | Some(b' ' | b'=' | b'\n')) {
            continue;
        }
        let head = &text[..at];
        let head = head.strip_suffix('"').unwrap_or(head);
        let start = head
            .bytes()
            .rposition(|byte| !(byte.is_ascii_alphanumeric() || b"_-:.@".contains(&byte)))
            .map_or(0, |before| before + 1);
        if rejects(&head[start..], &text[at + 1..]) {
            found.push((start, at + 1));
        }
    }
}

/// `value` 从值的第一个字符开始，后面带着余下的源码。
fn rejects(name: &str, value: &str) -> bool {
    if name == "style" {
        let value = value
            .strip_prefix("format!(")
            .map_or(value, str::trim_start);
        return literal(value).is_none_or(|css| !custom_properties_only(css));
    }
    // 这些指令的值是引用名、类名或字段名，不是可执行的表达式。
    let inert = ["x-ref", "x-cloak", "x-transition", "x-model"];
    if inert.iter().any(|prefix| name.starts_with(prefix)) {
        return false;
    }
    if name.starts_with("x-") || name.starts_with([':', '@']) {
        return literal(value).is_none_or(|expression| {
            // 对象字面量是写在 Rust 里的状态，里面没有赋值号。
            let expression = expression.trim();
            assigns(expression)
                || name == "x-data" && expression.starts_with('{') && expression != "{}"
        });
    }
    is_handler(name) && literal(value).is_some()
}

fn is_handler(name: &str) -> bool {
    name.strip_prefix("on").is_some_and(|event| {
        !event.is_empty() && event.bytes().all(|byte| byte.is_ascii_lowercase())
    })
}

/// 开头是字符串字面量（或字符串里转义过的 `\"`）时返回它的内容。
fn literal(value: &str) -> Option<&str> {
    let quote = ["\\\"", "\""]
        .into_iter()
        .find(|quote| value.starts_with(quote))?;
    let body = &value[quote.len()..];
    let bytes = body.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(quote.as_bytes()) {
            return Some(&body[..at]);
        }
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    Some(body)
}

/// 与 `sdui/directive.rs` 的同名判断一致。
fn assigns(expression: &str) -> bool {
    let mut code = String::new();
    let mut quote = None;
    let mut escaped = false;
    for character in expression.chars() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if character == '\\' => escaped = true,
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if matches!(character, '\'' | '"') => quote = Some(character),
            None => code.push(character),
        }
    }
    let bytes = code.as_bytes();
    ["++", "--", "$set(", "$theme.set("]
        .iter()
        .any(|token| code.contains(token))
        || bytes.iter().enumerate().any(|(at, byte)| {
            *byte == b'='
                && !matches!(bytes.get(at + 1), Some(b'=' | b'>'))
                && !(at > 0 && matches!(bytes[at - 1], b'=' | b'!' | b'<' | b'>'))
        })
}

fn custom_properties_only(css: &str) -> bool {
    css.split(';')
        .map(str::trim)
        .all(|declaration| declaration.is_empty() || declaration.starts_with("--"))
}

/// 名字所在的行；值换到了别的行时接上值的那一行。
fn snippet(text: &str, name_at: usize, value_at: usize) -> String {
    let line = |at: usize| {
        let start = text[..at].rfind('\n').map_or(0, |end| end + 1);
        let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
        text[start..end].trim()
    };
    let (name, value) = (line(name_at), line(value_at));
    if name == value {
        name.to_owned()
    } else {
        format!("{name} {value}")
    }
}
