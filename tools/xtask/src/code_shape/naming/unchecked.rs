//! 不做校验、把调用方给的值当作可信的构造器以 `_unchecked` 结尾，同 std 的 `from_utf8_unchecked`：名字里带 `trusted`、
//! 没有 receiver、直接返回 `Self` 的公开函数就是这种构造器；返回 `Result` 的 `TenantId::trusted` 先做格式校验，不在此列。

use super::identifier;
use super::types::production;

const DECLARATION: &str = "pub fn ";
const TRUST_WORD: &str = "trusted";
const SUFFIX: &str = "_unchecked";
/// 签名跨行时最多看这么多行。
const SIGNATURE_LINES: usize = 6;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in production(lines) {
        let Some(rest) = line.trim_start().strip_prefix(DECLARATION) else {
            continue;
        };
        let function = identifier(rest);
        if !function.contains(TRUST_WORD) || function.ends_with(SUFFIX) {
            continue;
        }
        let signature: String = lines[index..]
            .iter()
            .take(SIGNATURE_LINES)
            .copied()
            .collect();
        if returns_bare_self(&signature) && !takes_receiver(&signature) {
            failures.push(format!("{name}:{}: `{function}` returns `Self` from a caller-supplied value without validating it; a constructor that skips validation ends with `{SUFFIX}`, like `FlyActor::trusted_unchecked` (docs/maintainers/NAMING.md section 3)", index + 1));
        }
    }
    failures
}

/// `->` 之后、`{`、`;` 或 `where` 之前恰好是 `Self`。
fn returns_bare_self(signature: &str) -> bool {
    let header = signature.split(['{', ';']).next().unwrap_or_default();
    let Some((_, output)) = header.rsplit_once("->") else {
        return false;
    };
    output.split(" where").next().unwrap_or_default().trim() == "Self"
}

fn takes_receiver(signature: &str) -> bool {
    let Some((_, after)) = signature.split_once('(') else {
        return false;
    };
    let first = after.split([',', ')']).next().unwrap_or_default().trim();
    first
        .trim_start_matches('&')
        .trim_start_matches("mut ")
        .trim_start_matches('\'')
        .ends_with("self")
}
