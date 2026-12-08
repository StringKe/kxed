//! `service` 命令组的跨平台后端分发与执行：Linux `systemd`（system/user）与 macOS `launchd`。

use super::display;
use super::launchd;
use super::service::{executable, parse_options, resolve_name, workdir};
use super::service_spec::{ServiceBackendKind, ServiceSpec};
use super::systemd::{self, io_failure, Scope};
use crate::app::cli::builtin::BuiltinOutcome;
use crate::AppErr;
use kxed_core::command::{usage_error, Output, ParsedArgs, Record, Table};
use std::path::PathBuf;

pub(super) fn preflight_mutate(user: bool) -> Result<(), AppErr> {
    match ServiceBackendKind::detect(user)? {
        ServiceBackendKind::Systemd(scope) => systemd::preflight(scope, true),
        ServiceBackendKind::Launchd => launchd::preflight(),
    }
}

pub(super) fn add(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    if args.has_flag("dry-run") {
        return super::dry_run::service_mutation(args, false);
    }
    let workdir = workdir(args)?;
    if !workdir.is_dir() {
        return Err(usage_error(format!(
            "{} is not a directory; create the layout with `setup --workdir {}` first",
            workdir.display(),
            workdir.display()
        )));
    }
    let options = parse_options(args, workdir, None)?;
    preflight_mutate(options.scope == Scope::User)?;
    let binary = executable().map_err(io_failure("current executable"))?;
    let spec = ServiceSpec::from_options(&options, binary)?;
    let mut table = Table::new(["item", "path", "state"]);
    match register_service(&spec, options.force, true, false, &mut table) {
        Ok(()) => {
            if let Some(hint) = options.scope.linger_hint() {
                if cfg!(target_os = "linux") {
                    table = table.note(hint);
                }
            }
            Ok(BuiltinOutcome::ok(table))
        }
        Err(error) if table.rows().is_empty() => Err(error),
        Err(error) => Ok(BuiltinOutcome::ok(Output::from(table).interrupted(error))),
    }
}

pub(super) fn update(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    if args.has_flag("dry-run") {
        return super::dry_run::service_mutation(args, true);
    }
    let workdir = workdir(args)?;
    if !workdir.is_dir() {
        return Err(usage_error(format!(
            "{} is not a directory",
            workdir.display()
        )));
    }
    let options = parse_options(args, workdir, Some(true))?;
    let backend = ServiceBackendKind::detect(options.scope == Scope::User)?;
    match backend {
        ServiceBackendKind::Systemd(scope) => {
            systemd::preflight(scope, true)?;
            systemd::registered(scope, &options.name)?;
        }
        ServiceBackendKind::Launchd => {
            launchd::preflight()?;
            launchd::registered(&options.name)?;
        }
    }
    let binary = executable().map_err(io_failure("current executable"))?;
    let spec = ServiceSpec::from_options(&options, binary)?;
    let mut ignored = Table::new(["item", "path", "state"]);
    register_service(&spec, true, true, true, &mut ignored)?;
    status_for(&options.name, options.scope == Scope::User).map(BuiltinOutcome::ok)
}

