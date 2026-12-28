//! 类型检查管不到 CSS：用 Rust 生成的 `contract.ts` 核对 `menu.css` 里的菜单类名与尺寸档位。

use super::css_source::segments;

const CONTRACT: &str = "crates/livecell/web/src/components/menu/contract.ts";
const STYLE: &str = "crates/livecell/web/src/components/menu/menu.css";
const RUST: &str = "crates/livecell/src/sdui/menu/contract.rs";

pub fn failures(read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let (Some(contract), Some(style)) = (read(CONTRACT), read(STYLE)) else {
        return vec![format!(
            "{STYLE}:1: this stylesheet and {CONTRACT} must both exist; update css_contract.rs when they move"
        )];
    };
    let classes = values(&contract, "MENU_CLASS");
    let sizes = values(&contract, "MENU_SIZE");
    let lines: Vec<&str> = style.lines().collect();
    let mut failures = Vec::new();
    let mut unstyled = classes.clone();
    for segment in segments(&lines) {
        if segment.end != Some('{') {
            continue;
        }
        for class in menu_classes(&segment.text) {
            unstyled.retain(|name| *name != class);
            if !classes.contains(&class) {
                failures.push(format!(
                    "{STYLE}:{}: `.{class}` is not in {RUST}; fix the name or add it there",
                    segment.line
                ));
            }
        }
        let attributes = segment.text.split("[data-kxed-size=\"").skip(1);
        for size in attributes.filter_map(|rest| rest.split('"').next()) {
            if !sizes.contains(&size) {
                failures.push(format!(
                    "{STYLE}:{}: size `{size}` is not in {RUST}; fix the value or add it there",
                    segment.line
                ));
            }
        }
    }
    failures.extend(
        unstyled
            .iter()
            .map(|class| format!("{STYLE}:1: no rule uses `.{class}` from {RUST}")),
    );
    failures
}

/// 生成器一行写一项，`export const <name> = {` 与 `} as const` 各占一行。
fn values<'a>(contract: &'a str, name: &str) -> Vec<&'a str> {
    let head = format!("export const {name} = {{");
    contract
        .lines()
        .skip_while(|line| *line != head)
        .skip(1)
        .take_while(|line| *line != "} as const")
        .filter_map(|line| line.split('\'').nth(1))
        .collect()
}

fn menu_classes(selector: &str) -> impl Iterator<Item = &str> {
    selector
        .split('.')
        .skip(1)
        .map(|rest| {
            let end = rest.find(|character: char| {
                !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
            });
            &rest[..end.unwrap_or(rest.len())]
        })
        .filter(|class| *class == "kxed-menu" || class.starts_with("kxed-menu-"))
}
