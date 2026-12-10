//! `service` 命令组定义：注册、更新、预览、启停、状态与前台守护；具体后端执行在 [`super::service_ops`]。

use super::service_ops;
use super::service_spec::{ServiceOptions, ServiceSpec};
use super::systemd::{self, io_failure, Scope};
use super::unit::{is_plain_name, is_plain_path};
use crate::app::cli::builtin::{flag, optional, ready, Builtin};
use crate::AppErr;
use kxed_core::command::{usage_error, ArgKind, ArgSpec, CommandTier, ParsedArgs, Table};
use std::path::{Path, PathBuf};

pub(super) const WORKDIR: ArgSpec = optional(
    "workdir",
    ArgKind::Value,
    "Directory the service runs in; defaults to the current directory",
    "DIR",
);
pub(super) const NAME: ArgSpec = optional(
    "name",
    ArgKind::Value,
    "Service name; defaults to the binary file name",
    "NAME",
);
pub(super) const USER: ArgSpec = flag(
    "user",
    "Manage a per-user service (Linux systemd --user without root; macOS LaunchAgent)",
);
pub(super) const ENV_FILE: ArgSpec = optional(
    "env-file",
    ArgKind::Value,
    "Environment file loaded by the service (systemd EnvironmentFile / launchd EnvironmentVariables)",
    "FILE",
);
pub(super) const MEMORY_MAX: ArgSpec = optional(
    "memory-max",
    ArgKind::Value,
    "systemd MemoryMax limit (e.g. 512M, 2G)",
    "SIZE",
);
pub(super) const PRIVILEGED_PORTS: ArgSpec = flag(
    "privileged-ports",
    "Grant CAP_NET_BIND_SERVICE in Linux systemd system units so non-root services can bind ports 80/443",
);
pub(super) const FORCE: ArgSpec = flag(
    "force",
    "Atomically overwrite an existing unit or plist when its content differs",
);
pub(super) const DRY_RUN: ArgSpec = flag(
    "dry-run",
    "Preview planned file changes and daemon commands without modifying disk or calling systemctl/launchctl",
);
const FORMAT: ArgSpec = optional(
    "format",
    ArgKind::Value,
    "Target format to render: systemd or launchd (defaults to the current platform)",
    "FORMAT",
);

const OFFLINE: CommandTier = CommandTier::Offline;

pub(in crate::app::cli::builtin) const ADD: Builtin = Builtin {
    path: &["service", "add"],
    about: "Register this binary as a system/user daemon (Linux systemd or macOS launchd) and start it now",
    args: &[
        WORKDIR,
        NAME,
        USER,
        ENV_FILE,
        MEMORY_MAX,
        PRIVILEGED_PORTS,
        FORCE,
        DRY_RUN,
    ],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::add(&args)),
};
pub(in crate::app::cli::builtin) const UPDATE: Builtin = Builtin {
    path: &["service", "update"],
    about: "Atomically update an existing service unit or plist, reload the daemon manager and restart the service",
    args: &[
        WORKDIR,
        NAME,
        USER,
        ENV_FILE,
        MEMORY_MAX,
        PRIVILEGED_PORTS,
        DRY_RUN,
    ],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::update(&args)),
};
pub(in crate::app::cli::builtin) const SHOW: Builtin = Builtin {
    path: &["service", "show"],
    about: "Render the systemd unit or launchd plist to stdout without touching system files (no root required)",
    args: &[
        WORKDIR,
        NAME,
        USER,
        ENV_FILE,
        MEMORY_MAX,
        PRIVILEGED_PORTS,
        FORMAT,
    ],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(super::service_spec::show(&args)),
};
pub(in crate::app::cli::builtin) const START: Builtin = Builtin {
    path: &["service", "start"],
    about: "Start the registered service",
    args: &[NAME, USER, DRY_RUN],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::start(&args)),
};
pub(in crate::app::cli::builtin) const STOP: Builtin = Builtin {
    path: &["service", "stop"],
    about: "Stop the registered service gracefully via SIGTERM",
    args: &[NAME, USER, DRY_RUN],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::stop(&args)),
};
pub(in crate::app::cli::builtin) const RESTART: Builtin = Builtin {
    path: &["service", "restart"],
    about: "Restart the registered service to pick up a replaced binary or changed config",
    args: &[NAME, USER, DRY_RUN],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::restart(&args)),
};
pub(in crate::app::cli::builtin) const ENABLE: Builtin = Builtin {
    path: &["service", "enable"],
    about: "Start the registered service now and at boot or login",
    args: &[NAME, USER, DRY_RUN],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::enable(&args)),
};
pub(in crate::app::cli::builtin) const DISABLE: Builtin = Builtin {
    path: &["service", "disable"],
    about: "Stop the registered service and keep it from starting automatically",
    args: &[NAME, USER, DRY_RUN],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::disable(&args)),
};
pub(in crate::app::cli::builtin) const STATUS: Builtin = Builtin {
    path: &["service", "status"],
    about: "Show whether the service is registered, enabled and running",
    args: &[NAME, USER],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::status(&args)),
};
pub(in crate::app::cli::builtin) const REMOVE: Builtin = Builtin {
    path: &["service", "remove"],
    about: "Stop the service and remove its unit or plist; the working directory is kept",
    args: &[NAME, USER, DRY_RUN],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(service_ops::remove(&args)),
};

