//! 提取根 `README.md`「快速开始」生成独立工程，验证零本地 `third_party/` 补丁下的 crates.io 安装路径。
//! 默认使用本机打包产出的 `.crate` 映射（不含 `sqlx-core` 等内部补丁）构建并启动请求 `/`；传入 `--crates-io` 时直接从线上 crates.io 解析。

mod needs;
#[cfg(test)]
mod tests;
mod verify;

pub(crate) use needs::{forbidden_crates_all_features, pulls_crate, pulls_patched_crate};
pub use verify::recorded;

use crate::{package, support};
use anyhow::{Context, Result, bail, ensure};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag, TagEnd};
use std::path::Path;

pub const USAGE: &str = "readme-consumer --out <dir> [--crates-io] [--edition <year>]";
const SECTION: &str = "快速开始";
const PATCH_TABLE: &str = "[patch.crates-io]";

struct Options {
    out: String,
    crates_io: bool,
    edition: Option<String>,
}

fn parse(args: &[String]) -> Result<Options> {
    let (mut out, mut crates_io, mut edition) = (None, false, None);
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let mut value = || {
            iter.next()
                .cloned()
                .with_context(|| format!("usage: cargo xtask {USAGE}"))
        };
        match flag.as_str() {
            "--out" => out = Some(value()?),
            "--crates-io" => crates_io = true,
            "--edition" => edition = Some(value()?),
            _ => bail!("usage: cargo xtask {USAGE}"),
        }
    }
    match out {
        Some(out) => Ok(Options {
            out,
            crates_io,
            edition,
        }),
        None => bail!("usage: cargo xtask {USAGE}"),
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    let Options {
        out,
        crates_io,
        edition,
    } = parse(&args)?;
    let out = Path::new(&out);
    generate(out, crates_io, edition.as_deref())?;
    verify::build_and_serve(out)
}

pub(crate) fn generate(out: &Path, crates_io: bool, edition: Option<&str>) -> Result<()> {
    let root = support::workspace_root();
    let root_manifest =
        std::fs::read_to_string(root.join("Cargo.toml")).context("reading root Cargo.toml")?;
    let expected_version = workspace_version(&root_manifest)?;
    let readme = std::fs::read_to_string(root.join("README.md")).context("reading README.md")?;
    let (manifest, main) = quick_start(&readme)?;
    validate_quick_start(&manifest, &expected_version)?;
    let parsed: toml::Table = manifest
        .parse()
        .context("the README quick start Cargo.toml does not parse")?;
    ensure!(
        !pulls_patched_crate(&needs::kxed_features(&parsed))?,
        "the README {SECTION} dependency tree holds a crate replaced by {PATCH_TABLE}; quick start must keep the minimal default tree"
    );
    let mut manifest = match edition {
        Some(year) => with_edition(&manifest, year)?,
        None => manifest,
    };
    manifest.push_str("\n[workspace]\n");
    std::fs::create_dir_all(out.join("src"))?;
    std::fs::write(out.join("Cargo.toml"), &manifest)?;
    std::fs::write(out.join("src/main.rs"), main)?;
    if crates_io {
        let _ = std::fs::remove_dir_all(out.join(".cargo"));
    } else {
        let patch = package::ensure_unpacked_patch_config(&root)?;
        std::fs::create_dir_all(out.join(".cargo"))?;
        std::fs::write(out.join(".cargo/config.toml"), patch)?;
    }
    println!(
        "wrote {} and {}",
        out.join("Cargo.toml").display(),
        out.join("src/main.rs").display()
    );
    Ok(())
}

pub(crate) fn workspace_version(root_manifest: &str) -> Result<String> {
    let table: toml::Table = root_manifest
        .parse()
        .context("root Cargo.toml is not valid TOML")?;
    table
        .get("workspace")
        .and_then(|ws| ws.get("package"))
        .and_then(|pkg| pkg.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .context("root Cargo.toml omits [workspace.package] version")
}

pub(crate) fn validate_quick_start(manifest: &str, expected_version: &str) -> Result<()> {
    ensure!(
        !manifest.contains(PATCH_TABLE),
        "the README {SECTION} Cargo.toml must not carry {PATCH_TABLE}"
    );
    let parsed: toml::Table = manifest
        .parse()
        .context("the README quick start Cargo.toml does not parse")?;
    let kxed = parsed
        .get("dependencies")
        .and_then(|deps| deps.get("kxed"))
        .context("the README quick start Cargo.toml has no `kxed` dependency")?;
    let version = match kxed {
        toml::Value::String(version) => Some(version.as_str()),
        toml::Value::Table(table) => {
            for forbidden in ["git", "rev", "branch", "path"] {
                ensure!(
                    !table.contains_key(forbidden),
                    "the README {SECTION} `kxed` dependency must not set `{forbidden}`"
                );
            }
            table.get("version").and_then(toml::Value::as_str)
        }
        _ => None,
    };
    ensure!(
        version == Some(expected_version),
        "the README {SECTION} `kxed` version {:?} must equal `{expected_version}`",
        version
    );
    Ok(())
}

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
        _ => bail!(
            "README section {SECTION} must hold a toml block for Cargo.toml and a rust block for src/main.rs"
        ),
    }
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
                fence = Some(info.split([' ', ',']).next().unwrap_or_default().to_owned());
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
