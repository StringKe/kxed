//! `setup`、`install`/`uninstall` 与 `service` 命令组：初始化工作目录布局、单文件自部署与跨平台守护服务管理。

mod dry_run;
#[cfg(test)]
mod dry_run_tests;
mod install;
#[cfg(test)]
mod install_tests;
pub(super) use kxed_cli_ops::{launchd, systemd, unit};
mod service;
mod service_ops;
mod service_spec;
mod supervisor;
#[cfg(test)]
mod supervisor_tests;
#[cfg(test)]
mod tests;

use super::{Builtin, BuiltinFuture, BuiltinOutcome, config_error, flag, optional, ready};
use crate::AppErr;
use crate::app::App;
use kxed_core::command::{ArgKind, CommandTier, Output, ParsedArgs, Table};
use kxed_core::http::StatusCode;
use std::io::{ErrorKind, Write};
use std::path::Path;
use systemd::io_failure;

pub(super) use install::{INSTALL, UNINSTALL};
pub(super) use service::{
    ADD as SERVICE_ADD, DISABLE as SERVICE_DISABLE, ENABLE as SERVICE_ENABLE,
    REMOVE as SERVICE_REMOVE, RESTART as SERVICE_RESTART, SHOW as SERVICE_SHOW,
    START as SERVICE_START, STATUS as SERVICE_STATUS, STOP as SERVICE_STOP,
    UPDATE as SERVICE_UPDATE,
};
pub(super) use supervisor::RUN as SERVICE_RUN;

pub(super) const SETUP: Builtin = Builtin {
    path: &["setup"],
    about: "Create the config, environment, data and logs directories and the .env under the working directory; existing files are kept",
    args: &[
        optional(
            "workdir",
            ArgKind::Value,
            "Directory to set up and run the service in; defaults to the current directory",
            "DIR",
        ),
        flag(
            "startup",
            "Also run `service add`: register a system/user daemon (Linux systemd or macOS launchd) and start it now",
        ),
        flag(
            "keygen",
            "Generate a random 64-byte base64 app key and print KXED__APP__KEY=... ready for .env",
        ),
        service::NAME,
        service::USER,
        service::ENV_FILE,
        service::MEMORY_MAX,
        service::PRIVILEGED_PORTS,
        service::FORCE,
        service::DRY_RUN,
    ],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_setup,
};

fn run_setup(app: App, args: ParsedArgs) -> BuiltinFuture {
    ready(setup(&app, &args).map(BuiltinOutcome::ok))
}

fn setup(app: &App, args: &ParsedArgs) -> Result<Output, AppErr> {
    let startup = args.has_flag("startup");
    let dry_run = args.has_flag("dry-run");
    if args.has_flag("keygen") {
        if startup {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "`setup --keygen` cannot be combined with `--startup`",
            ));
        }
        if dry_run {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "`setup --keygen` cannot be combined with `--dry-run`",
            ));
        }
        let key = kxed_core::crypto::AppKey::generate_base64()
            .map_err(|error| AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
        return Ok(Output::text(format!("KXED__APP__KEY={key}")));
    }
    if dry_run {
        return dry_run::setup(app, args, startup);
    }
    let workdir = service::workdir(args)?;
    let user = args.has_flag("user");
    if startup {
        service::preflight_register(user)?;
    }
    let mut table = Table::new(["item", "path", "state"]);
    create_layout(app, &workdir, false, &mut table)?;
    if !startup {
        return Ok(table.into());
    }
    Ok(match service::register(&workdir, args, &mut table) {
        Ok(()) => {
            if user
                && cfg!(target_os = "linux")
                && let Some(hint) = systemd::Scope::User.linger_hint()
            {
                table = table.note(hint);
            }
            table.into()
        }
        Err(error) => Output::from(table).interrupted(error),
    })
}

pub(super) fn create_layout(
    app: &App,
    workdir: &Path,
    generate_app_key: bool,
    table: &mut Table,
) -> Result<(), AppErr> {
    let layout = app.loader().layout(workdir).map_err(config_error)?;
    let environment = layout
        .config_dir
        .join("environments")
        .join(&layout.environment);
    let data = workdir.join("data");
    let logs = workdir.join("logs");
    let dotenv = layout.root.join(".env");
    for (item, path) in [
        ("workdir", workdir),
        ("config", layout.config_dir.as_path()),
        ("environment", environment.as_path()),
        ("data", data.as_path()),
        ("logs", logs.as_path()),
    ] {
        table.push((item, display(path), directory(path)?));
    }
    let state = if dotenv.exists() {
        "exists"
    } else {
        let mut content = format!("KXED_ENV={}\n", layout.environment);
        if generate_app_key {
            let key = kxed_core::crypto::AppKey::generate_base64().map_err(|error| {
                AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            })?;
            content.push_str(&format!("KXED__APP__KEY={key}\n"));
        }
        new_file(&dotenv, &content)?
    };
    table.push(("dotenv", display(&dotenv), state));
    Ok(())
}

fn directory(path: &Path) -> Result<&'static str, AppErr> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => Ok("exists"),
        Ok(_) => Err(AppErr::new(
            StatusCode::CONFLICT,
            format!("{} exists and is not a directory", path.display()),
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            std::fs::create_dir_all(path).map_err(io_failure(path))?;
            Ok("created")
        }
        Err(error) => Err(io_failure(path)(error)),
    }
}

fn new_file(path: &Path, content: &str) -> Result<&'static str, AppErr> {
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => {
            file.write_all(content.as_bytes())
                .map_err(io_failure(path))?;
            Ok("created")
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok("exists"),
        Err(error) => Err(io_failure(path)(error)),
    }
}

pub(super) fn display(path: &Path) -> String {
    path.display().to_string()
}
