//! 按 `deploy/README.md`「打包自有应用」把 `examples/hello` 复制成名为 `my-app` 的临时工程，用 `deploy/template` 的 Dockerfile 构建并运行，
//! 证明模板的构建期预检、目录与缓存挂载在真实构建里成立，容器在 9090 上报告 `/readyz` 200。

use crate::protocol::http;
use crate::support;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TEMPLATE: &str = "deploy/template";
const IMAGE: &str = "kxed-template-smoke:local";
const MANAGEMENT_PORT: &str = "9090/tcp";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
const MANIFEST: &str = "[package]\nname = \"my-app\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\nkxed = { path = \"kxed/crates/kxed\" }\n";

pub(crate) fn run() -> Result<()> {
    let root = support::workspace_root();
    let project = tempfile::Builder::new()
        .prefix("kxed-template-")
        .tempdir()?;
    prepare(&root, project.path())?;
    let dockerfile = std::fs::read_to_string(root.join(TEMPLATE).join("Dockerfile"))?;
    let mut head = Command::new("git");
    head.current_dir(&root).args(["rev-parse", "HEAD"]);
    let revision = String::from_utf8(support::output(&mut head)?.stdout)?;
    let registry = support::registry::configured();
    let args = build_args(
        &dockerfile,
        revision.trim(),
        registry.as_deref(),
        project.path(),
    );
    let cleanup = Cleanup(format!("kxed-template-smoke-{}", std::process::id()));
    support::run(Command::new("docker").args(&args))?;
    support::run(Command::new("docker").args(run_args(&cleanup.0)))?;
    let port = published_port(&cleanup.0)?;
    wait_ready(&cleanup.0, port)
}

/// kxed 不经 git 依赖而是随 build context 复制进去：构建的是本工作区，不是远端某个提交。
/// 锁文件从根锁出发只按新工程裁剪，依赖版本与仓库验证过的一致。
fn prepare(root: &Path, project: &Path) -> Result<()> {
    copy_worktree(root, &project.join("kxed"))?;
    std::fs::write(project.join("Cargo.toml"), MANIFEST)?;
    std::fs::create_dir_all(project.join("src"))?;
    std::fs::copy(
        root.join("examples/hello/src/main.rs"),
        project.join("src/main.rs"),
    )?;
    std::fs::create_dir_all(project.join("config"))?;
    std::fs::write(project.join("config/.gitkeep"), "")?;
    for file in ["Dockerfile", ".dockerignore"] {
        std::fs::copy(root.join(TEMPLATE).join(file), project.join(file))?;
    }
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
pub(super) fn build_args(
    dockerfile: &str,
    revision: &str,
    registry: Option<&str>,
    context: &Path,
) -> Vec<String> {
    let mut args = vec![
        "build".to_owned(),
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

/// hello 不注册 SecurityPlugin：镜像不带放行值，照 deploy/README 由部署清单显式承认。
pub(super) fn run_args(container: &str) -> Vec<String> {
    [
        "run",
        "--detach",
        "--name",
        container,
        "--env",
        "KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true",
        "--publish",
        "127.0.0.1::9090/tcp",
        IMAGE,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn published_port(container: &str) -> Result<u16> {
    let mut port = Command::new("docker");
    port.args(["port", container, MANAGEMENT_PORT]);
    let output = support::output(&mut port)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let address = text
        .lines()
        .next()
        .context("container published no 9090 port")?;
    address
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .parse()
        .with_context(|| format!("unexpected docker port output {address:?}"))
}

fn wait_ready(container: &str, port: u16) -> Result<()> {
    let deadline = Instant::now() + READY_TIMEOUT;
    while Instant::now() < deadline {
        let ready = http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/readyz", None);
        if ready.is_ok_and(|response| response.status == 200) {
            println!("PASS: the Dockerfile template builds my-app, which reports /readyz 200");
            return Ok(());
        }
        if !running(container) {
            print_logs(container);
            bail!("{container} exited before /readyz returned 200");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    print_logs(container);
    bail!(
        "{container} did not report /readyz 200 within {}s",
        READY_TIMEOUT.as_secs()
    )
}

fn running(container: &str) -> bool {
    let state = ["container", "inspect", "--format", "{{.State.Running}}"];
    Command::new("docker")
        .args(state)
        .arg(container)
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "true")
}

fn print_logs(container: &str) {
    let _ = Command::new("docker")
        .args(["logs", "--tail", "50", container])
        .status();
}

/// 成功与失败都删容器与镜像；BuildKit 缓存保留，下一次构建复用。
struct Cleanup(String);

impl Drop for Cleanup {
    fn drop(&mut self) {
        for args in [
            vec!["container", "rm", "--force", "--volumes", self.0.as_str()],
            vec!["image", "rm", "--force", IMAGE],
        ] {
            let _ = Command::new("docker")
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{build_args, run_args};
    use std::path::Path;

    const DOCKERFILE: &str = "# syntax=docker/dockerfile:1\nFROM rust:1.98.1-bookworm AS builder\nRUN true\n\nFROM debian:bookworm-slim\n";

    #[test]
    fn a_registry_mirror_replaces_the_frontend_and_every_base_image_without_editing_the_template() {
        let mirror = Some("mirror.example/hub");
        let args = build_args(DOCKERFILE, "abc", mirror, Path::new("/tmp/app")).join(" ");
        for expected in [
            "--build-arg KXED_REVISION=abc",
            "--build-arg BUILDKIT_SYNTAX=mirror.example/hub/docker/dockerfile:1",
            "--build-context rust:1.98.1-bookworm=docker-image://mirror.example/hub/library/rust:1.98.1-bookworm",
            "--build-context debian:bookworm-slim=docker-image://mirror.example/hub/library/debian:bookworm-slim",
            "-t kxed-template-smoke:local /tmp/app",
        ] {
            assert!(args.contains(expected), "{expected}: {args}");
        }
        assert!(!args.contains("--pull"), "{args}");
    }

    #[test]
    fn without_a_mirror_the_build_resolves_images_as_written() {
        let args = build_args(DOCKERFILE, "abc", None, Path::new("/tmp/app")).join(" ");
        assert_eq!(
            args,
            "build --build-arg KXED_REVISION=abc -t kxed-template-smoke:local /tmp/app"
        );
        let run = run_args("c1").join(" ");
        assert_eq!(
            run,
            "run --detach --name c1 --env KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true --publish 127.0.0.1::9090/tcp kxed-template-smoke:local"
        );
    }
}
