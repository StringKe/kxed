//! fly-tenant image：每个 revision 的检出都按 HEAD 工作区里的 `examples/fly-tenant/Dockerfile` 构建，早于这份 Dockerfile 的基线 revision 也能构建。
//! `NextLc` 是 HEAD 检出里把 `LC_VERSION` 加一后构建的 image，代表下一个只抬升 Livecell 转发版本、不抬升 `HELLO_VERSION` 的发布；现有 revision 里不存在这样一对。

use super::super::image::{in_checkout, labelled_as, short};
use crate::gate::deploy_template::mirror_args;
use crate::support;
use anyhow::{Context, Result};
use std::path::Path;
use std::process::Command;

const DOCKERFILE: &str = "examples/fly-tenant/Dockerfile";
const REPOSITORY: &str = "kxed-upgrade-mix-fly";
const LC_SOURCE: &str = "crates/plugins/src/livecell/forward/wire/mod.rs";
const LC_LINE: &str = "pub(crate) const LC_VERSION: u16 = ";
const OVERLAY: &str = "examples/fly-tenant/config/environments/production";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Plain,
    NextLc,
}

pub fn tag(revision: &str, variant: Variant) -> String {
    match variant {
        Variant::Plain => format!("{REPOSITORY}:{}", short(revision)),
        Variant::NextLc => format!("{REPOSITORY}:{}-next-lc", short(revision)),
    }
}

pub fn build_args(revision: &str, dockerfile: &Path, text: &str, tag: &str) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "build".to_owned(),
        "-f".to_owned(),
        dockerfile.to_string_lossy().into_owned(),
        "--build-arg".to_owned(),
        format!("KXED_REVISION={revision}"),
        "--build-arg".to_owned(),
        "KXED_VERSION=upgrade-mix".to_owned(),
    ];
    args.extend(mirror_args(
        text,
        support::registry::configured().as_deref(),
    ));
    args.extend(["-t".to_owned(), tag.to_owned(), ".".to_owned()]);
    args
}

/// image 已带同一 revision LABEL 时不重建。
pub fn build(revision: &str, variant: Variant) -> Result<()> {
    let tag = tag(revision, variant);
    if labelled_as(&tag, revision) {
        println!("{tag} already carries revision {revision}");
        return Ok(());
    }
    let dockerfile = support::workspace_root().join(DOCKERFILE);
    let text = std::fs::read_to_string(&dockerfile)?;
    in_checkout(revision, |source| {
        production_overlay(source)?;
        dockerignore_overlay(source)?;
        if variant == Variant::NextLc {
            bump_lc(&source.join(LC_SOURCE))?;
        }
        let mut build = Command::new("docker");
        build
            .current_dir(source)
            .args(build_args(revision, &dockerfile, &text, &tag));
        support::run(&mut build)
    })
}

/// image 以 `KXED_ENV=production` 启动；早于这份 overlay 的 revision 没有它，从 HEAD 工作区补进检出目录。
fn production_overlay(source: &Path) -> Result<()> {
    let target = source.join(OVERLAY);
    if target.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(&target)?;
    for entry in std::fs::read_dir(support::workspace_root().join(OVERLAY))? {
        let entry = entry?;
        std::fs::copy(entry.path(), target.join(entry.file_name()))?;
    }
    Ok(())
}

/// 示例用 `include_bytes!` 嵌入 `docs/brand/`；早于放行规则的 revision 的 `.dockerignore` 会把它挡在构建上下文外，所以上下文规则统一取 HEAD 工作区的。
fn dockerignore_overlay(source: &Path) -> Result<()> {
    let name = ".dockerignore";
    std::fs::copy(support::workspace_root().join(name), source.join(name))?;
    Ok(())
}

fn bump_lc(path: &Path) -> Result<()> {
    let source = std::fs::read_to_string(path)?;
    let bumped = next_lc(&source)?;
    std::fs::write(path, bumped)?;
    Ok(())
}

fn next_lc(source: &str) -> Result<String> {
    let line = source
        .lines()
        .find(|line| line.starts_with(LC_LINE))
        .with_context(|| format!("{LC_SOURCE} has no `{LC_LINE}N;` line"))?;
    let current: u16 = line[LC_LINE.len()..].trim_end_matches(';').parse()?;
    Ok(source.replacen(line, &format!("{LC_LINE}{};", current + 1), 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_build_context_of_an_old_checkout_admits_the_brand_files() {
        let checkout = tempfile::tempdir().unwrap();
        std::fs::write(checkout.path().join(".dockerignore"), "**\n!crates/**\n").unwrap();
        dockerignore_overlay(checkout.path()).unwrap();
        let rules = std::fs::read_to_string(checkout.path().join(".dockerignore")).unwrap();
        assert!(rules.lines().any(|line| line == "!docs/brand/**"));
    }

    #[test]
    fn the_next_lc_variant_bumps_only_the_version_line() {
        let source = "//! wire\npub(crate) const LC_VERSION: u16 = 6;\nconst OTHER: u16 = 6;\n";
        assert_eq!(
            next_lc(source).unwrap(),
            "//! wire\npub(crate) const LC_VERSION: u16 = 7;\nconst OTHER: u16 = 6;\n"
        );
        assert!(next_lc("const LC_VERSION: u16 = 6;").is_err());
        let revision = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            tag(revision, Variant::Plain),
            "kxed-upgrade-mix-fly:0123456789ab"
        );
        assert_eq!(
            tag(revision, Variant::NextLc),
            "kxed-upgrade-mix-fly:0123456789ab-next-lc"
        );
        let live = std::fs::read_to_string(support::workspace_root().join(LC_SOURCE)).unwrap();
        assert!(next_lc(&live).is_ok());
    }
}
