//! 部署与守护命令的 `--dry-run` 只读规划器：不写磁盘、不调用 `systemctl`/`launchctl`，免 root 预演变更与待执行命令。

use super::install::{self, default_paths, prev_path, resolve_dir_arg};
use super::launchd;
use super::service::{self, resolve_name};
use super::service_ops::LifecycleAction;
use super::service_spec::{ServiceBackendKind, ServiceSpec};
use super::systemd::{self, Scope, file_identity, io_failure};
use super::{config_error, display};
use crate::app::cli::builtin::BuiltinOutcome;
use crate::{App, AppErr};
use kxed_core::command::{Output, ParsedArgs, Record, Table, usage_error};
use kxed_core::http::StatusCode;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const DRY_RUN_NOTE: &str = "dry-run: no files were modified and no daemon commands were executed";

#[derive(Clone, Copy)]
pub(super) struct PlanFlags(pub(super) bool, pub(super) bool, pub(super) bool);

pub(super) fn setup(app: &App, args: &ParsedArgs, startup: bool) -> Result<Output, AppErr> {
    let workdir = service::workdir(args)?;
    let mut table = Table::new(["item", "path", "state"]);
    plan_layout(app, &workdir, &mut table)?;
    if startup {
        let options = service::parse_options(args, workdir, None)?;
        let binary = service::executable().map_err(io_failure("current executable"))?;
        let spec = ServiceSpec::from_options(&options, binary)?;
        let flags = PlanFlags(options.force, true, false);
        plan_service_registration(&spec, flags, &mut table)?;
    }
    Ok(table.note(DRY_RUN_NOTE).into())
}

pub(super) fn install(app: &App, args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let name = resolve_name(args)?;
    let user = args.has_flag("user");
    let (default_bin, default_work) = default_paths(&name, user)?;
    let bin_dir = resolve_dir_arg(args, "bin-dir", default_bin)?;
    let workdir = resolve_dir_arg(args, "workdir", default_work)?;
    let source = std::env::current_exe().map_err(io_failure("current executable"))?;

    let mut table = Table::new(["item", "path", "state"]);
    let (target_binary, binary_changed) =
        plan_install_files(app, &source, &bin_dir, &workdir, &name, &mut table)?;
    let force = args.has_flag("force") || binary_changed;
    let options = service::parse_options(args, workdir, Some(force))?;
    let spec = ServiceSpec::from_options(&options, target_binary)?;
    let flags = PlanFlags(options.force, !args.has_flag("no-start"), true);
    plan_service_registration(&spec, flags, &mut table)?;
    Ok(BuiltinOutcome::ok(table.note(DRY_RUN_NOTE)))
}

pub(super) fn uninstall(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let name = resolve_name(args)?;
    let user = args.has_flag("user");
    let (default_bin, _) = default_paths(&name, user)?;
    let bin_dir = resolve_dir_arg(args, "bin-dir", default_bin)?;
    let (service, _, unit_path) = service_target(ServiceBackendKind::detect(user)?, &name)?;
    let record = plan_uninstall_record(service, &unit_path, &bin_dir.join(&name));
    Ok(BuiltinOutcome::ok(record))
}

pub(super) fn service_mutation(
    args: &ParsedArgs,
    is_update: bool,
) -> Result<BuiltinOutcome, AppErr> {
    let workdir = service::workdir(args)?;
    if !workdir.is_dir() {
        let dir = workdir.display();
        let msg = if is_update {
            format!("{dir} is not a directory")
        } else {
            format!(
                "{dir} is not a directory; create the layout with `setup --workdir {dir}` first"
            )
        };
        return Err(usage_error(msg));
    }
    let options = service::parse_options(args, workdir, is_update.then_some(true))?;
    if is_update {
        let backend = ServiceBackendKind::detect(options.scope == Scope::User)?;
        let (_, _, unit_path) = service_target(backend, &options.name)?;
        if !unit_path.is_file() {
            let msg = format!(
                "{} does not exist; register the service with `service add` or `setup --startup`",
                unit_path.display()
            );
            return Err(AppErr::new(StatusCode::NOT_FOUND, msg));
        }
    }
    let binary = service::executable().map_err(io_failure("current executable"))?;
    let spec = ServiceSpec::from_options(&options, binary)?;
    let mut table = Table::new(["item", "path", "state"]);
    let flags = PlanFlags(options.force, true, is_update);
    plan_service_registration(&spec, flags, &mut table)?;
    Ok(BuiltinOutcome::ok(table.note(DRY_RUN_NOTE)))
}

