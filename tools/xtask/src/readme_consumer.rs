//! 按 README「快速开始」原样生成仓库外的应用工程：`Cargo.toml` 与 `src/main.rs` 取自该节的代码块，
//! 每个指向本仓库的 git 依赖与补丁固定到给定 commit。发布前用它在仓库外构建并运行，验证用户照抄 README 的路径。

use crate::support;
use anyhow::{bail, ensure, Context, Result};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::path::Path;
use std::process::Command;

pub const USAGE: &str = "readme-consumer --rev <commit> --out <dir> [--without-patches]";
const SECTION: &str = "快速开始";
const REPOSITORY: &str = "git = \"https://github.com/StringKe/kxed.git\"";
const PATCH_TABLE: &str = "[patch.crates-io]";
/// 补丁副本导出、上游没有的常量；漏抄补丁表时 kxed 引用它的地方编译失败。
const PATCH_MARKER: &str = "REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML";

pub fn run(args: Vec<String>) -> Result<()> {
    let (rev, out, without_patches) = match &args[..] {
        [rev_flag, rev, out_flag, out] if rev_flag == "--rev" && out_flag == "--out" => {
            (rev, out, false)
        }
        [rev_flag, rev, out_flag, out, flag]
            if rev_flag == "--rev" && out_flag == "--out" && flag == "--without-patches" =>
        {
            (rev, out, true)
        }
        _ => bail!("usage: cargo xtask {USAGE}"),
    };
    let readme = std::fs::read_to_string(support::workspace_root().join("README.md"))
        .context("reading README.md")?;
    let (manifest, main) = quick_start(&readme)?;
    let manifest = if without_patches {
        without_patch_table(&manifest)?
    } else {
        manifest
    };
    let out = Path::new(out);
    std::fs::create_dir_all(out.join("src"))?;
    std::fs::write(out.join("Cargo.toml"), pin(&manifest, rev)?)?;
    std::fs::write(out.join("src/main.rs"), main)?;
    println!(
        "wrote {} and {}",
        out.join("Cargo.toml").display(),
        out.join("src/main.rs").display()
    );
    if without_patches {
        check_rejected(out)?;
    }
    Ok(())
}

/// 下游漏抄补丁表时 cargo 静默解析到上游原版；这里证明这种工程在编译期失败，并且报错指向补丁表。
fn check_rejected(out: &Path) -> Result<()> {
    let mut command = Command::new("cargo");
    command
        .current_dir(out)
        .env("CARGO_TARGET_DIR", out.join("target"))
        .arg("check");
    println!("+ {}", support::command_display(&command));
    let output = command.output().context("could not run cargo check")?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    ensure!(
        !output.status.success(),
        "cargo check succeeded without [patch.crates-io]; the patched crates no longer guard against the upstream releases"
    );
    ensure!(
        stderr.contains(PATCH_MARKER),
        "cargo check failed without naming {PATCH_MARKER}:\n{stderr}"
    );
    println!(
        "PASS: a consumer without [patch.crates-io] fails to compile and names {PATCH_MARKER}"
    );
    Ok(())
}

/// 删掉补丁表本身及其条目，其余内容原样保留；README 没有补丁表时这项检查没有意义，直接报错。
pub(crate) fn without_patch_table(manifest: &str) -> Result<String> {
    let mut kept = Vec::new();
    let mut inside = false;
    let mut found = false;
    for line in manifest.lines() {
        let header = line.trim_start().starts_with('[');
        if header {
            inside = line.trim() == PATCH_TABLE;
            found |= inside;
        }
        if !inside {
            kept.push(line);
        }
    }
    ensure!(found, "the README Cargo.toml has no {PATCH_TABLE} table");
    Ok(kept.join("\n").trim_end().to_owned() + "\n")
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
    use super::{pin, quick_start, without_patch_table};

    #[test]
    fn the_unpatched_consumer_keeps_everything_but_the_patch_table() {
        let (manifest, _) = quick_start(README).unwrap();
        let stripped = without_patch_table(&manifest).unwrap();
        assert!(!stripped.contains("[patch.crates-io]"), "{stripped}");
        assert!(!stripped.contains("fred ="), "{stripped}");
        assert!(
            stripped.starts_with("[dependencies]\nkxed = "),
            "{stripped}"
        );
        let pinned = pin(&stripped, "abc123").unwrap();
        assert_eq!(pinned.matches(", rev = \"abc123\"").count(), 1, "{pinned}");
        let error = without_patch_table("[dependencies]\nkxed = { git = \"x\" }\n").unwrap_err();
        assert!(error.to_string().contains("[patch.crates-io]"), "{error}");
        let trailing =
            "[patch.crates-io]\nfred = { git = \"x\" }\n\n[profile.release]\nlto = true\n";
        assert_eq!(
            without_patch_table(trailing).unwrap(),
            "[profile.release]\nlto = true\n"
        );
    }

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
