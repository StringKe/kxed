//! 按 README「快速开始」原样生成仓库外的应用工程：`Cargo.toml` 与 `src/main.rs` 取自该节的代码块，
//! 每个指向本仓库的 git 依赖与补丁固定到给定 commit。发布前用它在仓库外构建并运行，验证用户照抄 README 的路径。

use crate::support;
use anyhow::{bail, ensure, Context, Result};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::path::Path;
use std::process::Command;

pub const USAGE: &str =
    "readme-consumer --rev <commit> --out <dir> [--patch-guard] [--edition <year>]";
const SECTION: &str = "快速开始";
const PATCH_SECTION: &str = "依赖补丁";
const REPOSITORY: &str = "git = \"https://github.com/StringKe/kxed.git\"";
const PATCH_TABLE: &str = "[patch.crates-io]";
/// 补丁副本导出、上游没有的常量；漏抄补丁表时 kxed 引用它的地方编译失败。
pub(crate) const PATCH_MARKER: &str = "REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML";
/// 启用后会编译 sqlx-core 网络驱动、因而需要 README「依赖补丁」表的 facade feature；默认组合与 SQLite 不需要补丁。
pub(crate) const NETWORK_SQL_FEATURES: &[&str] = &[
    "task-postgres",
    "task-mysql",
    "seaorm-postgres",
    "seaorm-mysql",
    "auth-postgres",
    "auth-mysql",
    "session-postgres",
    "session-mysql",
];
/// `--patch-guard` 选这一项作代表：它只开 Task 的 PostgreSQL 存储，编译量最小。
const GUARD_FEATURE: &str = "task-postgres";

struct Options {
    rev: String,
    out: String,
    patch_guard: bool,
    edition: Option<String>,
}

