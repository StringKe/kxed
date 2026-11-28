use super::{
    FAKETIME_IMAGE, MYSQL_FAKETIME_IMAGE, NETFILTER_IMAGE, PG_FAKETIME_IMAGE, REDIS_FAKETIME_IMAGE,
    TIDB_FAKETIME_IMAGE,
};
use crate::support;
use anyhow::{bail, Result};
use std::process::{Command, Stdio};

const HOLD_PREFIX: &str = "kxed-test-image-hold-";

/// 工具镜像在 `compose.tools.yaml` 里的服务名，缺镜像时按它构建。
pub(super) fn service(image: &str) -> &'static str {
    match image {
        NETFILTER_IMAGE => "netfilter",
        FAKETIME_IMAGE => "valkey-faketime",
        REDIS_FAKETIME_IMAGE => "redis-faketime",
        PG_FAKETIME_IMAGE => "postgres-faketime",
        MYSQL_FAKETIME_IMAGE => "mysql-faketime",
        TIDB_FAKETIME_IMAGE => "tidb-faketime",
        other => unreachable!("{other} is not built by the tools profile"),
    }
}

pub(super) fn build_args(missing: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = ["compose", "--profile", "tools", "build"]
        .map(str::to_owned)
        .into();
    args.extend(missing.iter().map(|image| service(image).to_owned()));
    args
}

pub(super) fn hold_name(image: &str) -> String {
    format!("{HOLD_PREFIX}{}", service(image))
}

/// 用例只用 `docker run --rm` 临时引用这些镜像，平时无容器引用会被 `docker image prune -a` 删掉；停止状态的占位容器不运行、不占端口，只让镜像保持被引用。
/// 镜像重建后换新占位，替换前的镜像随之可回收。
pub(super) fn hold_commands(
    image: &str,
    image_id: &str,
    held_id: Option<&str>,
) -> Vec<Vec<String>> {
    let name = hold_name(image);
    let create = vec![
        "create".into(),
        "--name".into(),
        name.clone(),
        image.into(),
        "true".into(),
    ];
    match held_id {
        Some(held) if held == image_id => Vec::new(),
        Some(_) => vec![vec!["rm".into(), name], create],
        None => vec![create],
    }
}

fn inspect(args: &[&str]) -> Option<String> {
    let output = Command::new("docker")
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn image_id(image: &str) -> Option<String> {
    inspect(&["image", "inspect", "--format", "{{.Id}}", image])
}

/// 缺失的工具镜像先构建，再为每个镜像建好占位容器。
pub(super) fn ensure(images: &[&str]) -> Result<()> {
    let missing: Vec<&str> = images
        .iter()
        .copied()
        .filter(|image| image_id(image).is_none())
        .collect();
    if !missing.is_empty() {
        support::run(
            Command::new("docker")
                .current_dir(support::workspace_root())
                .args(build_args(&missing)),
        )?;
    }
    for image in images {
        let Some(id) = image_id(image) else {
            bail!(
                "docker image {image} is still missing after `docker {}`",
                build_args(&missing).join(" ")
            );
        };
        let held = inspect(&[
            "container",
            "inspect",
            "--format",
            "{{.Image}}",
            &hold_name(image),
        ]);
        for args in hold_commands(image, &id, held.as_deref()) {
            support::run(Command::new("docker").args(&args))?;
        }
    }
    Ok(())
}
