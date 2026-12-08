//! 单文件自部署：`install`（原子安装/升级二进制、初始化目录与 `.env`、注册并重载守护服务）与 `uninstall`（卸载服务与二进制、保留工作目录）。

use super::dry_run;
use super::service::{
    resolve_name, DRY_RUN, ENV_FILE, FORCE, MEMORY_MAX, NAME, PRIVILEGED_PORTS, USER, WORKDIR,
};
use super::service_ops;
use super::service_spec::{ServiceOptions, ServiceSpec};
use super::systemd::{file_identity, home_dir, io_failure, unlink, Scope};
use super::{create_layout, display};
use crate::app::cli::builtin::{flag, optional, ready, Builtin, BuiltinOutcome};
use crate::{App, AppErr};
use kxed_core::command::{
    usage_error, ArgKind, ArgSpec, CommandTier, Output, ParsedArgs, Record, Table,
};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const BIN_DIR: ArgSpec = optional(
    "bin-dir",
    ArgKind::Value,
    "Directory to install the binary into (default: /opt/<name>/bin for Linux system, ~/.local/bin for --user or macOS)",
    "DIR",
);
const NO_START: ArgSpec = flag(
    "no-start",
    "Install binary, layout and unit/plist, and reload daemon manager without starting the service",
);
const WAIT: ArgSpec = flag(
    "wait",
    "Wait briefly after starting or restarting until the service reports active",
);

pub(in crate::app::cli::builtin) const INSTALL: Builtin = Builtin {
    path: &["install"],
    about: "Self-deploy this binary: atomically install/upgrade the executable, initialize the workdir layout and register the system/user daemon",
    args: &[
        NAME,
        WORKDIR,
        BIN_DIR,
        USER,
        ENV_FILE,
        MEMORY_MAX,
        PRIVILEGED_PORTS,
        NO_START,
        FORCE,
        WAIT,
        DRY_RUN,
    ],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: |app, args| ready(install(&app, &args)),
};

pub(in crate::app::cli::builtin) const UNINSTALL: Builtin = Builtin {
    path: &["uninstall"],
    about: "Stop and remove the daemon service and installed binary; the working directory and data are kept",
    args: &[NAME, BIN_DIR, USER, DRY_RUN],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: |_, args| ready(uninstall(&args)),
};

pub(super) fn default_paths(name: &str, user: bool) -> Result<(PathBuf, PathBuf), AppErr> {
    if cfg!(target_os = "linux") && !user {
        Ok((
            PathBuf::from(format!("/opt/{name}/bin")),
            PathBuf::from(format!("/var/lib/{name}")),
        ))
    } else {
        let home = home_dir()?;
        Ok((
            home.join(".local/bin"),
            home.join(".local/share").join(name),
        ))
    }
}

pub(super) fn resolve_dir_arg(
    args: &ParsedArgs,
    arg_name: &'static str,
    fallback: PathBuf,
) -> Result<PathBuf, AppErr> {
    match args
        .value::<PathBuf>(arg_name)
        .map_err(|error| usage_error(error.to_string()))?
    {
        Some(path) => {
            let current = std::env::current_dir().map_err(io_failure("current directory"))?;
            std::path::absolute(current.join(path)).map_err(io_failure(arg_name))
        }
        None => Ok(fallback),
    }
}

fn install(app: &App, args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    if args.has_flag("dry-run") {
        return dry_run::install(app, args);
    }
    let name = resolve_name(args)?;
    let user = args.has_flag("user");
    let no_start = args.has_flag("no-start");
    let wait = args.has_flag("wait");
    service_ops::preflight_mutate(user)?;

    let (default_bin, default_work) = default_paths(&name, user)?;
    let bin_dir = resolve_dir_arg(args, "bin-dir", default_bin)?;
    let workdir = resolve_dir_arg(args, "workdir", default_work)?;
    let source = std::env::current_exe().map_err(io_failure("current executable"))?;

    let mut table = Table::new(["item", "path", "state"]);
    let (target_binary, binary_changed) =
        stage_install_files(app, &source, &bin_dir, &workdir, &name, &mut table)?;

    let env_file = match args
        .value::<PathBuf>("env-file")
        .map_err(|error| usage_error(error.to_string()))?
    {
        Some(path) => {
            let current = std::env::current_dir().map_err(io_failure("current directory"))?;
            Some(std::path::absolute(current.join(path)).map_err(io_failure("--env-file"))?)
        }
        None => None,
    };
    let memory_max = args
        .value::<String>("memory-max")
        .map_err(|error| usage_error(error.to_string()))?;
    let options = ServiceOptions {
        name: name.clone(),
        workdir: workdir.clone(),
        scope: Scope::from_user_flag(user),
        env_file,
        memory_max,
        allow_privileged_ports: args.has_flag("privileged-ports"),
        force: args.has_flag("force") || binary_changed,
    };
    let spec = ServiceSpec::from_options(&options, target_binary)?;
    match service_ops::register_service(&spec, options.force, !no_start, true, &mut table) {
        Ok(()) => {
            if wait && !no_start {
                wait_until_active(&name, user, Duration::from_secs(10));
            }
            if let Some(hint) = options.scope.linger_hint() {
                if cfg!(target_os = "linux") {
                    table = table.note(hint);
                }
            }
            Ok(BuiltinOutcome::ok(table))
        }
        Err(error) => Ok(BuiltinOutcome::ok(Output::from(table).interrupted(error))),
    }
}