pub(super) fn register_service(
    spec: &ServiceSpec,
    force: bool,
    start: bool,
    restart_if_active: bool,
    table: &mut Table,
) -> Result<(), AppErr> {
    match ServiceBackendKind::detect(spec.scope == Scope::User)? {
        ServiceBackendKind::Systemd(scope) => {
            let path = systemd::unit_path(scope, &spec.name)?;
            let unit_text = spec.render_systemd()?;
            table.push((
                "unit",
                display(&path),
                systemd::place_unit(&path, &unit_text, force)?,
            ));
            systemd::systemctl(scope, &["daemon-reload"])?;
            let unit = format!("{}.service", spec.name);
            if !start {
                table.push(("service", unit, "reloaded"));
                return Ok(());
            }
            if restart_if_active
                && systemd::systemctl(scope, &["is-active", "--quiet", &unit]).is_ok()
            {
                systemd::systemctl(scope, &["enable", &unit])?;
                systemd::systemctl(scope, &["restart", &unit])?;
                table.push(("service", unit, "restarted"));
            } else {
                systemd::systemctl(scope, &["enable", "--now", &unit])?;
                table.push(("service", unit, "enabled"));
            }
            Ok(())
        }
        ServiceBackendKind::Launchd => {
            let path = launchd::plist_path(&spec.name)?;
            let plist_text = spec.render_launchd()?;
            table.push((
                "unit",
                display(&path),
                launchd::install_plist(&path, &plist_text, force)?,
            ));
            let label = launchd::label_of(&spec.name);
            if !start {
                table.push(("service", label, "staged"));
                return Ok(());
            }
            let was_loaded = launchd::print_state(&spec.name)?.loaded;
            launchd::bootout_if_loaded(&spec.name)?;
            launchd::bootstrap(&path)?;
            let _ = launchd::enable(&spec.name);
            if restart_if_active && was_loaded {
                launchd::kickstart(&spec.name, true)?;
                table.push(("service", label, "restarted"));
            } else {
                table.push(("service", label, "enabled"));
            }
            Ok(())
        }
    }
}

pub(super) fn start(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    lifecycle(args, LifecycleAction::Start)
}

pub(super) fn stop(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    lifecycle(args, LifecycleAction::Stop)
}

pub(super) fn restart(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    lifecycle(args, LifecycleAction::Restart)
}

pub(super) fn enable(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    lifecycle(args, LifecycleAction::Enable)
}

pub(super) fn disable(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    lifecycle(args, LifecycleAction::Disable)
}

