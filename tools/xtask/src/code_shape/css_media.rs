use super::css_source::segments;
use std::path::Path;

const SCOPE: &str = "crates/livecell/web/src/";
/// 与 Mantine 默认断点 xs/sm/md/lg/xl 同值；`<` 与 `>=` 在同一档上互补，边界像素只落在一侧。
const BREAKPOINTS: &[&str] = &["36rem", "48rem", "62rem", "75rem", "88rem"];
/// livecell.css 的 31.25em 与 Mantine 全局样式里 `em(500px)` 的 `text-size-adjust` 规则同值，只服务横屏字号放大。
const EXEMPT: &str = "crates/livecell/web/src/foundation/livecell.css";

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let Some(name) = path.to_str() else {
        return Vec::new();
    };
    if !name.ends_with(".css") || !name.starts_with(SCOPE) || name == EXEMPT {
        return Vec::new();
    }
    let mut failures = Vec::new();
    for segment in segments(lines) {
        for problem in query_problems(&segment.text) {
            failures.push(format!("{name}:{}: {problem}", segment.line));
        }
    }
    failures
}

fn query_problems(text: &str) -> Vec<String> {
    let Some((rule, condition)) = ["@media", "@container"]
        .into_iter()
        .find_map(|rule| Some((rule, text.strip_prefix(rule)?)))
    else {
        return Vec::new();
    };
    let condition = size_condition(condition);
    let mut problems = Vec::new();
    // 第一个 `(` 之前是媒体类型或容器名，不是条件。
    for group in condition.split('(').skip(1) {
        let inner = group.split(')').next().unwrap_or(group).trim();
        if inner.contains("min-width") || inner.contains("max-width") {
            problems.push(format!(
                "{rule} uses `{inner}`; write `(width < 48rem)` or `(width >= 48rem)`"
            ));
        } else if let Some(rest) = inner.strip_prefix("width") {
            let mut parts = rest.split_whitespace();
            let (operator, value) = (parts.next(), parts.next());
            let valid = matches!(operator, Some("<" | ">="))
                && value.is_some_and(|value| BREAKPOINTS.contains(&value))
                && parts.next().is_none();
            if !valid {
                problems.push(format!(
                    "{rule} `({inner})` must be `(width < N)` or `(width >= N)` with N in {}",
                    BREAKPOINTS.join(", ")
                ));
            }
        }
    }
    problems
}

/// 去掉 `style(..)` 与 `scroll-state(..)`：括号里是样式值或滚动状态，不是宽度断点。
fn size_condition(condition: &str) -> String {
    let mut kept = String::new();
    let mut skipped = 0_usize;
    for character in condition.chars() {
        if skipped > 0 {
            match character {
                '(' => skipped += 1,
                ')' => skipped -= 1,
                _ => {}
            }
        } else if character == '(' && (kept.ends_with("style") || kept.ends_with("scroll-state")) {
            skipped = 1;
        } else {
            kept.push(character);
        }
    }
    kept
}
