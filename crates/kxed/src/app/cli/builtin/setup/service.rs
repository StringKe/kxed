//! `service` 命令组：把这个 binary 注册成 systemd service、启停与查看。service 名取 binary 文件名，一台机器上每个 binary 一个 service；unit 由 [`super::unit`] 渲染，与仓库的 EC2 unit 同一份模板。

use super::display;
use super::systemd::{self, io_failure};
use super::unit::{plain_path, ServiceUnit};
use crate::app::cli::builtin::{optional, ready, Builtin, BuiltinOutcome};
use crate::AppErr;
use kxed_core::command::{usage_error, ArgKind, CommandTier, Output, ParsedArgs, Record, Table};
use std::path::{Path, PathBuf};

const WORKDIR: kxed_core::command::ArgSpec = optional(
    "workdir",
    ArgKind::Value,
    "Directory the service runs in; defaults to the current directory",
    "DIR",
);

const OFFLINE: CommandTier = CommandTier::Offline;

pub(in crate::app::cli::builtin) const ADD: Builtin = Builtin {
    path: &["service", "add"],
    about: "Register this binary as a systemd service that starts at boot and start it now; an existing unit with other content is not overwritten (Linux, root)",
    args: &[WORKDIR],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, args| ready(add(&args)),
};
pub(in crate::app::cli::builtin) const REMOVE: Builtin = Builtin {
    path: &["service", "remove"],
    about: "Stop the systemd service of this binary and delete its unit; the working directory is kept (Linux, root)",
    args: &[],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, _| ready(remove()),
};
pub(in crate::app::cli::builtin) const ENABLE: Builtin = Builtin {
    path: &["service", "enable"],
    about: "Start the registered service now and at boot (Linux, root)",
    args: &[],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, _| ready(toggle(&["enable", "--now"])),
};
pub(in crate::app::cli::builtin) const DISABLE: Builtin = Builtin {
    path: &["service", "disable"],
    about: "Stop the registered service and keep it from starting at boot; it drains like any SIGTERM (Linux, root)",
    args: &[],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, _| ready(toggle(&["disable", "--now"])),
};
pub(in crate::app::cli::builtin) const RESTART: Builtin = Builtin {
    path: &["service", "restart"],
    about: "Restart the registered service to pick up a replaced binary or changed config; the old process drains first (Linux, root)",
    args: &[],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, _| ready(toggle(&["restart"])),
};
pub(in crate::app::cli::builtin) const STATUS: Builtin = Builtin {
    path: &["service", "status"],
    about:
        "Show whether the systemd service of this binary is registered, enabled and running (Linux)",
    args: &[],
    optional_values: &[],
    tier: OFFLINE,
    run: |_, _| ready(status().map(BuiltinOutcome::ok)),
};

fn add(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let workdir = workdir(args)?;
    if !workdir.is_dir() {
        return Err(usage_error(format!(
            "{} is not a directory; create the layout with `setup --workdir {}` first",
            workdir.display(),
            workdir.display()
        )));
    }
    systemd::preflight(true)?;
    let mut table = Table::new(["item", "path", "state"]);
    match register(&workdir, &mut table) {
        Ok(()) => Ok(BuiltinOutcome::ok(table)),
        Err(error) if table.rows().is_empty() => Err(error),
        Err(error) => Ok(BuiltinOutcome::ok(Output::from(table).interrupted(error))),
    }
}

/// `setup --startup` 与 `service add` 共用：写 unit、`daemon-reload`、`enable --now`，每一步成功才记一行。
pub(super) fn register(workdir: &Path, table: &mut Table) -> Result<(), AppErr> {
    let service = Service::of(workdir)?;
    let path = systemd::unit_path(&service.name);
    table.push((
        "unit",
        display(&path),
        systemd::place(&path, &service.unit(workdir))?,
    ));
    systemd::systemctl(&["daemon-reload"])?;
    systemd::systemctl(&["enable", "--now", &format!("{}.service", service.name)])?;
    table.push(("service", format!("{}.service", service.name), "enabled"));
    Ok(())
}