#[derive(Clone, Copy)]
pub(super) enum LifecycleAction {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

fn lifecycle(args: &ParsedArgs, action: LifecycleAction) -> Result<BuiltinOutcome, AppErr> {
    if args.has_flag("dry-run") {
        return super::dry_run::service_lifecycle(args, action);
    }
    let name = resolve_name(args)?;
    let user = args.has_flag("user");
    match ServiceBackendKind::detect(user)? {
        ServiceBackendKind::Systemd(scope) => {
            systemd::preflight(scope, true)?;
            systemd::registered(scope, &name)?;
            let unit = format!("{name}.service");
            let verbs: &[&str] = match action {
                LifecycleAction::Start => &["start"],
                LifecycleAction::Stop => &["stop"],
                LifecycleAction::Restart => &["restart"],
                LifecycleAction::Enable => &["enable", "--now"],
                LifecycleAction::Disable => &["disable", "--now"],
            };
            let mut argv = verbs.to_vec();
            argv.push(&unit);
            systemd::systemctl(scope, &argv)?;
        }
        ServiceBackendKind::Launchd => {
            launchd::preflight()?;
            let path = launchd::registered(&name)?;
            match action {
                LifecycleAction::Start => {
                    if launchd::print_state(&name)?.loaded {
                        launchd::kickstart(&name, false)?;
                    } else {
                        launchd::bootstrap(&path)?;
                    }
                }
                LifecycleAction::Stop => {
                    launchd::bootout_if_loaded(&name)?;
                }
                LifecycleAction::Restart => {
                    if launchd::print_state(&name)?.loaded {
                        launchd::kickstart(&name, true)?;
                    } else {
                        launchd::bootstrap(&path)?;
                    }
                }
                LifecycleAction::Enable => {
                    launchd::enable(&name)?;
                    if !launchd::print_state(&name)?.loaded {
                        launchd::bootstrap(&path)?;
                    }
                }
                LifecycleAction::Disable => {
                    launchd::disable(&name)?;
                    launchd::bootout_if_loaded(&name)?;
                }
            }
        }
    }
    status_for(&name, user).map(BuiltinOutcome::ok)
}

pub(super) fn status(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let name = resolve_name(args)?;
    status_for(&name, args.has_flag("user")).map(BuiltinOutcome::ok)
}

const SYSTEMD_PROPERTIES: [(&str, &str); 7] = [
    ("LoadState", "load_state"),
    ("UnitFileState", "enabled"),
    ("ActiveState", "active_state"),
    ("SubState", "sub_state"),
    ("MainPID", "main_pid"),
    ("ActiveEnterTimestamp", "active_since"),
    ("WorkingDirectory", "working_directory"),
];

pub(super) fn status_for(name: &str, user: bool) -> Result<Record, AppErr> {
    match ServiceBackendKind::detect(user)? {
        ServiceBackendKind::Systemd(scope) => {
            systemd::preflight(scope, false)?;
            let keys = SYSTEMD_PROPERTIES.map(|(property, _)| property);
            let values = systemd::properties(scope, name, &keys)?;
            let mut record = Record::new()
                .field("service", format!("{name}.service"))
                .field("backend", scope.backend_name())
                .field("unit", display(&systemd::unit_path(scope, name)?));
            for ((_, key), (_, value)) in SYSTEMD_PROPERTIES.iter().zip(values) {
                record = record.field(key, value);
            }
            record = record.note(scope.logs_hint(name));
            if let Some(hint) = scope.linger_hint() {
                record = record.note(hint);
            }
            Ok(record)
        }
        ServiceBackendKind::Launchd => {
            launchd::preflight()?;
            let path = launchd::plist_path(name)?;
            let exists = path.is_file();
            let state = launchd::print_state(name)?;
            let load_state = if state.loaded {
                "loaded"
            } else if exists {
                "unloaded"
            } else {
                "not-found"
            };
            let active_state = if state.state == "running" {
                "active"
            } else {
                "inactive"
            };
            let sub_state = if state.state.is_empty() {
                "stopped".to_owned()
            } else {
                state.state.clone()
            };
            let log_dir = if state.working_directory.is_empty() {
                format!("<workdir>/logs/{name}.err.log")
            } else {
                format!("{}/logs/{name}.err.log", state.working_directory)
            };
            Ok(Record::new()
                .field("service", launchd::label_of(name))
                .field("backend", "launchd")
                .field("unit", display(&path))
                .field("load_state", load_state)
                .field("enabled", if exists { "enabled" } else { "not-registered" })
                .field("active_state", active_state)
                .field("sub_state", sub_state)
                .field("main_pid", state.pid)
                .field("active_since", "")
                .field("working_directory", state.working_directory)
                .note(format!("logs: tail -f {log_dir}")))
        }
    }
}

pub(super) fn remove(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    if args.has_flag("dry-run") {
        return super::dry_run::service_remove(args);
    }
    let name = resolve_name(args)?;
    let (service, backend, unit, removed) = remove_service(&name, args.has_flag("user"))?;
    let record = Record::new()
        .field("service", service)
        .field("backend", backend)
        .field("unit", display(&unit))
        .field("removed", removed);
    Ok(BuiltinOutcome::ok(record))
}

pub(super) fn remove_service(
    name: &str,
    user: bool,
) -> Result<(String, &'static str, PathBuf, bool), AppErr> {
    match ServiceBackendKind::detect(user)? {
        ServiceBackendKind::Systemd(scope) => {
            systemd::preflight(scope, true)?;
            let path = systemd::unit_path(scope, name)?;
            let unit = format!("{name}.service");
            if path.is_file() {
                let _ = systemd::systemctl(scope, &["disable", "--now", &unit]);
            }
            let removed = systemd::unlink(&path)?;
            systemd::systemctl(scope, &["daemon-reload"])?;
            Ok((unit, scope.backend_name(), path, removed))
        }
        ServiceBackendKind::Launchd => {
            launchd::preflight()?;
            let path = launchd::plist_path(name)?;
            launchd::bootout_if_loaded(name)?;
            let removed = launchd::remove_plist(&path)?;
            Ok((launchd::label_of(name), "launchd", path, removed))
        }
    }
}
