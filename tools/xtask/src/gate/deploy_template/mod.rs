//! 按 `deploy/README.md`「打包自有应用」把示例复制成名为 `my-app` 的临时工程，用 `deploy/template` 的 Dockerfile 构建并运行，
//! 证明模板的构建期预检、目录与缓存挂载在真实构建里成立，容器在 9090 上报告 `/readyz` 200。
//! 默认写法与注册了 `SecurityPlugin` 的写法各构建一次，两条最短路径都有证据。

mod container;
#[cfg(test)]
mod tests;
mod variant;

use crate::support;
use anyhow::{Context, Result};
use std::path::Path;
use std::process::Command;
use variant::Variant;

const TEMPLATE: &str = "deploy/template";
const IMAGE: &str = "kxed-template-smoke:local";

pub(crate) fn run() -> Result<()> {
    let root = support::workspace_root();
    let dockerfile = std::fs::read_to_string(root.join(TEMPLATE).join("Dockerfile"))?;
    let mut head = Command::new("git");
    head.current_dir(&root).args(["rev-parse", "HEAD"]);
    let revision = String::from_utf8(support::output(&mut head)?.stdout)?;
    let registry = support::registry::configured();
    for variant in variant::VARIANTS {
        let project = tempfile::Builder::new()
            .prefix("kxed-template-")
            .tempdir()?;
        prepare(&root, project.path(), variant)?;
        let build = |dockerfile: &str| {
            build_args(
                dockerfile,
                revision.trim(),
                registry.as_deref(),
                project.path(),
            )
        };
        variant.verify(&dockerfile, project.path(), build)?;
    }
    Ok(())
}

/// kxed 不经 git 依赖而是随 build context 复制进去：构建的是本工作区，不是远端某个提交。
/// 锁文件从根锁出发只按新工程裁剪，依赖版本与仓库验证过的一致。
fn prepare(root: &Path, project: &Path, variant: &Variant) -> Result<()> {
    copy_worktree(root, &project.join("kxed"))?;
    std::fs::write(project.join("Cargo.toml"), variant.manifest())?;
    std::fs::create_dir_all(project.join("src"))?;
    std::fs::write(project.join("src/main.rs"), variant.main(root)?)?;
    std::fs::create_dir_all(project.join("config"))?;
    std::fs::write(project.join("config/.gitkeep"), "")?;
    std::fs::copy(
        root.join(TEMPLATE).join(".dockerignore"),
        project.join(".dockerignore"),
    )?;
    std::fs::copy(root.join("Cargo.lock"), project.join("Cargo.lock"))?;
    // 在仓库根运行才按 rust-toolchain.toml 选到与 builder 镜像相同的 cargo。
    let mut lock = Command::new("cargo");
    lock.current_dir(root)
        .args(["update", "--workspace", "--manifest-path"])
        .arg(project.join("Cargo.toml"));
    support::run(&mut lock)
}

/// 与 code-shape 的扫描范围相同：已跟踪与未忽略的文件，工作区里删掉的跟踪文件跳过。
fn copy_worktree(root: &Path, destination: &Path) -> Result<()> {
    let listed = support::output(Command::new("git").current_dir(root).args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ]))?;
    for relative in listed.stdout.split(|byte| *byte == 0) {
        let relative = std::str::from_utf8(relative).context("git ls-files path is not UTF-8")?;
        let source = root.join(relative);
        if relative.is_empty() || !source.is_file() {
            continue;
        }
        let target = destination.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&source, &target)
            .with_context(|| format!("could not copy {}", source.display()))?;
    }
    Ok(())
}

/// 本机 Docker Hub 拉取返回 401：设了镜像源时，`# syntax` 前端经 `BUILDKIT_SYNTAX`、各 `FROM` 经同名 build context 改从镜像源取，模板文本不变。
/// plain 进度让预检失败的那一行出现在构建输出里，被拒绝的变体据此判定。
pub(super) fn build_args(
    dockerfile: &str,
    revision: &str,
    registry: Option<&str>,
    context: &Path,
) -> Vec<String> {
    let mut args = vec![
        "build".to_owned(),
        "--progress=plain".to_owned(),
        "--build-arg".to_owned(),
        format!("KXED_REVISION={revision}"),
    ];
    args.extend(mirror_args(dockerfile, registry));
    args.extend(["-t".to_owned(), IMAGE.to_owned()]);
    args.push(context.to_string_lossy().into_owned());
    args
}

/// verify-all 构建 full-backend image 时用同一组参数，两处 image 走同一个镜像源。
pub(crate) fn mirror_args(dockerfile: &str, registry: Option<&str>) -> Vec<String> {
    let Some(registry) = registry else {
        return Vec::new();
    };
    let mut args = Vec::new();
    let syntax = dockerfile
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("# syntax="));
    if let Some(syntax) = syntax {
        args.push("--build-arg".to_owned());
        args.push(format!(
            "BUILDKIT_SYNTAX={}",
            mirrored(registry, syntax.trim())
        ));
    }
    for image in base_images(dockerfile) {
        args.push("--build-context".to_owned());
        args.push(format!(
            "{image}=docker-image://{}",
            mirrored(registry, image)
        ));
    }
    args
}

fn base_images(dockerfile: &str) -> Vec<&str> {
    dockerfile
        .lines()
        .filter_map(|line| line.strip_prefix("FROM "))
        .filter_map(|rest| rest.split_whitespace().next())
        .collect()
}

/// 与 `tests/deploy/docker-hub.sh` 相同：官方镜像在 registry 里位于 `library/` 下。
fn mirrored(registry: &str, reference: &str) -> String {
    let name = reference.split([':', '@']).next().unwrap_or(reference);
    if name.contains('/') {
        format!("{registry}/{reference}")
    } else {
        format!("{registry}/library/{reference}")
    }
}