/// 安装二进制 + `.prev` 备份 + 初始化工作目录与带随机密钥的 `.env`（供单测在临时目录直测）。
pub(super) fn stage_install_files(
    app: &App,
    source: &Path,
    bin_dir: &Path,
    workdir: &Path,
    name: &str,
    table: &mut Table,
) -> Result<(PathBuf, bool), AppErr> {
    let target = bin_dir.join(name);
    let state = install_binary(source, &target, table)?;
    create_layout(app, workdir, true, table)?;
    Ok((target, state != "exists"))
}

pub(super) fn install_binary(
    source: &Path,
    target: &Path,
    table: &mut Table,
) -> Result<&'static str, AppErr> {
    if target.exists() {
        let same_inode =
            file_identity(source).is_some() && file_identity(source) == file_identity(target);
        if same_inode || files_identical(source, target)? {
            table.push(("binary", display(target), "exists"));
            return Ok("exists");
        }
        let backup = prev_path(target);
        let backup_state = if backup.exists() {
            "updated"
        } else {
            "created"
        };
        atomic_copy_executable(target, &backup)?;
        table.push(("backup", display(&backup), backup_state));
        atomic_copy_executable(source, target)?;
        table.push(("binary", display(target), "updated"));
        return Ok("updated");
    }
    atomic_copy_executable(source, target)?;
    table.push(("binary", display(target), "created"));
    Ok("created")
}

pub(super) fn prev_path(binary: &Path) -> PathBuf {
    let name = binary
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "app".to_owned());
    binary.with_file_name(format!("{name}.prev"))
}

fn atomic_copy_executable(source: &Path, target: &Path) -> Result<(), AppErr> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(io_failure(parent))?;
        }
    }
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "app".to_owned());
    let temporary = target.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let copy_result = std::fs::copy(source, &temporary).and_then(|_| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755))?;
        }
        let file = std::fs::File::open(&temporary)?;
        file.sync_all()?;
        std::fs::rename(&temporary, target)
    });
    if let Err(error) = copy_result {
        let _ = std::fs::remove_file(&temporary);
        return Err(io_failure(target)(error));
    }
    Ok(())
}

pub(super) fn files_identical(left: &Path, right: &Path) -> Result<bool, AppErr> {
    let left_meta = std::fs::metadata(left).map_err(io_failure(left))?;
    let right_meta = std::fs::metadata(right).map_err(io_failure(right))?;
    if left_meta.len() != right_meta.len() {
        return Ok(false);
    }
    Ok(file_hash(left)? == file_hash(right)?)
}

fn file_hash(path: &Path) -> Result<blake3::Hash, AppErr> {
    let mut file = std::fs::File::open(path).map_err(io_failure(path))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf).map_err(io_failure(path))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hasher.finalize())
}

fn wait_until_active(name: &str, user: bool, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(record) = service_ops::status_for(name, user) {
            let active = record.to_json()["active_state"]
                .as_str()
                .is_some_and(|state| state == "active");
            if active {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn uninstall(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    if args.has_flag("dry-run") {
        return dry_run::uninstall(args);
    }
    let name = resolve_name(args)?;
    let user = args.has_flag("user");
    let (default_bin, default_work) = default_paths(&name, user)?;
    let bin_dir = resolve_dir_arg(args, "bin-dir", default_bin)?;

    let (service, _backend, unit, removed_service) = service_ops::remove_service(&name, user)?;
    let binary = bin_dir.join(&name);
    let prev = prev_path(&binary);
    let removed_binary = unlink(&binary)?;
    let _ = unlink(&prev)?;
    let record = Record::new()
        .field("service", service)
        .field("unit", display(&unit))
        .field("binary", display(&binary))
        .field("removed_service", removed_service)
        .field("removed_binary", removed_binary)
        .field("workdir_kept", display(&default_work));
    Ok(BuiltinOutcome::ok(record))
}