pub(super) fn service_remove(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let name = resolve_name(args)?;
    let backend = ServiceBackendKind::detect(args.has_flag("user"))?;
    let (service, _, unit_path) = service_target(backend, &name)?;
    Ok(BuiltinOutcome::ok(plan_remove_record(service, &unit_path)))
}

pub(super) fn service_lifecycle(
    args: &ParsedArgs,
    action: LifecycleAction,
) -> Result<BuiltinOutcome, AppErr> {
    let name = resolve_name(args)?;
    let backend = ServiceBackendKind::detect(args.has_flag("user"))?;
    let (service, backend_name, unit_path) = service_target(backend, &name)?;
    let would_run = planned_lifecycle_command(backend, &name, &unit_path, action);
    let record = Record::new()
        .field("dry_run", true)
        .field("service", service)
        .field("backend", backend_name)
        .field("unit", display(&unit_path))
        .field("registered", unit_path.is_file())
        .field("would_run", would_run)
        .note(DRY_RUN_NOTE);
    Ok(BuiltinOutcome::ok(record))
}

pub(super) fn plan_install_files(
    app: &App,
    source: &Path,
    bin_dir: &Path,
    workdir: &Path,
    name: &str,
    table: &mut Table,
) -> Result<(PathBuf, bool), AppErr> {
    let target = bin_dir.join(name);
    let binary_changed = plan_binary(source, &target, table)?;
    plan_layout(app, workdir, table)?;
    Ok((target, binary_changed))
}

fn plan_binary(source: &Path, target: &Path, table: &mut Table) -> Result<bool, AppErr> {
    match std::fs::metadata(target) {
        Ok(meta) if meta.is_dir() => Err(AppErr::conflict(format!(
            "{} exists and is a directory",
            target.display()
        ))),
        Ok(_) => {
            let same =
                file_identity(source).is_some() && file_identity(source) == file_identity(target);
            if same || install::files_identical(source, target)? {
                table.push(("binary", display(target), "unchanged"));
                return Ok(false);
            }
            table.push(("binary", display(target), "would_upgrade"));
            table.push(("backup", display(&prev_path(target)), "would_backup"));
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            table.push(("binary", display(target), "would_install"));
            Ok(true)
        }
        Err(error) => Err(io_failure(target)(error)),
    }
}

fn plan_layout(app: &App, workdir: &Path, table: &mut Table) -> Result<(), AppErr> {
    let layout = app.loader().layout(workdir).map_err(config_error)?;
    let env_dir = layout
        .config_dir
        .join("environments")
        .join(&layout.environment);
    let (data, logs, dotenv) = (
        workdir.join("data"),
        workdir.join("logs"),
        layout.root.join(".env"),
    );
    for (item, path) in [
        ("workdir", workdir),
        ("config", layout.config_dir.as_path()),
        ("environment", env_dir.as_path()),
        ("data", data.as_path()),
        ("logs", logs.as_path()),
    ] {
        table.push((item, display(path), plan_directory(path)?));
    }
    let state = if dotenv.exists() {
        "exists"
    } else {
        "would_create"
    };
    table.push(("dotenv", display(&dotenv), state));
    Ok(())
}

fn plan_directory(path: &Path) -> Result<&'static str, AppErr> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => Ok("exists"),
        Ok(_) => Err(AppErr::conflict(format!(
            "{} exists and is not a directory",
            path.display()
        ))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok("would_create"),
        Err(error) => Err(io_failure(path)(error)),
    }
}

fn plan_service_registration(
    spec: &ServiceSpec,
    flags: PlanFlags,
    table: &mut Table,
) -> Result<(), AppErr> {
    let backend = ServiceBackendKind::detect(spec.scope == Scope::User)?;
    let (label, _, unit_path) = service_target(backend, &spec.name)?;
    let rendered = match backend {
        ServiceBackendKind::Systemd(_) => spec.render_systemd()?,
        ServiceBackendKind::Launchd => spec.render_launchd()?,
    };
    plan_unit_and_service(&unit_path, &rendered, &label, flags, table)
}

