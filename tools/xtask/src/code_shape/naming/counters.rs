//! 读一个计数器的公开 getter 与快照字段同形：取指标名去掉 `kxed_<域>_` 后的词并保留 `_total`（`docs/NAMING.md` 第 7 节）。
//! 只看固有的 `impl <X>Metrics` 块，块里返回 `u64` 的 `pub fn` 都读计数器；gauge 返回 `usize` 或 `bool`，trait impl 不看。

use super::identifier;
use super::types::production;

const TYPE_SUFFIX: &str = "Metrics";
const GETTER_SUFFIX: &str = "_total";
/// rustfmt 的缩进宽度，块内方法比 `impl` 行深这么多。
const BODY_INDENT: usize = 4;
/// 签名跨行时最多看这么多行。
const SIGNATURE_LINES: usize = 8;

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut block = None;
    for (index, line) in production(lines) {
        let Some(indent) = block else {
            if opens_metrics_impl(line) {
                block = Some(indentation(line));
            }
            continue;
        };
        if line.trim() == "}" && indentation(line) == indent {
            block = None;
            continue;
        }
        if indentation(line) != indent + BODY_INDENT {
            continue;
        }
        let Some(rest) = line.trim_start().strip_prefix("pub fn ") else {
            continue;
        };
        let function = identifier(rest);
        if function.ends_with(GETTER_SUFFIX) || !returns_u64(&lines[index..]) {
            continue;
        }
        failures.push(format!("{name}:{}: `{function}` reads a counter; name it after the metric without the `kxed_<domain>_` prefix and keep `_total`, like the snapshot fields (docs/NAMING.md section 7)", index + 1));
    }
    failures
}

/// `impl FooMetrics {` 或 `impl<T> FooMetrics<T> {` 这样的固有 impl；`impl Trait for FooMetrics` 不算。
fn opens_metrics_impl(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("impl") else {
        return false;
    };
    let rest = match rest.strip_prefix('<') {
        Some(generics) => match generics.find('>') {
            Some(end) => &generics[end + 1..],
            None => return false,
        },
        None => rest,
    };
    let Some(rest) = rest.strip_prefix(' ') else {
        return false;
    };
    trimmed.ends_with('{') && !rest.contains(" for ") && identifier(rest).ends_with(TYPE_SUFFIX)
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// 签名到 `{` 或 `;` 为止，去掉 `where` 子句后以 `-> u64` 结尾。
fn returns_u64(lines: &[&str]) -> bool {
    let signature = lines
        .iter()
        .take(SIGNATURE_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let end = signature.find(['{', ';']).unwrap_or(signature.len());
    let head = &signature[..end];
    let head = head.split(" where ").next().unwrap_or(head);
    head.trim_end().ends_with("-> u64")
}
