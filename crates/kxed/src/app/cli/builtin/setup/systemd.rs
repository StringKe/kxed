//! 对 systemd 的全部操作：unit 写进 `/etc/systemd/system`，启停经 `systemctl`。已有 unit 内容不同时不覆盖。

use crate::AppErr;
use axum::http::StatusCode;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const UNIT_DIR: &str = "/etc/systemd/system";

/// 平台与 systemd 不满足时任何写入之前就拒绝；改动 service 的命令另外要求 root，只读的 `status` 不要求。
pub(super) fn preflight(root: bool) -> Result<(), AppErr> {
    if !cfg!(target_os = "linux") {
        return Err(unavailable(
            "systemd services are only managed on Linux; elsewhere start the binary directly",
        ));
    }
    if !Path::new("/run/systemd/system").is_dir() {
        return Err(unavailable("systemd is not running on this host (/run/systemd/system is missing); containers and Kubernetes start the binary themselves"));
    }
    if !root {
        return Ok(());
    }
    if owner(Path::new("/proc/self"))? != 0 {
        return Err(AppErr::new(
            StatusCode::FORBIDDEN,
            format!("changing the service writes {UNIT_DIR} and needs root; rerun it with sudo"),
        ));
    }
    Ok(())
}

pub(super) fn unit_path(name: &str) -> PathBuf {
    Path::new(UNIT_DIR).join(format!("{name}.service"))
}

/// 先写同目录临时文件再 `hard_link`：目标已存在时链接失败，并发的两次注册不会互相覆盖，也不会留下写了一半的 unit。
pub(super) fn place(path: &Path, text: &str) -> Result<&'static str, AppErr> {
    match std::fs::read_to_string(path) {
        Ok(existing) if existing == text => return Ok("exists"),
        Ok(_) => {
            return Err(AppErr::new(
                StatusCode::CONFLICT,
                format!("{} already exists with other content; nothing was overwritten, run `service remove` first or edit it by hand", path.display()),
            ))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(io_failure(path)(error)),
    }
    let temporary = path.with_extension(format!("service.{}.tmp", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    let written = options
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())
                .and_then(|()| file.sync_all())
        })
        .and_then(|()| std::fs::hard_link(&temporary, path));
    let removed = std::fs::remove_file(&temporary);
    written.map_err(io_failure(path))?;
    removed.map_err(io_failure(&temporary))?;
    Ok("created")
}

/// 删除 unit 文件；不存在时返回 `false`，`service remove` 因此可以重跑。
pub(super) fn unlink(path: &Path) -> Result<bool, AppErr> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_failure(path)(error)),
    }
}

/// 未注册的 service 先报出来，不让 `systemctl` 给出 `Unit not found` 一类的原文。
pub(super) fn registered(name: &str) -> Result<(), AppErr> {
    if unit_path(name).is_file() {
        return Ok(());
    }
    Err(AppErr::new(
        StatusCode::NOT_FOUND,
        format!(
            "{} does not exist; register the service with `service add` or `setup --startup`",
            unit_path(name).display()
        ),
    ))
}

pub(super) fn systemctl(args: &[&str]) -> Result<String, AppErr> {
    let output = Command::new("systemctl")
        .args(args)
        .output()
        .map_err(|error| unavailable(&format!("cannot run systemctl: {error}")))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(unavailable(&format!(
        "systemctl {} failed ({}): {}",
        args.join(" "),
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// `systemctl show` 的 `Key=value` 行，按请求的属性顺序返回；未加载的 service 也有这些属性。
pub(super) fn properties(name: &str, keys: &[&str]) -> Result<Vec<(String, String)>, AppErr> {
    let unit = format!("{name}.service");
    let output = systemctl(&["show", &unit, "--property", &keys.join(",")])?;
    let lines: Vec<(String, String)> = output
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    Ok(keys
        .iter()
        .map(|key| {
            let value = lines
                .iter()
                .find(|(found, _)| found == key)
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            ((*key).to_owned(), value)
        })
        .collect())
}

/// 文件属主的 uid。`preflight` 在 Linux 以外先拒绝，非 Unix 分支只为让 `setup` 的目录部分在 Windows 上照常编译。
#[cfg(unix)]
pub(super) fn owner(path: &Path) -> Result<u32, AppErr> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(path).map_err(io_failure(path))?.uid())
}

#[cfg(not(unix))]
pub(super) fn owner(_path: &Path) -> Result<u32, AppErr> {
    Err(unavailable(
        "systemd services are only managed on Linux; elsewhere start the binary directly",
    ))
}

/// 两个路径是否同一个文件；非 Unix 没有 inode，认不出就用 `current_exe`。
pub(super) fn file_identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path)
            .map(|meta| (meta.dev(), meta.ino()))
            .ok()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn unavailable(message: &str) -> AppErr {
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message.to_owned())
}

pub(super) fn io_failure(path: impl AsRef<Path>) -> impl Fn(std::io::Error) -> AppErr {
    let path = path.as_ref().display().to_string();
    move |error| {
        AppErr::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{path}: {error}"),
        )
    }
}
