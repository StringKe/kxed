//! deploy 阶段：按 HEAD 构建 full-backend image 并核对 revision LABEL，再跑五种 Compose 拓扑、容器与 EC2 proxy 的真实 smoke，最后照模板构建并运行自有应用。
//! release 的 compose 与 deploy-static 只校验清单，这里证明清单真正起得来并承载全部协议。

use crate::support::{self, evidence::Evidence, evidence::StepRecord};
use crate::{doctor, gate};
use anyhow::{Result, bail};
use std::process::Command;
use std::time::Instant;

pub(super) const TOPOLOGIES: [&str; 5] = ["n1", "nginx", "caddy", "split", "full-stack"];
/// 设了就用这个已有 image，不重新构建；smoke 脚本读同一个变量。
const IMAGE_VARIABLE: &str = "KXED_IMAGE";
const DEFAULT_IMAGE: &str = "kxed-full-backend:local";
const DOCKERFILE: &str = "examples/full-backend/Dockerfile";
const REVISION_LABEL: &str = "org.opencontainers.image.revision";
const REPLAY: &str = "cargo xtask verify-all --only deploy";
const TEMPLATE: &str = "template";
const TEMPLATE_REPLAY: &str = "cargo xtask release --only deploy-template";

pub(super) struct Smoke {
    pub name: String,
    pub script: &'static str,
    pub args: Vec<String>,
}

pub(super) fn smokes() -> Vec<Smoke> {
    let compose = TOPOLOGIES.iter().map(|topology| Smoke {
        name: format!("compose-{topology}"),
        script: "deploy/compose/smoke.sh",
        args: vec![(*topology).to_owned()],
    });
    let standalone = [
        ("container", "tests/deploy/container-smoke.sh"),
        ("ec2-proxy", "tests/deploy/ec2-proxy-smoke.sh"),
    ]
    .into_iter()
    .map(|(name, script)| Smoke {
        name: name.to_owned(),
        script,
        args: Vec::new(),
    });
    compose.chain(standalone).collect()
}

pub(super) fn run() -> Vec<StepRecord> {
    let smokes = smokes();
    let docker: &[&str] = &["docker", "version", "--format", "{{.Server.Version}}"];
    if doctor::probe(&[docker]).is_none() {
        let reason = "Docker daemon is not reachable; start Docker Desktop or OrbStack";
        return std::iter::once(unknown("image", reason))
            .chain(smokes.iter().map(|smoke| unknown(&smoke.name, reason)))
            .chain(std::iter::once(unknown(TEMPLATE, reason)))
            .collect();
    }
    let mut records = full_backend(smokes);
    let started = Instant::now();
    let outcome = gate::deploy_template::run().map(|()| Evidence::Pass);
    records.push(StepRecord::from_outcome(
        TEMPLATE,
        TEMPLATE_REPLAY,
        started.elapsed().as_secs_f64(),
        &outcome,
    ));
    records
}

/// full-backend image 与依赖它的 smoke；模板 smoke 自己构建 image，不受 image 步结论影响。
fn full_backend(smokes: Vec<Smoke>) -> Vec<StepRecord> {
    let started = Instant::now();
    let image = prepare_image();
    let outcome = match &image {
        Ok(_) => Ok(Evidence::Pass),
        Err(error) => Err(anyhow::anyhow!("{error:#}")),
    };
    let mut records = vec![StepRecord::from_outcome(
        "image",
        REPLAY,
        started.elapsed().as_secs_f64(),
        &outcome,
    )];
    let Ok(image) = image else {
        let reason = "not run: the image step failed";
        records.extend(smokes.iter().map(|smoke| unknown(&smoke.name, reason)));
        return records;
    };
    for smoke in smokes {
        let root = support::workspace_root();
        let mut command = Command::new(root.join(smoke.script));
        command
            .current_dir(&root)
            .args(&smoke.args)
            .env(IMAGE_VARIABLE, &image);
        support::registry::forward(&mut command);
        let replay = format!(
            "{IMAGE_VARIABLE}={image} {} {}",
            smoke.script,
            smoke.args.join(" ")
        );
        let started = Instant::now();
        let outcome = support::run(&mut command).map(|()| Evidence::Pass);
        records.push(StepRecord::from_outcome(
            smoke.name,
            replay.trim_end(),
            started.elapsed().as_secs_f64(),
            &outcome,
        ));
    }
    records
}

