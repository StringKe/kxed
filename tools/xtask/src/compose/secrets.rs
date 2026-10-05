use crate::support;
use crate::support::jwt::Signer;
use anyhow::{bail, Context, Result};
use std::fmt::Write as _;
use std::fs::{self, Permissions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub(crate) const JWT_KEY_FILE: &str = "access_jwt_key";
const PSK_ACCEPT_FILE: &str = "fabric_psk_accept";

pub(crate) fn run(topology: &str) -> Result<()> {
    let directory = support::workspace_root().join(format!("deploy/compose/{topology}/secrets"));
    prepare(&directory, topology)?;
    println!("PASS: {topology} has persistent Task storage and shared application secrets");
    Ok(())
}

pub(crate) fn prepare(directory: &Path, topology: &str) -> Result<()> {
    if !matches!(topology, "split" | "full-stack") {
        bail!("compose-secrets accepts split or full-stack");
    }
    fs::create_dir_all(directory)?;
    fs::set_permissions(directory, Permissions::from_mode(0o700))?;
    let password = token(directory, "postgres_password", 32)?;
    let url = format!("postgres://kxed:{password}@postgres:5432/kxed");
    config(
        directory,
        "tasks.toml",
        &format!("[storage]\nurl = \"{url}\"\n"),
    )?;
    let session = token(directory, "session_key", 64)?;
    // 这些文件叠加在 image 基础层之上，基础层的连接池是按单连接 SQLite 设的。
    config(
        directory,
        "database.toml",
        &format!("url = \"{url}\"\nmax_connections = 20\nmin_connections = 2\n"),
    )?;
    config(directory, "session.toml", &format!("[cookie]\nsecure = false\n[cookie.protection]\nmode = \"private\"\nkey_base64 = \"{session}\"\n"))?;
    let access = jwt_key(directory)?;
    config(
        directory,
        "access.toml",
        &format!("jwt_key_base64 = \"{access}\"\n"),
    )?;
    if topology == "split" {
        let psk = token(directory, "fabric_psk", 32)?;
        let mut fabric = format!("psk = \"{psk}\"\n");
        // 轮换时运维手工放入只用于接收的第二把钥，生成器不会自己创建它。
        if directory.join(PSK_ACCEPT_FILE).try_exists()? {
            let accept = token(directory, PSK_ACCEPT_FILE, 32)?;
            writeln!(fabric, "psk_accept = \"{accept}\"")?;
        }
        config(directory, "fabric.toml", &fabric)?;
    } else {
        let redis = token(directory, "redis_password", 32)?;
        config(
            directory,
            "redis.toml",
            &format!("url = \"redis://default:{redis}@redis:6379/0\"\n"),
        )?;
        config(directory, "resources.toml", "mode = \"external\"\n")?;
    }
    Ok(())
}

/// full-backend 的 HS256 签名密钥；原文件留给 smoke 的 `--jwt-key-file` 签发 token。
fn jwt_key(directory: &Path) -> Result<String> {
    let path = directory.join(JWT_KEY_FILE);
    if !path.try_exists()? {
        persist_new(directory, &path, &Signer::random()?.1)?;
    }
    let value = fs::read_to_string(&path).with_context(|| format!("cannot read {JWT_KEY_FILE}"))?;
    let value = value.trim();
    if Signer::from_base64(value).is_err() {
        bail!("{JWT_KEY_FILE} must contain a standard base64 key of at least 32 bytes; existing secret was preserved");
    }
    fs::set_permissions(&path, Permissions::from_mode(0o644))?;
    Ok(value.to_owned())
}

fn token(directory: &Path, name: &str, bytes: usize) -> Result<String> {
    let path = directory.join(name);
    if !path.try_exists()? {
        let mut random = vec![0; bytes];
        getrandom::fill(&mut random)
            .map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
        let mut value = String::with_capacity(bytes * 2);
        for byte in random {
            write!(value, "{byte:02x}")?;
        }
        persist_new(directory, &path, &value)?;
    }
    let value = fs::read_to_string(&path).with_context(|| format!("cannot read {name}"))?;
    let value = value.trim();
    if value.len() != bytes * 2 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!(
            "{name} must contain {} hexadecimal characters; existing secret was preserved",
            bytes * 2
        );
    }
    // 父目录的 0700 保护宿主机密钥；挂载后的单个文件必须允许容器固定 UID 读取。
    fs::set_permissions(&path, Permissions::from_mode(0o644))?;
    Ok(value.to_owned())
}

