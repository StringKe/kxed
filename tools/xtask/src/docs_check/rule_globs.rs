//! 校验 `.claude/rules/*.md` frontmatter 的 `paths:` glob 至少命中一个现有文件，防止目录重构后规则静默失效。

use super::{read, Tracked};
use anyhow::Result;
use std::path::Path;

const RULES_DIR: &str = ".claude/rules/";

pub fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut failures = Vec::new();
    let files: Vec<&str> = tracked.files().collect();
    for path in &files {
        if !path.starts_with(RULES_DIR) || !path.ends_with(".md") {
            continue;
        }
        let source = read(root, path)?;
        failures.extend(check_rule(path, &source, &files));
    }
    Ok(failures)
}

pub fn check_rule(path: &str, source: &str, tracked_files: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for (line, pattern) in extract_path_globs(source) {
        if !tracked_files
            .iter()
            .any(|candidate| glob_matches(&pattern, candidate))
        {
            failures.push(format!(
                "{path}:{line}: frontmatter glob `{pattern}` matches no tracked file; update or remove the stale rule path"
            ));
        }
    }
    failures
}

fn extract_path_globs(source: &str) -> Vec<(usize, String)> {
    let mut lines = source.lines().enumerate();
    let Some((_, first)) = lines.next() else {
        return Vec::new();
    };
    if first.trim() != "---" {
        return Vec::new();
    }
    let mut in_paths = false;
    let mut globs = Vec::new();
    for (index, raw) in lines {
        let trimmed = raw.trim();
        if trimmed == "---" {
            break;
        }
        if trimmed == "paths:" {
            in_paths = true;
            continue;
        }
        if !in_paths {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- ") {
            let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
            if !unquoted.is_empty() {
                globs.push((index + 1, unquoted.to_owned()));
            }
        } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
            in_paths = false;
        }
    }
    globs
}

fn glob_matches(pattern: &str, candidate: &str) -> bool {
    let pat_parts: Vec<&str> = pattern.split('/').collect();
    let cand_parts: Vec<&str> = candidate.split('/').collect();
    match_segments(&pat_parts, &cand_parts)
}

fn match_segments(pattern: &[&str], candidate: &[&str]) -> bool {
    match (pattern.first(), candidate.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            match_segments(&pattern[1..], candidate)
                || (!candidate.is_empty() && match_segments(pattern, &candidate[1..]))
        }
        (Some(pat), Some(cand)) => {
            wildcard_matches(pat, cand) && match_segments(&pattern[1..], &candidate[1..])
        }
        _ => false,
    }
}

fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut pi, mut ti) = (0, 0);
    let (mut star_p, mut star_t) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::check_rule;

    #[test]
    fn rejects_stale_frontmatter_glob_and_accepts_live_glob() {
        let tracked = [
            "crates/livecell/src/lib.rs",
            "crates/kxed/tests/integration/livecell_publish.rs",
            "Cargo.toml",
        ];
        let stale = "---\npaths:\n  - \"plugins/livecell/**\"\n---\nbody\n";
        let failures = check_rule(".claude/rules/livecell-boundary.md", stale, &tracked);
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].contains("plugins/livecell/**"), "{failures:?}");

        let valid = "---\npaths:\n  - \"crates/livecell/**\"\n  - \"**/Cargo.toml\"\n  - \"crates/kxed/tests/integration/livecell*\"\n---\nbody\n";
        assert!(check_rule(".claude/rules/livecell-boundary.md", valid, &tracked).is_empty());
    }
}