fn parse(args: &[String]) -> Result<Options> {
    let (mut rev, mut out, mut patch_guard, mut edition) = (None, None, false, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let mut value = || {
            args.next()
                .cloned()
                .with_context(|| format!("usage: cargo xtask {USAGE}"))
        };
        match flag.as_str() {
            "--rev" => rev = Some(value()?),
            "--out" => out = Some(value()?),
            "--edition" => edition = Some(value()?),
            "--patch-guard" => patch_guard = true,
            _ => bail!("usage: cargo xtask {USAGE}"),
        }
    }
    match (rev, out) {
        (Some(rev), Some(out)) => Ok(Options {
            rev,
            out,
            patch_guard,
            edition,
        }),
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    let Options {
        rev,
        out,
        patch_guard,
        edition,
    } = parse(&args)?;
    let readme = std::fs::read_to_string(support::workspace_root().join("README.md"))
        .context("reading README.md")?;
    let (manifest, main) = quick_start(&readme)?;
    ensure!(!manifest.contains(PATCH_TABLE), "the README {SECTION} Cargo.toml must not carry {PATCH_TABLE}; the default features need no patch");
    let manifest = match &edition {
        Some(year) => with_edition(&manifest, year)?,
        None => manifest,
    };
    let rev = rev.as_str();
    let out = Path::new(&out);
    std::fs::create_dir_all(out.join("src"))?;
    std::fs::write(out.join("src/main.rs"), main)?;
    if !patch_guard {
        std::fs::write(out.join("Cargo.toml"), pin(&manifest, rev)?)?;
        println!(
            "wrote {} and {}",
            out.join("Cargo.toml").display(),
            out.join("src/main.rs").display()
        );
        return Ok(());
    }
    let guarded = with_feature(&manifest, GUARD_FEATURE)?;
    std::fs::write(out.join("Cargo.toml"), pin(&guarded, rev)?)?;
    check_rejected(out)?;
    let patched = format!("{}\n{}", guarded.trim_end(), patch_fence(&readme)?);
    std::fs::write(out.join("Cargo.toml"), pin(&patched, rev)?)?;
    check_accepted(out)
}

fn check_command(out: &Path) -> Command {
    let mut command = support::standalone_cargo(out, &out.join("target"));
    command.arg("check");
    command
}

fn cargo_check(out: &Path) -> Result<std::process::Output> {
    let mut command = check_command(out);
    println!("+ {}", support::command_display(&command));
    command.output().context("could not run cargo check")
}

/// 下游开了网络 SQL feature 却漏抄补丁表时 cargo 静默解析到上游原版；这里证明这种工程在编译期失败，并且报错指向补丁表。
fn check_rejected(out: &Path) -> Result<()> {
    let output = cargo_check(out)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    ensure!(!output.status.success(), "cargo check with {GUARD_FEATURE} succeeded without {PATCH_TABLE}; the patched sqlx-core no longer guards against the upstream release");
    ensure!(
        stderr.contains(PATCH_MARKER),
        "cargo check failed without naming {PATCH_MARKER}:\n{stderr}"
    );
    println!("PASS: a {GUARD_FEATURE} consumer without {PATCH_TABLE} fails to compile and names {PATCH_MARKER}");
    Ok(())
}

fn check_accepted(out: &Path) -> Result<()> {
    let output = cargo_check(out)?;
    ensure!(
        output.status.success(),
        "cargo check with {GUARD_FEATURE} and the README {PATCH_SECTION} table failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    println!("PASS: the same consumer compiles once the README {PATCH_SECTION} table is appended");
    Ok(())
}

/// 在 README 的单行 kxed 依赖上追加一个 feature；其他写法直接报错，避免静默测了别的组合。
pub(crate) fn with_feature(manifest: &str, feature: &str) -> Result<String> {
    let mut found = false;
    let lines: Vec<String> = manifest
        .lines()
        .map(|line| {
            let Some(body) = line
                .strip_prefix("kxed = {")
                .and_then(|rest| rest.trim_end().strip_suffix('}'))
            else {
                return line.to_owned();
            };
            found = true;
            match body.split_once("features = [") {
                Some((head, tail)) => format!("kxed = {{{head}features = [\"{feature}\", {tail}}}"),
                None => format!(
                    "kxed = {{{}, features = [\"{feature}\"] }}",
                    body.trim_end()
                ),
            }
        })
        .collect();
    ensure!(
        found,
        "the README {SECTION} Cargo.toml has no single-line `kxed = {{ ... }}` dependency"
    );
    Ok(lines.join("\n") + "\n")
}

/// README 写 `cargo new` 默认的 edition；换成别的 edition 时要求恰好一行 `edition = ".."`，避免静默测了未改动的工程。
pub(crate) fn with_edition(manifest: &str, year: &str) -> Result<String> {
    let mut replaced = 0;
    let lines: Vec<String> = manifest
        .lines()
        .map(|line| match line.trim_start().strip_prefix("edition =") {
            Some(_) => {
                replaced += 1;
                format!("edition = \"{year}\"")
            }
            None => line.to_owned(),
        })
        .collect();
    ensure!(
        replaced == 1,
        "the README {SECTION} Cargo.toml must hold exactly one `edition = ..` line, found {replaced}"
    );
    Ok(lines.join("\n") + "\n")
}

/// 该节第一个 `toml` 代码块是应用的 `Cargo.toml`，第一个 `rust` 代码块是 `src/main.rs`。
pub(crate) fn quick_start(readme: &str) -> Result<(String, String)> {
    let blocks = section_blocks(readme, SECTION);
    let first = |kind: &str| {
        blocks
            .iter()
            .find(|(info, _)| info == kind)
            .map(|(_, text)| text.clone())
    };
    match (first("toml"), first("rust")) {
        (Some(manifest), Some(main)) => Ok((manifest, main)),
        _ => bail!("README section {SECTION} must hold a toml block for Cargo.toml and a rust block for src/main.rs"),
    }
}

/// 「依赖补丁」节里含 `[patch.crates-io]` 的第一个 `toml` 代码块，开启网络 SQL feature 的应用照抄它。
pub(crate) fn patch_fence(readme: &str) -> Result<String> {
    section_blocks(readme, PATCH_SECTION)
        .into_iter()
        .find(|(info, text)| info == "toml" && text.contains(PATCH_TABLE))
        .map(|(_, text)| text)
        .with_context(|| {
            format!("README section {PATCH_SECTION} has no toml block with {PATCH_TABLE}")
        })
}

fn section_blocks(readme: &str, section: &str) -> Vec<(String, String)> {
    let (mut inside, mut heading, mut fence) = (false, None::<String>, None::<String>);
    let (mut blocks, mut text) = (Vec::new(), String::new());
    for event in Parser::new(readme) {
        match event {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H2,
                ..
            }) => heading = Some(String::new()),
            Event::End(TagEnd::Heading(HeadingLevel::H2)) => {
                inside = heading.take().is_some_and(|title| title.trim() == section)
            }
            Event::Text(value) | Event::Code(value) if heading.is_some() => {
                heading.as_mut().expect("inside a heading").push_str(&value)
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) if inside => {
                fence = Some(info.to_string());
                text.clear();
            }
            Event::Text(value) if fence.is_some() => text.push_str(&value),
            Event::End(TagEnd::CodeBlock) => {
                if let Some(info) = fence.take() {
                    blocks.push((info, text.clone()));
                }
            }
            _ => {}
        }
    }
    blocks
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
    use super::{
        check_command, parse, patch_fence, pin, quick_start, with_edition, with_feature,
        NETWORK_SQL_FEATURES,
    };
    use crate::support::env_of;

    #[test]
    fn the_consumer_checks_without_incremental_inside_its_own_directory() {
        let command = check_command(std::path::Path::new("/out"));
        assert_eq!(env_of(&command, "CARGO_INCREMENTAL"), Some("0".as_ref()));
        assert_eq!(
            env_of(&command, "CARGO_TARGET_DIR"),
            Some("/out/target".as_ref())
        );
    }

    const README: &str = "# kxed\n\n## 快速开始\n\n```toml\n[dependencies]\nkxed = { git = \"https://github.com/StringKe/kxed.git\" }\n```\n\n```rust\nfn main() {}\n```\n\n```bash\ncargo run\n```\n\n## 依赖补丁\n\n```toml\n[patch.crates-io]\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n```\n\n## 文档\n\n```toml\nignored = true\n```\n";

    #[test]
    fn the_quick_start_blocks_become_the_manifest_and_main_with_every_entry_pinned() {
        let (manifest, main) = quick_start(README).unwrap();
        assert_eq!(main, "fn main() {}\n");
        assert!(!manifest.contains("[patch.crates-io]"), "{manifest}");
        let pinned = pin(&manifest, "abc123").unwrap();
        assert_eq!(pinned.matches(", rev = \"abc123\"").count(), 1, "{pinned}");
        assert!(!pinned.contains("ignored"), "{pinned}");
    }

    #[test]
    fn the_patch_guard_adds_a_network_sql_feature_and_then_the_patch_section_table() {
        let (manifest, _) = quick_start(README).unwrap();
        let guarded = with_feature(&manifest, NETWORK_SQL_FEATURES[0]).unwrap();
        assert!(guarded.contains("kxed = { git = \"https://github.com/StringKe/kxed.git\", features = [\"task-postgres\"] }"), "{guarded}");
        let featured = "[dependencies]\nkxed = { git = \"x\", features = [\"auth\"] }\n";
        assert!(with_feature(featured, "task-postgres")
            .unwrap()
            .contains("features = [\"task-postgres\", \"auth\"] }"));
        assert!(with_feature("[dependencies]\nserde = \"1\"\n", "task-postgres").is_err());
        let fence = patch_fence(README).unwrap();
        assert_eq!(
            fence,
            "[patch.crates-io]\nsqlx-core = { git = \"https://github.com/StringKe/kxed.git\" }\n"
        );
        let pinned = pin(&format!("{}\n{fence}", guarded.trim_end()), "abc123").unwrap();
        assert_eq!(pinned.matches(", rev = \"abc123\"").count(), 2, "{pinned}");
        assert!(patch_fence("## 依赖补丁\n\n```toml\na = 1\n```\n").is_err());
    }

    #[test]
    fn the_edition_option_rewrites_the_single_edition_line_and_rejects_other_shapes() {
        let manifest = "[package]\nname = \"demo\"\nedition = \"2021\"\n\n[dependencies]\n";
        let rewritten = with_edition(manifest, "2024").unwrap();
        assert!(rewritten.contains("edition = \"2024\"\n"), "{rewritten}");
        assert!(!rewritten.contains("2021"), "{rewritten}");
        assert!(with_edition("[package]\nname = \"demo\"\n", "2024").is_err());
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let options = parse(&args(&["--rev", "abc", "--out", "o", "--edition", "2024"])).unwrap();
        assert_eq!(
            (options.rev.as_str(), options.edition.as_deref()),
            ("abc", Some("2024"))
        );
        assert!(!options.patch_guard);
        assert!(
            parse(&args(&["--rev", "abc", "--patch-guard", "--out", "o"]))
                .unwrap()
                .patch_guard
        );
        assert!(parse(&args(&["--rev", "abc"])).is_err());
        assert!(parse(&args(&["--rev", "abc", "--out", "o", "--unknown"])).is_err());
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
