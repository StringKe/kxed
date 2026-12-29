use super::css_source::{Segment, segments};
use std::path::Path;

const SCOPES: &[&str] = &[
    "crates/livecell/web/src/",
    "crates/plugins/src/settings/fly/",
];
/// 组件样式按需加载，先到的文件决定层的先后，所以每个文件都以这一句开头。
const ORDER: &str = "@layer foundation, components, patterns, shell;";
const LAYERS: &[&str] = &["foundation", "components", "patterns", "shell"];
/// 允许留在层外的规则：文件，以及选择器或 at 规则里含有的片段。不进层的普通声明压过全部层，漏进层的规则会盖住别的组件。
/// Jodit 与 Ace 自己的样式不在层里，覆盖它们的规则进层就失效；`[x-cloak]` 的 `!important` 进底层会压过高层的 `!important`；`@property` 是全局登记，不参与层叠。
pub(super) const UNLAYERED: &[(&str, &str)] = &[
    ("crates/livecell/web/src/foundation/tokens.css", "@property"),
    (
        "crates/livecell/web/src/foundation/livecell.css",
        "[x-cloak]",
    ),
    (
        "crates/livecell/web/src/components/layout/layout.css",
        "@property",
    ),
    (
        "crates/livecell/web/src/components/table/tables.css",
        "@property",
    ),
    (
        "crates/livecell/web/src/components/rich-text/richtext.css",
        "jodit",
    ),
    (
        "crates/livecell/web/src/components/rich-text/richtext-theme.css",
        "jodit",
    ),
];

pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    let Some(name) = path.to_str() else {
        return Vec::new();
    };
    if !name.ends_with(".css") || !SCOPES.iter().any(|scope| name.starts_with(scope)) {
        return Vec::new();
    }
    let mut failures = Vec::new();
    if lines.first() != Some(&ORDER) {
        failures.push(format!("{name}:1: first line must be `{ORDER}`"));
    }
    let mut unused: Vec<&str> = UNLAYERED
        .iter()
        .filter(|(file, _)| *file == name)
        .map(|(_, marker)| *marker)
        .collect();
    let allowed = unused.clone();
    let mut depth = 0_usize;
    for segment in segments(lines) {
        if depth == 0 && !segment.text.is_empty() && !is_layer(&segment) {
            if allowed.iter().any(|marker| segment.text.contains(marker)) {
                unused.retain(|marker| !segment.text.contains(marker));
            } else {
                failures.push(format!(
                    "{name}:{}: `{}` is outside the four cascade layers; wrap it in `@layer <name> {{ .. }}`",
                    segment.line, segment.text
                ));
            }
        }
        match segment.end {
            Some('{') => depth += 1,
            Some('}') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    failures.extend(unused.iter().map(|marker| {
        format!("{name}:1: no rule outside the layers matches the `{marker}` exemption; remove it from UNLAYERED in css_layers.rs")
    }));
    failures
}

/// 层顺序声明，或四层之一的外壳；写错的层名会另建一层并排在最后，按层外规则报错。
fn is_layer(segment: &Segment) -> bool {
    match segment.end {
        Some(';') => ORDER.strip_suffix(';') == Some(segment.text.as_str()),
        Some('{') => segment
            .text
            .strip_prefix("@layer ")
            .is_some_and(|name| LAYERS.contains(&name.trim())),
        _ => false,
    }
}
