//! `setup`：在工作目录下建好配置、环境与数据目录，写下选定环境的 `.env`，已有的目录和文件一律不动；
//! `--startup` 再经 `service add` 的同一路径注册 systemd service。

mod service;
mod systemd;
#[cfg(test)]
mod tests;
mod unit;

use super::{config_error, flag, optional, ready, Builtin, BuiltinFuture, BuiltinOutcome};
use crate::app::App;
use crate::AppErr;
use axum::http::StatusCode;
use kxed_core::command::{ArgKind, CommandTier, Output, ParsedArgs, Table};
use std::io::{ErrorKind, Write};
use std::path::Path;
use systemd::io_failure;

pub(super) use service::{
    ADD as SERVICE_ADD, DISABLE as SERVICE_DISABLE, ENABLE as SERVICE_ENABLE,
};
pub(super) use service::{
    REMOVE as SERVICE_REMOVE, RESTART as SERVICE_RESTART, STATUS as SERVICE_STATUS,
};

pub(super) const SETUP: Builtin = Builtin {
    path: &["setup"],
    about: "Create the config, environment and data directories and the .env under the working directory; existing files are kept",
    args: &[
        optional(
            "workdir",
            ArgKind::Value,
            "Directory to set up and run the service in; defaults to the current directory",
            "DIR",
        ),
        flag(
            "startup",
            "Also run `service add`: register a systemd service that starts at boot and start it now (Linux, root)",
        ),
        flag(
            "keygen",
            "Generate a random 64-byte base64 app key and print KXED__APP__KEY=... ready for .env",
        ),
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
    if args.has_flag("keygen") {
        if startup {
            return Err(AppErr::new(
                StatusCode::BAD_REQUEST,
                "`setup --keygen` cannot be combined with `--startup`",
            ));
        }
        let key = kxed_core::crypto::AppKey::generate_base64()
            .map_err(|error| AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
        return Ok(Output::text(format!("KXED__APP__KEY={key}")));
    }
    let workdir = service::workdir(args)?;
    if startup {
        systemd::preflight(true)?;
    }
    let layout = app.loader().layout(&workdir).map_err(config_error)?;
    let environment = layout
        .config_dir
        .join("environments")
        .join(&layout.environment);
    let data = workdir.join("data");
    let dotenv = layout.root.join(".env");
    let mut table = Table::new(["item", "path", "state"]);
    for (item, path) in [
        ("workdir", &workdir),
        ("config", &layout.config_dir),
        ("environment", &environment),
        ("data", &data),
    ] {
        table.push((item, display(path), directory(path)?));
    }
    let content = format!("KXED_ENV={}\n", layout.environment);
    table.push(("dotenv", display(&dotenv), new_file(&dotenv, &content)?));
    if !startup {
        return Ok(table.into());
    }
    Ok(match service::register(&workdir, &mut table) {
        Ok(()) => table.into(),
        Err(error) => Output::from(table).interrupted(error),
    })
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

fn display(path: &Path) -> String {
    path.display().to_string()
}
