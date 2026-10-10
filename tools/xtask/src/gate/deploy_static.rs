use crate::support;
use anyhow::Result;
use std::path::Path;
use std::process::Command;

const SCRIPT: &str = "tests/deploy/static.sh";

/// release 已要求 docker；本机缺 promtool、kubeconform、systemd-analyze、Caddy、NGINX 时改用固定 digest 的容器，不留 SKIP。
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