pub(super) fn preflight_register(user: bool) -> Result<(), AppErr> {
    service_ops::preflight_mutate(user)
}

/// `setup --startup` 与 `service add` 共用。
pub(super) fn register(workdir: &Path, args: &ParsedArgs, table: &mut Table) -> Result<(), AppErr> {
    let options = parse_options(args, workdir.to_path_buf(), None)?;
    let spec = ServiceSpec::from_options(
        &options,
        executable().map_err(io_failure("current executable"))?,
    )?;
    service_ops::register_service(&spec, options.force, true, false, table)
}

pub(super) fn parse_options(
    args: &ParsedArgs,
    workdir: PathBuf,
    force_override: Option<bool>,
) -> Result<ServiceOptions, AppErr> {
    let name = resolve_name(args)?;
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
    if let Some(limit) = memory_max.as_deref() {
        validate_unquoted("--memory-max", limit)?;
    }
    Ok(ServiceOptions {
        name,
        workdir,
        scope: Scope::from_user_flag(args.has_flag("user")),
        env_file,
        memory_max,
        allow_privileged_ports: args.has_flag("privileged-ports"),
        force: force_override.unwrap_or_else(|| args.has_flag("force")),
    })
}

pub(super) fn workdir(args: &ParsedArgs) -> Result<PathBuf, AppErr> {
    let current = std::env::current_dir().map_err(io_failure("current directory"))?;
    match args
        .value::<PathBuf>("workdir")
        .map_err(|error| usage_error(error.to_string()))?
    {
        Some(directory) => {
            std::path::absolute(current.join(directory)).map_err(io_failure("--workdir"))
        }
        None => Ok(current),
    }
}

pub(super) fn resolve_name(args: &ParsedArgs) -> Result<String, AppErr> {
    match args
        .value::<String>("name")
        .map_err(|error| usage_error(error.to_string()))?
    {
        Some(name) => {
            validate_service_name(&name)?;
            Ok(name)
        }
        None => default_name(),
    }
}

pub(super) fn default_name() -> Result<String, AppErr> {
    let binary = executable().map_err(io_failure("current executable"))?;
    let name = binary
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    validate_service_name(&name)?;
    Ok(name)
}

pub(super) fn validate_service_name(name: &str) -> Result<(), AppErr> {
    if is_plain_name(name) {
        return Ok(());
    }
    Err(usage_error(format!(
        "service name `{name}` may only contain ASCII letters, digits and . _ - + @ (no slashes)"
    )))
}

pub(super) fn validate_unquoted(what: &str, text: &str) -> Result<(), AppErr> {
    if is_plain_path(text) {
        return Ok(());
    }
    Err(usage_error(format!(
        "the {what} `{text}` goes into the systemd unit unquoted and may only contain ASCII letters, digits and / . _ - + @"
    )))
}

/// 经符号链接启动时保留链接路径，换版本只改链接；argv[0] 指向的不是当前 binary 时用 `current_exe`。
pub(super) fn executable() -> std::io::Result<PathBuf> {
    let current = std::env::current_exe()?;
    let invoked = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .filter(|path| path.components().count() > 1);
    if let Some(invoked) = invoked {
        let invoked = std::path::absolute(invoked)?;
        let identity = systemd::file_identity;
        if identity(&invoked).is_some() && identity(&invoked) == identity(&current) {
            return Ok(invoked);
        }
    }
    Ok(current)
}
