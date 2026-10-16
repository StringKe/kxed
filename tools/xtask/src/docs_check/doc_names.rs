//! 看文件名就能分出文档种类：独立文档写 `UPPER-KEBAB.md`，目录入口是 `README.md`，教程分篇由 `guide_pages` 核对；
//! 2026-10-13 起的验收记录写 `<YYYY-MM-DD>-<rev8>-<kind>.md`，能从文件名定位被验证的提交；脚本写小写 kebab 加 `.sh`。

use super::Tracked;
use crate::code_shape::naming::exceptions::DOC_DIRECTORIES;

const VERIFICATION: &str = "docs/verification/";
/// 更早的验收记录是历史文件，不改名。
const SINCE: &str = "2026-10-13";
const ENTRIES: &[&str] = &["README.md", "CHANGELOG.md"];
const GUIDES: &[&str] = &["docs/guide/", "docs/en/guide/"];
const COPIES: &str = "third_party/";

pub fn run(tracked: &Tracked) -> Vec<String> {
    let markdown: Vec<&str> = tracked.markdown().collect();
    let scripts: Vec<&str> = tracked
        .files()
        .filter(|path| path.ends_with(".sh") && !path.starts_with(COPIES))
        .collect();
    check(&markdown, &scripts)
}

pub fn check(markdown: &[&str], scripts: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for path in markdown {
        let file = path.rsplit('/').next().unwrap_or(path);
        if let Some(record) = path.strip_prefix(VERIFICATION) {
            if !record.contains('/') && file != "README.md" {
                failures.extend(record_name(path, file));
            }
            continue;
        }
        let free = ENTRIES.contains(&file)
            || GUIDES.iter().any(|guide| path.starts_with(guide))
            || DOC_DIRECTORIES.iter().any(|dir| path.starts_with(dir));
        let stem = file.strip_suffix(".md").unwrap_or(file);
        if !free && !is_upper_kebab(stem) {
            failures.push(format!(
                "{path}: standalone documents are named UPPER-KEBAB.md; rename it to {}.md",
                stem.to_ascii_uppercase().replace('_', "-")
            ));
        }
    }
    for path in scripts {
        let file = path.rsplit('/').next().unwrap_or(path);
        let stem = file.strip_suffix(".sh").unwrap_or(file);
        if !is_lower_kebab(stem) {
            failures.push(format!(
                "{path}: scripts are named in lowercase kebab-case, for example {}.sh",
                stem.to_ascii_lowercase().replace('_', "-")
            ));
        }
    }
    failures
}

fn record_name(path: &str, file: &str) -> Option<String> {
    let stem = file.strip_suffix(".md").unwrap_or(file);
    let date = stem.get(..10)?;
    let dated = date.bytes().enumerate().all(|(index, byte)| match index {
        4 | 7 => byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    if !dated || date < SINCE {
        return None;
    }
    let rest = stem.get(11..).unwrap_or_default();
    let (revision, kind) = rest.split_once('-').unwrap_or((rest, ""));
    let revision_ok = revision.len() == 8
        && revision
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    (!revision_ok || !is_lower_kebab(kind)).then(|| format!("{path}: verification records dated {SINCE} or later are named <YYYY-MM-DD>-<8-hex revision>-<kind>.md"))
}

fn is_upper_kebab(stem: &str) -> bool {
    kebab(stem, |byte| {
        byte.is_ascii_uppercase() || byte.is_ascii_digit()
    })
}

fn is_lower_kebab(stem: &str) -> bool {
    kebab(stem, |byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit()
    })
}

fn kebab(stem: &str, allowed: impl Fn(u8) -> bool) -> bool {
    !stem.is_empty()
        && stem
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(&allowed))
}
