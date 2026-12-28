use super::css_source::segments;
use std::path::Path;

const SCOPE: &str = "crates/livecell/web/src/";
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
    if !name.ends_with(".css") || !name.starts_with(SCOPE) {
        return Vec::new();
    }
    segments(lines)
        .iter()
        .filter_map(|segment| {
            let problem = physical_problem(&segment.text)?;
            Some(format!("{name}:{}: {problem}", segment.line))
        })
        .collect()
}

/// 选择器里的 `:hover` 与值里的 `var(--x-left)` 不会被当成物理方向属性。
fn physical_problem(code: &str) -> Option<String> {
    let (property, value) = code.split_once(':')?;
    let property = property.trim().to_ascii_lowercase();
    if SIDE_PROPERTIES.contains(&property.as_str()) {
        let logical = property
            .replace("-left", "-inline-start")
            .replace("-right", "-inline-end");
        return Some(format!(
            "`{property}` is physical; write `{logical}` so right-to-left pages mirror it"
        ));
    }
    let value = value
        .trim()
        .trim_end_matches("!important")
        .trim()
        .to_ascii_lowercase();
    let (_, logical) = SIDE_VALUED.iter().find(|(name, _)| property == *name)?;
    matches!(value.as_str(), "left" | "right").then(|| {
        format!(
            "`{property}: {value}` is physical; write {logical} so right-to-left pages mirror it"
        )
    })
}