fn remove() -> Result<BuiltinOutcome, AppErr> {
    systemd::preflight(true)?;
    let name = name()?;
    let path = systemd::unit_path(&name);
    if path.is_file() {
        systemd::systemctl(&["disable", "--now", &format!("{name}.service")])?;
    }
    let removed = systemd::unlink(&path)?;
    systemd::systemctl(&["daemon-reload"])?;
    let record = Record::new()
        .field("service", format!("{name}.service"))
        .field("unit", display(&path))
        .field("removed", removed);
    Ok(BuiltinOutcome::ok(record))
}

/// 改变运行状态的命令回显 service 当前状态，不另加结果字段。
fn toggle(action: &[&str]) -> Result<BuiltinOutcome, AppErr> {
    systemd::preflight(true)?;
    let name = name()?;
    systemd::registered(&name)?;
    let unit = format!("{name}.service");
    let mut args = action.to_vec();
    args.push(&unit);
    systemd::systemctl(&args)?;
    status().map(BuiltinOutcome::ok)
}

const PROPERTIES: [(&str, &str); 7] = [
    ("LoadState", "load_state"),
    ("UnitFileState", "unit_file_state"),
    ("ActiveState", "active_state"),
    ("SubState", "sub_state"),
    ("MainPID", "main_pid"),
    ("ActiveEnterTimestamp", "active_since"),
    ("WorkingDirectory", "working_directory"),
];

fn status() -> Result<Record, AppErr> {
    systemd::preflight(false)?;
    let name = name()?;
    let keys = PROPERTIES.map(|(property, _)| property);
    let values = systemd::properties(&name, &keys)?;
    let mut record = Record::new()
        .field("service", format!("{name}.service"))
        .field("unit", display(&systemd::unit_path(&name)));
    for ((_, key), (_, value)) in PROPERTIES.iter().zip(values) {
        record = record.field(key, value);
    }
    Ok(record.note(format!("logs: journalctl -u {name}.service")))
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

struct Service {
    name: String,
    binary: String,
    user: Option<String>,
}

impl Service {
    /// 以工作目录属主的 uid 运行；目录属于 root（包括由 root 执行的 setup 新建）时按 root 运行。
    fn of(workdir: &Path) -> Result<Self, AppErr> {
        let binary = display(&executable().map_err(io_failure("current executable"))?);
        let name = name()?;
        let workdir_text = display(workdir);
        for (what, text) in [
            ("working directory", &workdir_text),
            ("binary path", &binary),
        ] {
            unquoted(what, text)?;
        }
        let uid = systemd::owner(workdir)?;
        let user = (uid != 0).then(|| uid.to_string());
        Ok(Self { name, binary, user })
    }

    fn unit(&self, workdir: &Path) -> String {
        let workdir = display(workdir);
        let under_home = workdir.starts_with("/home/") || workdir.starts_with("/root/");
        ServiceUnit {
            description: &self.name,
            user: self.user.as_deref(),
            group: None,
            state_directory: None,
            working_directory: &workdir,
            environment_file: None,
            checks: &[],
            binary: &self.binary,
            memory_max: None,
            protect_home: if under_home { "read-only" } else { "true" },
            writable: Some(&workdir),
        }
        .render()
    }
}

fn name() -> Result<String, AppErr> {
    let binary = executable().map_err(io_failure("current executable"))?;
    let name = binary
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    unquoted("binary name", &name)?;
    Ok(name)
}

fn unquoted(what: &str, text: &str) -> Result<(), AppErr> {
    if plain_path(text) {
        return Ok(());
    }
    Err(usage_error(format!("the {what} `{text}` goes into the systemd unit unquoted and may only contain ASCII letters, digits and / . _ - + @")))
}

/// 经符号链接启动时保留链接路径，换版本只改链接；argv[0] 指向的不是当前 binary 时用 `current_exe`。
fn executable() -> std::io::Result<PathBuf> {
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
