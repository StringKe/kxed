use super::request_context::strip_line_comment;
use std::path::Path;

const OWN_FILES: &[&str] = &[
    "tools/xtask/src/code_shape/loom_cfg.rs",
    "tools/xtask/src/code_shape/loom_cfg_tests.rs",
];

/// tokio 在 `cfg(loom)` 下关闭 `net` 导致依赖编译失败；仓内一律使用 `cfg(kxed_loom)`。
pub fn failures(path: &Path, lines: &[&str]) -> Vec<String> {
    if path.extension().and_then(|value| value.to_str()) != Some("rs") {
        return Vec::new();
    }
    let normalized = path.to_string_lossy().replace('\\', "/");
    if OWN_FILES.contains(&normalized.as_str())
        || (!normalized.starts_with("crates/") && !normalized.starts_with("tools/"))
    {
        return Vec::new();
    }
    lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let code = strip_line_comment(line);
            has_bare_cfg_loom(code).then(|| {
                format!(
                    "{}:{}: uses cfg(loom) instead of cfg(kxed_loom); tokio disables net under cfg(loom)",
                    path.display(),
                    index + 1
                )
            })
        })
        .collect()
}

fn has_bare_cfg_loom(code: &str) -> bool {
    let mut rest = code;
    while let Some(pos) = rest.find("cfg(").or_else(|| rest.find("cfg!(")) {
        let after = if rest[pos..].starts_with("cfg!(") {
            &rest[pos + "cfg!(".len()..]
        } else {
            &rest[pos + "cfg(".len()..]
        };
        let end = matching_paren(after).unwrap_or(after.len());
        if contains_word(&after[..end], "loom") {
            return true;
        }
        rest = &after[end..];
    }
    false
}

fn matching_paren(text: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + word.len()..].chars().next();
        let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
        before.is_none_or(|ch| !is_ident(ch)) && after.is_none_or(|ch| !is_ident(ch))
    })
}
