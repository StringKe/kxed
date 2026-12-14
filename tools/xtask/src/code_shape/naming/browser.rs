//! Livecell 浏览器侧的 data 属性：browser runtime 扩展读写的状态与跨组件档位统一写 `data-kxed-*`，禁止省略前缀。
//! 规则与词表见 `docs/maintainers/NAMING.md` 第 10 节「浏览器侧名字」。

use super::is_test_path;

const ROOT: &str = "crates/livecell/";
const SUFFIXES: &[&str] = &[".css", ".rs", ".ts", ".mjs"];
/// 只以 `data-kxed-<词>` 出现的词。
const PREFIXED: &[&str] = &["active", "busy", "size", "theme"];

pub(super) fn failures(name: &str, lines: &[&str]) -> Vec<String> {
    if !name.starts_with(ROOT)
        || is_test_path(name)
        || !SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
    {
        return Vec::new();
    }
    let mut failures = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        for word in unprefixed(line) {
            failures.push(format!(
                "{name}:{}: data attribute `data-{word}` is written `data-kxed-{word}`",
                index + 1
            ));
        }
    }
    failures
}

/// 匹配行里的 `data-<词>` 与 Rust `.data("<词>"`（`<词>` 属于 [`PREFIXED`] 且两端不紧邻属性名字符）。
fn unprefixed(line: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for word in PREFIXED {
        let attribute = format!("data-{word}");
        let builder = format!(".data(\"{word}\"");
        let attributes = line.match_indices(&attribute).filter(|(at, _)| {
            let before = line[..*at].chars().next_back();
            let after = line[at + attribute.len()..].chars().next();
            let joined = |character: char| {
                character.is_ascii_alphanumeric() || character == '-' || character == '_'
            };
            !before.is_some_and(joined) && !after.is_some_and(joined)
        });
        let count = attributes.count() + line.matches(&builder).count();
        found.extend(std::iter::repeat_n(*word, count));
    }
    found
}
