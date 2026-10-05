//! 按 README「快速开始」原样生成仓库外的应用工程：`Cargo.toml` 与 `src/main.rs` 取自该节的代码块，
//! 每个指向本仓库的 git 依赖与补丁固定到给定 commit。发布前用它在仓库外构建并运行，验证用户照抄 README 的路径。

use crate::support;
use anyhow::{bail, Context, Result};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::path::Path;

pub const USAGE: &str = "readme-consumer --rev <commit> --out <dir>";
const SECTION: &str = "快速开始";
const REPOSITORY: &str = "git = \"https://github.com/StringKe/kxed.git\"";

pub fn run(args: Vec<String>) -> Result<()> {
    let (rev, out) = match &args[..] {
        [rev_flag, rev, out_flag, out] if rev_flag == "--rev" && out_flag == "--out" => (rev, out),
        _ => bail!("usage: cargo xtask {USAGE}"),
    };
    let readme = std::fs::read_to_string(support::workspace_root().join("README.md"))
        .context("reading README.md")?;
    let (manifest, main) = quick_start(&readme)?;
    let out = Path::new(out);
    std::fs::create_dir_all(out.join("src"))?;
    std::fs::write(out.join("Cargo.toml"), pin(&manifest, rev)?)?;
    std::fs::write(out.join("src/main.rs"), main)?;
    println!(
        "wrote {} and {}",
        out.join("Cargo.toml").display(),
        out.join("src/main.rs").display()
    );
    Ok(())
}

/// 该节第一个 `toml` 代码块是应用的 `Cargo.toml`，第一个 `rust` 代码块是 `src/main.rs`。
pub(crate) fn quick_start(readme: &str) -> Result<(String, String)> {
    let (mut inside, mut heading, mut fence) = (false, None::<String>, None::<String>);
    let (mut manifest, mut main, mut text) = (None, None, String::new());
    for event in Parser::new(readme) {
        match event {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H2,
                ..
            }) => heading = Some(String::new()),
            Event::End(TagEnd::Heading(HeadingLevel::H2)) => {
                inside = heading.take().is_some_and(|title| title.trim() == SECTION)
            }
            Event::Text(value) if heading.is_some() => {
                heading.as_mut().expect("inside a heading").push_str(&value)
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) if inside => {
                fence = Some(info.to_string());
                text.clear();
            }
            Event::Text(value) if fence.is_some() => text.push_str(&value),
            Event::End(TagEnd::CodeBlock) => match fence.take().as_deref() {
                Some("toml") if manifest.is_none() => manifest = Some(text.clone()),
                Some("rust") if main.is_none() => main = Some(text.clone()),
                _ => {}
            },
            _ => {}
        }
    }
    match (manifest, main) {
        (Some(manifest), Some(main)) => Ok((manifest, main)),
        _ => bail!("README section {SECTION} must hold a toml block for Cargo.toml and a rust block for src/main.rs"),
    }
}

/// README 不写 rev，用户首次解析时取默认分支；发布检查要验证的是给定 commit，所以每处仓库引用都补同一个 rev。
pub(crate) fn pin(manifest: &str, rev: &str) -> Result<String> {
    if !manifest.contains(REPOSITORY) {
        bail!("the README Cargo.toml has no {REPOSITORY} dependency");
    }
    if manifest.contains("rev =") {
        bail!(
            "the README Cargo.toml already pins a rev; the consumer check pins every entry itself"
        );
    }
    Ok(manifest.replace(REPOSITORY, &format!("{REPOSITORY}, rev = \"{rev}\"")))
}

#[cfg(test)]
mod tests {
    use super::{pin, quick_start};

    const README: &str = "# kxed\n\n## 快速开始\n\n```toml\n[dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\" }\n\n[patch.crates-io]\nfred = { git = \"https://github.com/StringKe/kxed.git\" }\n```\n\n```rust\nfn main() {}\n```\n\n```bash\ncargo run\n```\n\n## 文档\n\n```toml\nignored = true\n```\n";

    #[test]
    fn the_quick_start_blocks_become_the_manifest_and_main_with_every_entry_pinned() {
        let (manifest, main) = quick_start(README).unwrap();
        assert_eq!(main, "fn main() {}\n");
        let pinned = pin(&manifest, "abc123").unwrap();
        assert_eq!(pinned.matches(", rev = \"abc123\"").count(), 2, "{pinned}");
        assert!(!pinned.contains("ignored"), "{pinned}");
    }

    #[test]
    fn a_readme_without_the_blocks_or_the_repository_dependency_is_rejected() {
        assert!(quick_start("## 快速开始\n\n```toml\na = 1\n```\n").is_err());
        assert!(pin("[dependencies]\nserde = \"1\"\n", "abc").is_err());
        assert!(pin(
            "kxed = { git = \"https://github.com/StringKe/kxed.git\", rev = \"x\" }\n",
            "abc"
        )
        .is_err());
    }
}
