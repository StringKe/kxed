//! 看文件名就能分出文档种类：独立文档写 `UPPER-KEBAB.md`，目录入口是 `README.md`，教程分篇由 `guide_pages` 核对；
//! 脚本写小写 kebab 加 `.sh`。

use super::Tracked;
use crate::code_shape::naming::exceptions::DOC_DIRECTORIES;

const ENTRIES: &[&str] = &["README.md", "CHANGELOG.md"];
const GUIDES: &[&str] = &["docs/guide/"];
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