pub(super) fn plan_unit_and_service(
    unit_path: &Path,
    rendered: &str,
    service_label: &str,
    flags: PlanFlags,
    table: &mut Table,
) -> Result<(), AppErr> {
    let PlanFlags(force, start, restart_if_active) = flags;
    let unit_state = plan_unit_state(unit_path, rendered, force)?;
    let service_state = match (start, restart_if_active && unit_path.is_file()) {
        (false, _) => "would_reload",
        (true, true) => "would_reload_restart",
        (true, false) => "would_enable_start",
    };
    table.push(("unit", display(unit_path), unit_state));
    table.push(("service", service_label.to_owned(), service_state));
    Ok(())
}

pub(super) fn plan_unit_state(
    path: &Path,
    rendered: &str,
    force: bool,
) -> Result<&'static str, AppErr> {
    match std::fs::read_to_string(path) {
        Ok(existing) if existing == rendered => Ok("unchanged"),
        Ok(_) if force => Ok("would_update"),
        Ok(_) => Ok("conflict"),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok("would_create"),
        Err(error) => Err(io_failure(path)(error)),
    }
}

pub(super) fn plan_uninstall_record(service: String, unit_path: &Path, binary: &Path) -> Record {
    let unit_exists = unit_path.is_file();
    Record::new()
        .field("dry_run", true)
        .field("service", service)
        .field("unit", display(unit_path))
        .field("binary", display(binary))
        .field("would_remove_service", unit_exists)
        .field("would_remove_unit", unit_exists)
        .field("would_remove_binary", binary.exists())
        .field("would_remove_backup", prev_path(binary).exists())
        .field("workdir_kept", true)
        .note(DRY_RUN_NOTE)
}

pub(super) fn plan_remove_record(service: String, unit_path: &Path) -> Record {
    let exists = unit_path.is_file();
    Record::new()
        .field("dry_run", true)
        .field("service", service)
        .field("unit", display(unit_path))
        .field("would_disable_stop", exists)
        .field("would_remove_unit", exists)
        .field("workdir_kept", true)
        .note(DRY_RUN_NOTE)
}

fn service_target(
    backend: ServiceBackendKind,
    name: &str,
) -> Result<(String, &'static str, PathBuf), AppErr> {
    match backend {
        ServiceBackendKind::Systemd(scope) => Ok((
            format!("{name}.service"),
            scope.backend_name(),
            systemd::unit_path(scope, name)?,
        )),
        ServiceBackendKind::Launchd => Ok((
            launchd::label_of(name),
            "launchd",
            launchd::plist_path(name)?,
        )),
    }
}

fn planned_lifecycle_command(
    backend: ServiceBackendKind,
    name: &str,
    unit_path: &Path,
    action: LifecycleAction,
) -> String {
    match backend {
        ServiceBackendKind::Systemd(scope) => {
            let prefix = match scope {
                Scope::User => "systemctl --user",
                Scope::System => "systemctl",
            };
            let verb = match action {
                LifecycleAction::Start => "start",
                LifecycleAction::Stop => "stop",
                LifecycleAction::Restart => "restart",
                LifecycleAction::Enable => "enable --now",
                LifecycleAction::Disable => "disable --now",
            };
            format!("{prefix} {verb} {name}.service")
        }
        ServiceBackendKind::Launchd => {
            let uid = launchd::current_uid().unwrap_or_else(|_| "$UID".to_owned());
            let domain = format!("gui/{uid}");
            let target = format!("{domain}/{}", launchd::label_of(name));
            let plist = display(unit_path);
            match action {
                LifecycleAction::Start => format!("launchctl bootstrap {domain} {plist}"),
                LifecycleAction::Stop => format!("launchctl bootout {target}"),
                LifecycleAction::Restart => format!("launchctl kickstart -k {target}"),
                LifecycleAction::Enable => {
                    format!("launchctl enable {target} && launchctl bootstrap {domain} {plist}")
                }
                LifecycleAction::Disable => {
                    format!("launchctl disable {target} && launchctl bootout {target}")
                }
            }
        }
    }
}
