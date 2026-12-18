use super::css_tokens::strip_comments;
use std::path::Path;

const SCOPE: &str = "crates/livecell/assets/";
const VENDOR: &str = "/assets/vendor/";
/// 物理左右的外边距与内边距在从右到左的页面里贴错边，改写成 `margin-inline-*`、`padding-inline-*`。
const SIDE_PROPERTIES: &[&str] = &[
    "margin-left",
    "margin-right",
    "padding-left",
    "padding-right",
];
/// 取值是 `left` 或 `right` 才物理固定；`text-align: start|end|center` 与 `float: none` 不受限。
const SIDE_VALUED: &[(&str, &str)] = &[
    ("text-align", "start or end"),
    ("float", "inline-start or inline-end"),
    ("clear", "inline-start or inline-end"),
];

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let Some(name) = path.to_str() else {
        return Vec::new();
    };
    if !name.ends_with(".css") || !name.starts_with(SCOPE) || name.contains(VENDOR) {
        return Vec::new();
    }
    let mut failures = Vec::new();
    let mut in_comment = false;
    for (index, line) in lines.iter().enumerate() {
        let code = strip_comments(line, &mut in_comment);
        for problem in physical_problems(&code) {
            failures.push(format!("{name}:{}: {problem}", index + 1));
        }
    }
    failures
}

/// 声明按 `{`、`}`、`;` 切开，选择器里的 `:hover` 与值里的 `var(--x-left)` 不会被当成物理方向属性。
fn physical_problems(code: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for declaration in code.split(['{', '}', ';']) {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value
            .trim()
            .trim_end_matches("!important")
            .trim()
            .to_ascii_lowercase();
        if SIDE_PROPERTIES.contains(&property.as_str()) {
            let logical = property
                .replace("-left", "-inline-start")
                .replace("-right", "-inline-end");
            problems.push(format!(
                "`{property}` is physical; write `{logical}` so right-to-left pages mirror it"
            ));
        }
        for (name, logical) in SIDE_VALUED {
            if property == *name && matches!(value.as_str(), "left" | "right") {
                problems.push(format!(
                    "`{property}: {value}` is physical; write {logical} so right-to-left pages mirror it"
                ));
            }
        }
    }
    problems
}
