use crate::support;
use anyhow::Result;
use std::path::Path;
use std::process::Command;

const SCRIPT: &str = "tests/deploy/static.sh";

/// release 已要求 docker；本机缺 promtool、kubeconform、systemd-analyze、Caddy、NGINX 或它们运行失败时改用固定 digest 的容器，不留 SKIP。
/// Docker Hub 镜像按 `KXED_SERVICES_REGISTRY` 走镜像源，取值见 [`support::registry::forward`]。
pub fn run() -> Result<()> {
    let mut command = command(&support::workspace_root());
    support::registry::forward(&mut command);
    support::run(&mut command)
}

fn command(root: &Path) -> Command {
    let mut command = Command::new(root.join(SCRIPT));
    command.current_dir(root).env("KXED_DEPLOY_DOCKER", "1");
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;

    /// 只把 `bin` 放进 PATH，按 static.sh 的探测判断 `tool` 能否在本机运行。
    fn local_tool(bin: &Path, tool: &str) -> bool {
        Command::new("/bin/bash")
            .arg("-c")
            .arg(r#"source "$0" && local_tool "$1""#)
            .arg(support::workspace_root().join("tests/deploy/local-tool.sh"))
            .arg(tool)
            .env("PATH", bin)
            .status()
            .expect("bash runs")
            .success()
    }

    fn install(bin: &Path, tool: &str, body: &str) {
        let path = bin.join(tool);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// mise 这类 shim 在 PATH 里却执行失败时按缺失处理，脚本因此落到容器分支，不直接 FAIL。
    #[test]
    fn a_tool_counts_as_local_only_when_it_actually_runs() {
        let bin = tempfile::tempdir().unwrap();
        install(
            bin.path(),
            "kubeconform",
            "echo 'No version is set for shim: kubeconform' >&2; exit 126",
        );
        install(bin.path(), "caddy", r#"[ "$1" = version ]"#);
        install(bin.path(), "promtool", r#"[ "$1" = --version ]"#);
        assert!(!local_tool(bin.path(), "kubeconform"), "a broken shim");
        assert!(
            local_tool(bin.path(), "caddy"),
            "caddy answers `caddy version`"
        );
        assert!(local_tool(bin.path(), "promtool"));
        assert!(!local_tool(bin.path(), "systemd-analyze"), "not on PATH");
        install(bin.path(), "kubeconform", r#"[ "$1" = -v ]"#);
        assert!(local_tool(bin.path(), "kubeconform"));
    }

    #[test]
    fn the_script_runs_from_the_root_with_container_fallbacks() {
        let built = command(Path::new("/repo"));
        assert_eq!(
            built.get_program(),
            OsStr::new("/repo/tests/deploy/static.sh")
        );
        assert_eq!(built.get_current_dir(), Some(Path::new("/repo")));
        let docker = built
            .get_envs()
            .find(|(name, _)| *name == OsStr::new("KXED_DEPLOY_DOCKER"));
        assert_eq!(
            docker,
            Some((OsStr::new("KXED_DEPLOY_DOCKER"), Some(OsStr::new("1"))))
        );
    }
}
