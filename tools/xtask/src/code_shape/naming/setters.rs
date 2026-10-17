//! 同一个配置项只有一种 setter 写法：同一个 impl 里不能既有返回 `Self` 的公开 `x(self, ..)` 又有 `with_x(self, ..)`。
//! 裸名与 `with_` 各自的适用范围见 `docs/NAMING.md` 第 3 节；同名 getter 不返回 `Self`，不算第二种写法。

use super::identifier;
use super::types::production;
use std::collections::BTreeMap;

const PUBLIC: &[&str] = &["pub fn ", "pub const fn "];
const PREFIX: &str = "with_";
/// 签名跨行时最多看这么多行找 `-> Self`。
const SIGNATURE_LINES: usize = 6;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut setters: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, line) in production(lines) {
        let trimmed = line.trim_start();
        if trimmed.starts_with("impl") && trimmed.trim_end().ends_with('{') {
            setters.clear();
            continue;
        }
        let Some(setter) = setter(lines, index, trimmed) else {
            continue;
        };
        let other = match setter.strip_prefix(PREFIX) {
            Some(bare) => bare.to_owned(),
            None => format!("{PREFIX}{setter}"),
        };
        if let Some(line) = setters.get(other.as_str()) {
            failures.push(format!("{name}:{}: `{setter}` and `{other}` (line {line}) set the same option; keep one setter, bare in fluent DSL and components, `with_` in plugins, services, options and query values", index + 1));
        }
        setters.insert(setter, index + 1);
    }
    failures
}

/// 公开的、以 `self` 或 `mut self` 为 receiver 并返回 `Self` 的方法名。
fn setter<'a>(lines: &[&str], index: usize, trimmed: &'a str) -> Option<&'a str> {
    let rest = PUBLIC
        .iter()
        .find_map(|prefix| trimmed.strip_prefix(prefix))?;
    let function = identifier(rest);
    let signature: String = lines[index..]
        .iter()
        .take(SIGNATURE_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let parameters = signature.split_once('(')?.1.trim_start();
    let consumes = parameters.starts_with("self") || parameters.starts_with("mut self");
    let header = signature.split('{').next().unwrap_or_default();
    (!function.is_empty() && consumes && header.contains("-> Self")).then_some(function)
}
