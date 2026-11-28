//! 根 README 在官网渲染成 `/docs` 首页，文档入口写仓库相对路径，站点据路由表改写成已发布的页面。
//! 手写的 `https://kxed.dev/...` 深链接只有固定入口可用，其余路径随站点路由变动，写错就是死链。

use super::read;
use super::Tracked;
use anyhow::Result;
use std::path::Path;

const README: &str = "README.md";
const SITE: &str = "https://kxed.dev";
/// 站点首页、文档首页与示例页，路由不依赖 `examples/site/config/nav.toml` 的目录。
const ENTRIES: [&str; 3] = ["", "docs", "examples"];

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
            if !ENTRIES.contains(&path) {
                failures.push(format!(
                    "{README}:{}: {SITE}/{path} is not a fixed site entry; link the repository file with a relative path so the site rewrites it to the published page",
                    index + 1
                ));
            }
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn fixed_entries_are_allowed_and_deep_links_are_not() {
        let ok = "<a href=\"https://kxed.dev\">官网</a> [文档](https://kxed.dev/docs) [示例](https://kxed.dev/examples/)\n";
        assert_eq!(check(ok), Vec::<String>::new());
        let found = check("ok\n[教程](https://kxed.dev/docs/guide)\n");
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].starts_with("README.md:2: https://kxed.dev/docs/guide "));
        assert_eq!(
            check("<a href=\"https://kxed.dev/docs/guide\">x</a>").len(),
            1
        );
    }
}
