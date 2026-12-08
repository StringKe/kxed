//! 对 systemd 的全部操作：支持系统级（`/etc/systemd/system`，需 root）与用户级（`~/.config/systemd/user`，无需 root）。

use crate::AppErr;
use axum::http::StatusCode;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const SYSTEM_UNIT_DIR: &str = "/etc/systemd/system";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    System,
    User,
}

impl Scope {
    pub(super) fn from_user_flag(user: bool) -> Self {
        if user {
            Self::User
        } else {
            Self::System
        }
    }

    pub(super) fn backend_name(self) -> &'static str {
        match self {
            Self::System => "systemd-system",
            Self::User => "systemd-user",
        }
    }

    pub(super) fn logs_hint(self, name: &str) -> String {
        match self {
            Self::System => format!("logs: journalctl -u {name}.service"),
            Self::User => format!("logs: journalctl --user -u {name}.service"),
        }
    }

    pub(super) fn linger_hint(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::User => Some(
                "linger: run `loginctl enable-linger $USER` so user services start at boot without an active login session",
            ),
        }
    }
}

/// 平台与 systemd 不满足时任何写入之前就拒绝；系统级改动另外要求 root，用户级与只读的 `status` 不要求。
pub(super) fn preflight(scope: Scope, mutate: bool) -> Result<(), AppErr> {
    if !cfg!(target_os = "linux") {
        return Err(unavailable(
            "systemd services are only managed on Linux; elsewhere use macOS launchd or `service run`",
        ));
    }
    if !Path::new("/run/systemd/system").is_dir() {
        return Err(unavailable(
            "systemd is not running on this host (/run/systemd/system is missing); containers and Kubernetes can use `service run` or start the binary directly",
        ));
    }
    if !mutate || scope == Scope::User {
        return Ok(());
    }
    if owner(Path::new("/proc/self"))? != 0 {
        return Err(AppErr::new(
            StatusCode::FORBIDDEN,
            format!(
                "changing a system service writes {SYSTEM_UNIT_DIR} and needs root; rerun with sudo or pass `--user`"
            ),
        ));
    }
    Ok(())
}

pub(super) fn unit_path(scope: Scope, name: &str) -> Result<PathBuf, AppErr> {
    match scope {
        Scope::System => Ok(Path::new(SYSTEM_UNIT_DIR).join(format!("{name}.service"))),
        Scope::User => Ok(home_dir()?
            .join(".config/systemd/user")
            .join(format!("{name}.service"))),
    }
}

/// 原子写入单元或 plist 文件：`force = false` 时已有不同内容报错拒绝覆盖；`force = true` 时经同目录临时文件 + `rename` 原子替换。
pub(super) fn place_unit(path: &Path, text: &str, force: bool) -> Result<&'static str, AppErr> {
    let existed = match std::fs::read_to_string(path) {
        Ok(existing) if existing == text => return Ok("exists"),
        Ok(_) if !force => {
            return Err(AppErr::new(
                StatusCode::CONFLICT,
                format!(
                    "{} already exists with other content; nothing was overwritten, pass `--force`, run `service update`, or `service remove` first",
                    path.display()
                ),
            ));
        }
        Ok(_) => true,
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => return Err(io_failure(path)(error)),
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(io_failure(parent))?;
        }
    }
    let temporary = temp_path(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    let written = options.open(&temporary).and_then(|mut file| {
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(io_failure(path)(error));
    }
    if existed {
        if let Err(error) = std::fs::rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(io_failure(path)(error));
        }
        return Ok("updated");
    }
    let linked = std::fs::hard_link(&temporary, path);
    let removed = std::fs::remove_file(&temporary);
    linked.map_err(io_failure(path))?;
    removed.map_err(io_failure(&temporary))?;
    Ok("created")
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unit".to_owned());
    path.with_file_name(format!(".{name}.{}.tmp", std::process::id()))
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
pub(super) fn registered(scope: Scope, name: &str) -> Result<PathBuf, AppErr> {
    let path = unit_path(scope, name)?;
    if path.is_file() {
        return Ok(path);
    }
    Err(AppErr::new(
        StatusCode::NOT_FOUND,
        format!(
            "{} does not exist; register the service with `service add` or `setup --startup`",
            path.display()
        ),
    ))
}

pub(super) fn systemctl(scope: Scope, args: &[&str]) -> Result<String, AppErr> {
    let mut command = Command::new("systemctl");
    if scope == Scope::User {
        command.arg("--user");
    }
    command.args(args);
    let output = command
        .output()
        .map_err(|error| unavailable(&format!("cannot run systemctl: {error}")))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let prefix = if scope == Scope::User {
        "systemctl --user"
    } else {
        "systemctl"
    };
    Err(unavailable(&format!(
        "{prefix} {} failed ({}): {}",
        args.join(" "),
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// `systemctl show` 的 `Key=value` 行，按请求的属性顺序返回；未加载的 service 也有这些属性。
pub(super) fn properties(
    scope: Scope,
    name: &str,
    keys: &[&str],
) -> Result<Vec<(String, String)>, AppErr> {
    let unit = format!("{name}.service");
    let output = systemctl(scope, &["show", &unit, "--property", &keys.join(",")])?;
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

pub(super) fn home_dir() -> Result<PathBuf, AppErr> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| unavailable("HOME environment variable is not set"))
}

/// 文件属主的 uid。
#[cfg(unix)]
pub(super) fn owner(path: &Path) -> Result<u32, AppErr> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(path).map_err(io_failure(path))?.uid())
}

#[cfg(not(unix))]
pub(super) fn owner(_path: &Path) -> Result<u32, AppErr> {
    Err(unavailable(
        "file ownership lookup is only supported on Unix",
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

pub(super) fn unavailable(message: &str) -> AppErr {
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
