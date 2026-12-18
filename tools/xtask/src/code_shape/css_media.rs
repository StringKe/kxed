use super::css_tokens::strip_comments;
use std::path::Path;

const SCOPE: &str = "crates/livecell/assets/";
const VENDOR: &str = "/assets/vendor/";
/// 与 Mantine 默认断点 xs/sm/md/lg/xl 同值；`<` 与 `>=` 在同一档上互补，边界像素只落在一侧。
const BREAKPOINTS: &[&str] = &["36rem", "48rem", "62rem", "75rem", "88rem"];
/// livecell.css 的 31.25em 与 Mantine 全局样式里 `em(500px)` 的 `text-size-adjust` 规则同值，只服务横屏字号放大。
const EXEMPT: &str = "crates/livecell/assets/livecell.css";

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let Some(name) = path.to_str() else {
        return Vec::new();
    };
    if !name.ends_with(".css")
        || !name.starts_with(SCOPE)
        || name.contains(VENDOR)
        || name == EXEMPT
    {
        return Vec::new();
    }
    let mut failures = Vec::new();
    let mut in_comment = false;
    for (index, line) in lines.iter().enumerate() {
        let code = strip_comments(line, &mut in_comment);
        for problem in media_problems(&code) {
            failures.push(format!("{name}:{}: {problem}", index + 1));
        }
    }
    failures
}

fn media_problems(code: &str) -> Vec<String> {
    let Some((_, rest)) = code.split_once("@media") else {
        return Vec::new();
    };
    let condition = rest.split('{').next().unwrap_or(rest);
    let mut problems = Vec::new();
    for group in condition.split('(').skip(1) {
        let inner = group.split(')').next().unwrap_or(group).trim();
        if inner.contains("min-width") || inner.contains("max-width") {
            problems.push(format!(
                "@media uses `{inner}`; write `(width < 48rem)` or `(width >= 48rem)`"
            ));
        } else if inner.starts_with("width") {
            let mut parts = inner["width".len()..].split_whitespace();
            let (operator, value) = (parts.next(), parts.next());
            let valid = matches!(operator, Some("<" | ">="))
                && value.is_some_and(|value| BREAKPOINTS.contains(&value))
                && parts.next().is_none();
            if !valid {
                problems.push(format!(
                    "@media `({inner})` must be `(width < N)` or `(width >= N)` with N in {}",
                    BREAKPOINTS.join(", ")
                ));
            }
        }
    }
    problems
}
