//! 每个 revision 一个 full-backend image：在临时 git worktree 里检出该提交，照它自己的 `examples/full-backend/Dockerfile` 构建。
//! 编译产物在 BuildKit 的 cache mount 里，两个 revision 共用，不另建 `CARGO_TARGET_DIR`。

use super::verdict::{parse_const, Versions};
use crate::gate::deploy_template::mirror_args;
use crate::support;
use anyhow::{Context, Result};
use std::path::Path;
use std::process::{Command, Stdio};

const DOCKERFILE: &str = "examples/full-backend/Dockerfile";
const REVISION_LABEL: &str = "org.opencontainers.image.revision";
/// 当前 12-crate 路径优先，回退兼容合并前的历史基线 revision。
const HELLO_SOURCES: [&str; 2] = [
    "crates/runtime/src/fabric/session/mod.rs",
    "crates/fabric/src/session/mod.rs",
];
/// 当前 12-crate 路径优先，回退兼容合并前与更早单文件形态的历史基线 revision。
const ENVELOPE_SOURCES: [&str; 3] = [
    "crates/runtime/src/task/durable/envelope/mod.rs",
    "capabilities/task/src/durable/envelope/mod.rs",
    "capabilities/task/src/durable/envelope.rs",
];
const REPOSITORY: &str = "kxed-upgrade-mix";

fn git() -> Command {
    let mut command = Command::new("git");
    command.current_dir(support::workspace_root());
    command
}

/// 完整提交哈希；image tag 与 LABEL 都按它核对，分支名移动后不会拿错 image。
pub fn resolve(revision: &str) -> Result<String> {
    let commit = format!("{revision}^{{commit}}");
    let output = support::output(git().args(["rev-parse", "--verify", &commit]))?;
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

pub fn tag(revision: &str) -> String {
    format!("{REPOSITORY}:{}", short(revision))
}

pub fn short(revision: &str) -> &str {
    &revision[..revision.len().min(12)]
}

pub fn build_args(revision: &str, dockerfile: &str, registry: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "build".to_owned(),
        "-f".to_owned(),
        DOCKERFILE.to_owned(),
        "--build-arg".to_owned(),
        format!("KXED_REVISION={revision}"),
        "--build-arg".to_owned(),
        "KXED_VERSION=upgrade-mix".to_owned(),
    ];
    args.extend(mirror_args(dockerfile, registry));
    args.extend(["-t".to_owned(), tag(revision), ".".to_owned()]);
    args
}

/// image 已带同一 revision LABEL 时不重建；检出目录用完即删，构建失败也删。
pub fn build(revision: &str) -> Result<()> {
    if labelled(revision) {
        println!("{} already carries revision {revision}", tag(revision));
        return Ok(());
    }
    in_checkout(revision, |source| docker_build(revision, source))
}

/// 在临时 git worktree 里检出 `revision` 交给 `build`；检出目录用完即删，构建失败也删。
pub fn in_checkout(revision: &str, build: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let checkout = tempfile::Builder::new()
        .prefix("kxed-upgrade-mix-")
        .tempdir()?;
    let source = checkout.path().join("src");
    support::run(
        git()
            .args(["worktree", "add", "--detach"])
            .arg(&source)
            .arg(revision),
    )?;
    let built = build(&source);
    let removed = support::run(git().args(["worktree", "remove", "--force"]).arg(&source));
    built.and(removed)
}

pub(super) fn docker_build(revision: &str, source: &Path) -> Result<()> {
    build_with(revision, source, false)
}

/// 补丁后的源码内容相同而 mtime 不同：命中先前的 COPY 层会让 cargo 把共用 cache mount 里别的 revision 的产物当成最新。
pub(super) fn docker_build_fresh(identity: &str, source: &Path) -> Result<()> {
    build_with(identity, source, true)
}

fn build_with(revision: &str, source: &Path, fresh: bool) -> Result<()> {
    let dockerfile = std::fs::read_to_string(source.join(DOCKERFILE))
        .with_context(|| format!("revision {revision} has no {DOCKERFILE}"))?;
    let registry = support::registry::configured();
    let mut args = build_args(revision, &dockerfile, registry.as_deref());
    if fresh {
        args.insert(1, "--no-cache".to_owned());
    }
    let mut build = Command::new("docker");
    build.current_dir(source).args(args);
    support::run(&mut build)
}

/// 本地 image 的 revision LABEL 与要求的提交一致才算可用，过期 image 会把别的提交的结果记到这一对名下。
pub fn labelled(revision: &str) -> bool {
    labelled_as(&tag(revision), revision)
}

pub fn labelled_as(tag: &str, revision: &str) -> bool {
    let format = format!("{{{{index .Config.Labels \"{REVISION_LABEL}\"}}}}");
    Command::new("docker")
        .args(["image", "inspect", "--format", &format, tag])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == revision
        })
}

/// 该 revision 的树里有没有这个文件；用来判断基线是否已有某个示例路由。
pub fn has_path(revision: &str, path: &str) -> bool {
    git()
        .args(["cat-file", "-e", &format!("{revision}:{path}")])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn versions(revision: &str) -> Result<Versions> {
    let hello = HELLO_SOURCES
        .into_iter()
        .find(|path| has_path(revision, path))
        .unwrap_or(HELLO_SOURCES[0]);
    let envelope = ENVELOPE_SOURCES
        .into_iter()
        .find(|path| has_path(revision, path))
        .unwrap_or(ENVELOPE_SOURCES[0]);
    Ok(Versions {
        hello: constant(revision, hello, "HELLO_VERSION")?,
        envelope: constant(revision, envelope, "ENVELOPE_FORMAT")?,
    })
}

fn constant(revision: &str, path: &str, name: &str) -> Result<u8> {
    let object = format!("{revision}:{path}");
    let output = support::output(git().args(["show", &object]))?;
    parse_const(&String::from_utf8(output.stdout)?, name)
        .with_context(|| format!("reading {name} of {}", short(revision)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_revision_builds_its_own_tag_from_its_own_checkout() {
        let revision = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(tag(revision), "kxed-upgrade-mix:0123456789ab");
        let dockerfile = "# syntax=docker/dockerfile:1\nFROM debian:bookworm-slim\n";
        let args = build_args(revision, dockerfile, None).join(" ");
        assert!(
            args.starts_with("build -f examples/full-backend/Dockerfile"),
            "{args}"
        );
        assert!(
            args.contains(&format!("--build-arg KXED_REVISION={revision}")),
            "{args}"
        );
        assert!(
            args.ends_with("-t kxed-upgrade-mix:0123456789ab ."),
            "{args}"
        );
        assert!(!args.contains("--pull"), "{args}");
        let mirrored = build_args(revision, dockerfile, Some("mirror.example/hub")).join(" ");
        assert!(
            mirrored.contains("--build-context debian:bookworm-slim=docker-image://mirror.example/hub/library/debian:bookworm-slim"),
            "{mirrored}"
        );
    }

    #[test]
    fn current_workspace_exposes_hello_and_envelope_constants_at_primary_paths() {
        let root = support::workspace_root();
        let hello = std::fs::read_to_string(root.join(HELLO_SOURCES[0])).unwrap();
        let envelope = std::fs::read_to_string(root.join(ENVELOPE_SOURCES[0])).unwrap();
        assert!(parse_const(&hello, "HELLO_VERSION").unwrap() > 0);
        assert!(parse_const(&envelope, "ENVELOPE_FORMAT").unwrap() > 0);
    }
}