/// 没有运行的 smoke 记 UNKNOWN 而不是 SKIP，部署证据不会被读成齐全。
fn unknown(name: &str, reason: &str) -> StepRecord {
    let outcome = Ok(Evidence::Unknown(reason.to_owned()));
    StepRecord::from_outcome(name, REPLAY, 0.0, &outcome)
}

/// 没设 `KXED_IMAGE` 时按 HEAD 构建；不加 `--pull`，基础镜像本机已有时不访问 registry。
fn prepare_image() -> Result<String> {
    let revision = super::git(&["rev-parse", "HEAD"])?.trim().to_owned();
    let image = match std::env::var(IMAGE_VARIABLE) {
        Ok(image) if !image.is_empty() => image,
        _ => {
            let root = support::workspace_root();
            let dockerfile = std::fs::read_to_string(root.join(DOCKERFILE))?;
            let registry = support::registry::configured();
            let mut build = Command::new("docker");
            build
                .current_dir(root)
                .args(build_args(&revision, &dockerfile, registry.as_deref()));
            support::run(&mut build)?;
            DEFAULT_IMAGE.to_owned()
        }
    };
    let format = format!("{{{{index .Config.Labels \"{REVISION_LABEL}\"}}}}");
    let mut inspect = Command::new("docker");
    inspect.args(["image", "inspect", "--format", &format, &image]);
    let label = support::output(&mut inspect)?.stdout;
    check_revision(&image, String::from_utf8_lossy(&label).trim(), &revision)?;
    Ok(image)
}

/// 本机 Docker Hub 拉取返回 401：设了镜像源时前端与基础镜像改从镜像源取，Dockerfile 文本不变。
pub(super) fn build_args(revision: &str, dockerfile: &str, registry: Option<&str>) -> Vec<String> {
    let revision = format!("KXED_REVISION={revision}");
    let version = format!("KXED_VERSION={}", env!("CARGO_PKG_VERSION"));
    let mut args: Vec<String> = [
        "build",
        "-f",
        DOCKERFILE,
        "--build-arg",
        revision.as_str(),
        "--build-arg",
        version.as_str(),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    args.extend(gate::deploy_template::mirror_args(dockerfile, registry));
    args.extend(["-t", DEFAULT_IMAGE, "."].map(str::to_owned));
    args
}

/// smoke 的结论只对 LABEL 指向的提交成立，过期 image 会把别的 revision 的结果记到 HEAD 名下。
pub(super) fn check_revision(image: &str, label: &str, revision: &str) -> Result<()> {
    if label != revision {
        bail!(
            "{image} carries {REVISION_LABEL}={label:?}, not HEAD {revision}; rebuild it or unset {IMAGE_VARIABLE}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{build_args, check_revision, smokes};

    #[test]
    fn deploy_runs_every_compose_topology_and_both_standalone_smokes_on_a_head_image() {
        let smokes = smokes();
        let names: Vec<&str> = smokes.iter().map(|smoke| smoke.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "compose-n1",
                "compose-nginx",
                "compose-caddy",
                "compose-split",
                "compose-full-stack",
                "container",
                "ec2-proxy"
            ]
        );
        assert_eq!(smokes[1].args, ["nginx"]);
        let dockerfile = "# syntax=docker/dockerfile:1\nFROM debian:bookworm-slim\n";
        let build = build_args("0123456789abcdef", dockerfile, None).join(" ");
        assert!(
            build.contains("--build-arg KXED_REVISION=0123456789abcdef"),
            "{build}"
        );
        assert!(!build.contains("--pull"), "{build}");
        assert!(!build.contains("--build-context"), "{build}");
        let mirrored = build_args("abc", dockerfile, Some("mirror.example/hub")).join(" ");
        for expected in [
            "--build-arg BUILDKIT_SYNTAX=mirror.example/hub/docker/dockerfile:1",
            "--build-context debian:bookworm-slim=docker-image://mirror.example/hub/library/debian:bookworm-slim",
            "-t kxed-full-backend:local .",
        ] {
            assert!(mirrored.contains(expected), "{mirrored}");
        }
        check_revision("kxed-full-backend:local", "abc", "abc").unwrap();
        let stale = check_revision("kxed-full-backend:local", "def", "abc")
            .unwrap_err()
            .to_string();
        assert!(
            stale.contains("def") && stale.contains("HEAD abc"),
            "{stale}"
        );
    }
}
