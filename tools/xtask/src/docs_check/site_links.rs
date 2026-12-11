//! GitHub 仓库是唯一的公开文档与示例入口，旧官网域名 `https://kxed.dev` 已退役。
//! 根 README 中不得再链接到 `https://kxed.dev`，请改用仓库相对路径或 `https://github.com/StringKe/kxed`。

use super::read;
use super::Tracked;
use anyhow::Result;
use std::path::Path;

const README: &str = "README.md";
const SITE: &str = "https://kxed.dev";

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    if !tracked.is_file(README) {
        return Ok(Vec::new());
    }
    Ok(check(&read(root, README)?))
}

fn check(readme: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, line) in readme.lines().enumerate() {
        for (start, _) in line.match_indices(SITE) {
            let rest = &line[start + SITE.len()..];
            let end = rest
                .find(|ch: char| {
                    matches!(ch, '"' | '\'' | ')' | ']' | '>' | '<' | '#' | '?')
                        || ch.is_whitespace()
                })
                .unwrap_or(rest.len());
            let path = rest[..end].trim_matches('/');
            let url = if path.is_empty() {
                SITE.to_owned()
            } else {
                format!("{SITE}/{path}")
            };
            failures.push(format!(
                "{README}:{}: {url} points to the retired kxed.dev site; link the repository file with a relative path or https://github.com/StringKe/kxed",
                index + 1
            ));
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn retired_site_links_are_rejected_and_repo_links_pass() {
        let ok = "[文档](docs/README.md) [示例](examples/README.md) [GitHub](https://github.com/StringKe/kxed)\n";
        assert_eq!(check(ok), Vec::<String>::new());
        let found = check("ok\n[官网](https://kxed.dev)\n[教程](https://kxed.dev/docs/guide)\n");
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(found[0].starts_with("README.md:2: https://kxed.dev "));
        assert!(found[1].starts_with("README.md:3: https://kxed.dev/docs/guide "));
    }
}
