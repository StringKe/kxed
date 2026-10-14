//! compose 演示拓扑的 secret 由 `deploy/compose/prepare-secrets.sh` 生成，部署机只需 POSIX sh 与 openssl；
//! xtask 只转调这个脚本，k8s 运行时夹具在临时目录里用同一个脚本生成同样的文件。

use crate::support;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

const SCRIPT: &str = "deploy/compose/prepare-secrets.sh";

pub(crate) fn run(topology: &str) -> Result<()> {
    support::run(Command::new(support::workspace_root().join(SCRIPT)).arg(topology))
}

/// 脚本按自身位置定位 `<topology>/secrets`，所以复制到 `root` 下运行，返回生成文件所在的目录。
pub(crate) fn prepare_in(root: &Path, topology: &str) -> Result<PathBuf> {
    let script = root.join("prepare-secrets.sh");
    if !script.exists() {
        std::fs::copy(support::workspace_root().join(SCRIPT), &script)
            .with_context(|| format!("could not copy {SCRIPT}"))?;
    }
    let directory = root.join(topology).join("secrets");
    std::fs::create_dir_all(&directory)?;
    let output = Command::new("sh")
        .arg(&script)
        .arg(topology)
        .output()
        .with_context(|| format!("could not run {SCRIPT}"))?;
    if !output.status.success() {
        bail!(
            "{SCRIPT} {topology} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(directory)
}

#[cfg(test)]
mod tests {
    use super::prepare_in;
    use crate::support::jwt::Signer;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn read(directory: &Path, name: &str) -> String {
        fs::read_to_string(directory.join(name)).unwrap()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn preparation_preserves_credentials_and_shares_the_task_database() {
        let root = tempfile::tempdir().unwrap();
        let directory = prepare_in(root.path(), "full-stack").unwrap();
        let password = read(&directory, "postgres_password");
        let redis = read(&directory, "redis_password");
        prepare_in(root.path(), "full-stack").unwrap();
        assert_eq!(password, read(&directory, "postgres_password"));
        assert_eq!(redis, read(&directory, "redis_password"));
        let url = format!("postgres://kxed:{}@postgres:5432/kxed", password.trim());
        assert_eq!(
            read(&directory, "tasks.toml"),
            format!("[storage]\nurl = \"{url}\"\n")
        );
        assert_eq!(
            read(&directory, "database.toml"),
            format!("url = \"{url}\"\nmax_connections = 20\nmin_connections = 2\n")
        );
        assert!(!directory.join("resources.toml").exists());
        assert_eq!(mode(&directory), 0o700);
        for name in [
            "tasks.toml",
            "postgres_password",
            "redis.toml",
            "session.toml",
            "app.toml",
        ] {
            assert_eq!(mode(&directory.join(name)), 0o644, "{name}");
        }
    }

    #[test]
    fn auth_config_carries_a_parsable_preserved_signing_key() {
        let root = tempfile::tempdir().unwrap();
        let directory = prepare_in(root.path(), "split").unwrap();
        let key = read(&directory, "jwt_secret");
        Signer::from_base64(key.trim()).unwrap();
        prepare_in(root.path(), "split").unwrap();
        assert_eq!(key, read(&directory, "jwt_secret"));
        let config = read(&directory, "auth.toml");
        assert_eq!(config, format!("[jwt]\nsecret = \"{}\"\n", key.trim()));
        Signer::from_auth_config(&config).unwrap();
    }

    #[test]
    fn a_rotation_accept_key_is_rendered_only_while_its_file_exists() {
        let root = tempfile::tempdir().unwrap();
        let directory = prepare_in(root.path(), "split").unwrap();
        let fabric = || read(&directory, "fabric.toml");
        assert!(!fabric().contains("psk_accept"), "{}", fabric());
        let accept = "ab".repeat(32);
        fs::write(directory.join("fabric_psk_accept"), &accept).unwrap();
        prepare_in(root.path(), "split").unwrap();
        assert!(
            fabric().ends_with(&format!("psk_accept = \"{accept}\"\n")),
            "{}",
            fabric()
        );
        fs::remove_file(directory.join("fabric_psk_accept")).unwrap();
        prepare_in(root.path(), "split").unwrap();
        assert!(!fabric().contains("psk_accept"), "{}", fabric());
    }

    #[test]
    fn invalid_credentials_are_preserved_and_never_echoed() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("split/secrets");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("postgres_password"),
            "invalid-private-password",
        )
        .unwrap();
        let error = prepare_in(root.path(), "split").unwrap_err().to_string();
        assert!(error.contains("postgres_password"), "{error}");
        assert!(!error.contains("invalid-private-password"), "{error}");
        assert_eq!(
            read(&directory, "postgres_password"),
            "invalid-private-password"
        );
        assert!(!directory.join("tasks.toml").exists());
    }

    /// 同一目录并发准备时先落盘者胜出，各进程读到的是同一份密钥，渲染出的配置完整。
    #[test]
    fn concurrent_preparation_converges_on_one_set_of_secrets() {
        let root = tempfile::tempdir().unwrap();
        fs::copy(
            crate::support::workspace_root().join(super::SCRIPT),
            root.path().join("prepare-secrets.sh"),
        )
        .unwrap();
        std::thread::scope(|scope| {
            let runs: Vec<_> = (0..6)
                .map(|_| scope.spawn(|| prepare_in(root.path(), "split")))
                .collect();
            for run in runs {
                run.join().unwrap().unwrap();
            }
        });
        let directory = root.path().join("split/secrets");
        let password = read(&directory, "postgres_password");
        assert_eq!(password.trim().len(), 64);
        assert!(read(&directory, "tasks.toml").contains(password.trim()));
        let psk = read(&directory, "fabric_psk");
        assert_eq!(
            read(&directory, "fabric.toml"),
            format!("psk = \"{}\"\n", psk.trim())
        );
    }
}