/// 并发准备时先落盘者胜出，已有密钥不被覆盖。
fn persist_new(directory: &Path, path: &Path, value: &str) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(value.as_bytes())?;
    file.as_file().sync_all()?;
    match file.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.error.into()),
    }
}

fn config(directory: &Path, name: &str, content: &str) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(content.as_bytes())?;
    file.as_file()
        .set_permissions(Permissions::from_mode(0o644))?;
    file.as_file().sync_all()?;
    file.persist(directory.join(name))
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_preserves_credentials_and_shares_the_task_database() {
        let directory = tempfile::tempdir().unwrap();
        prepare(directory.path(), "full-stack").unwrap();
        let password = fs::read_to_string(directory.path().join("postgres_password")).unwrap();
        let database = fs::read_to_string(directory.path().join("database.toml")).unwrap();
        prepare(directory.path(), "full-stack").unwrap();
        assert_eq!(
            password,
            fs::read_to_string(directory.path().join("postgres_password")).unwrap()
        );
        let (url, pool) = database.split_once('\n').unwrap();
        assert_eq!(
            format!("[storage]\n{url}\n"),
            fs::read_to_string(directory.path().join("tasks.toml")).unwrap()
        );
        assert_eq!(pool, "max_connections = 20\nmin_connections = 2\n");
        assert_eq!(
            fs::metadata(directory.path()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(directory.path().join("tasks.toml"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
    }

    #[test]
    fn access_config_carries_the_preserved_signing_key() {
        let directory = tempfile::tempdir().unwrap();
        prepare(directory.path(), "split").unwrap();
        let key = fs::read_to_string(directory.path().join(JWT_KEY_FILE)).unwrap();
        Signer::from_base64(&key).unwrap();
        prepare(directory.path(), "split").unwrap();
        assert_eq!(
            key,
            fs::read_to_string(directory.path().join(JWT_KEY_FILE)).unwrap()
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("access.toml")).unwrap(),
            format!("jwt_key_base64 = \"{key}\"\n")
        );
    }

    #[test]
    fn a_rotation_accept_key_is_rendered_only_while_its_file_exists() {
        let directory = tempfile::tempdir().unwrap();
        prepare(directory.path(), "split").unwrap();
        let fabric = || fs::read_to_string(directory.path().join("fabric.toml")).unwrap();
        assert!(!fabric().contains("psk_accept"), "{}", fabric());
        let accept = "ab".repeat(32);
        fs::write(directory.path().join(PSK_ACCEPT_FILE), &accept).unwrap();
        prepare(directory.path(), "split").unwrap();
        assert!(
            fabric().ends_with(&format!("psk_accept = \"{accept}\"\n")),
            "{}",
            fabric()
        );
        fs::remove_file(directory.path().join(PSK_ACCEPT_FILE)).unwrap();
        prepare(directory.path(), "split").unwrap();
        assert!(!fabric().contains("psk_accept"), "{}", fabric());
    }

    #[test]
    fn invalid_credentials_are_preserved_and_redacted() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("postgres_password");
        fs::write(&path, "invalid-private-password").unwrap();
        let error = prepare(directory.path(), "split").unwrap_err().to_string();
        assert!(!error.contains("invalid-private-password"));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "invalid-private-password"
        );
        assert!(!directory.path().join("tasks.toml").exists());
    }
}
