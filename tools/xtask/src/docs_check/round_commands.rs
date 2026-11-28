//! 真实库轮次的命令只在 `services/commands.rs` 维护；CONTRIBUTING、规则源与 crate 文档里手工运行用的副本由本规则逐字核对。

use super::markdown::outline;

/// `pairs` 是（标志串，完整片段）；行内代码或代码块的一行含标志串时必须包含完整片段。
pub fn check(document: &str, source: &str, pairs: &[(&str, String)]) -> Vec<String> {
    let outline = outline(source);
    let fenced = outline.fences.iter().flat_map(|fence| {
        let lines = fence.body.lines().enumerate();
        lines.map(move |(index, line)| (fence.line + 1 + index, line.to_owned()))
    });
    let mut failures = Vec::new();
    for (line, code) in outline.inline_code.iter().cloned().chain(fenced) {
        let code = code.replace("\\|", "|");
        for (marker, canonical) in pairs {
            if code.contains(marker) && !code.contains(canonical.as_str()) {
                failures.push(format!("{document}:{line}: a copy of a services round command differs from tools/xtask/src/services/commands.rs; it must contain `{canonical}`"));
            }
        }
    }
    failures
}
