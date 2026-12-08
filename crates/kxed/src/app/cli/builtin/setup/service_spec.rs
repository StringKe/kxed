//! `service` 命令组的渲染规格与后端选择类型。

use super::display;
use super::launchd::{self, LaunchdPlist};
use super::service::{executable, parse_options, validate_unquoted, workdir};
use super::systemd::{self, io_failure, unavailable, Scope};
use super::unit::ServiceUnit;
use crate::app::cli::builtin::BuiltinOutcome;
use crate::AppErr;
use kxed_core::command::{usage_error, Output, ParsedArgs};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ServiceBackendKind {
    Systemd(Scope),
    Launchd,
}

impl ServiceBackendKind {
    pub(super) fn detect(user: bool) -> Result<Self, AppErr> {
        if cfg!(target_os = "linux") {
            Ok(Self::Systemd(Scope::from_user_flag(user)))
        } else if cfg!(target_os = "macos") {
            Ok(Self::Launchd)
        } else {
            Err(unavailable(
                "managed services require Linux systemd or macOS launchd; use `service run` on this platform",
            ))
        }
    }
}

pub(super) struct ServiceOptions {
    pub(super) name: String,
    pub(super) workdir: PathBuf,
    pub(super) scope: Scope,
    pub(super) env_file: Option<PathBuf>,
    pub(super) memory_max: Option<String>,
    pub(super) allow_privileged_ports: bool,
    pub(super) force: bool,
}

pub(super) struct ServiceSpec {
    pub(super) name: String,
    pub(super) binary: PathBuf,
    pub(super) workdir: PathBuf,
    pub(super) scope: Scope,
    pub(super) env_file: Option<PathBuf>,
    pub(super) memory_max: Option<String>,
    pub(super) allow_privileged_ports: bool,
    pub(super) user: Option<String>,
}

impl ServiceSpec {
    pub(super) fn from_options(options: &ServiceOptions, binary: PathBuf) -> Result<Self, AppErr> {
        let user = if options.scope == Scope::System && options.workdir.exists() {
            systemd::owner(&options.workdir)
                .ok()
                .filter(|uid| *uid != 0)
                .map(|uid| uid.to_string())
        } else {
            None
        };
        Ok(Self {
            name: options.name.clone(),
            binary,
            workdir: options.workdir.clone(),
            scope: options.scope,
            env_file: options.env_file.clone(),
            memory_max: options.memory_max.clone(),
            allow_privileged_ports: options.allow_privileged_ports,
            user,
        })
    }

    pub(super) fn render_systemd(&self) -> Result<String, AppErr> {
        let binary = display(&self.binary);
        let workdir = display(&self.workdir);
        let env_file = self.env_file.as_deref().map(display);
        validate_unquoted("working directory", &workdir)?;
        validate_unquoted("binary path", &binary)?;
        if let Some(env_file) = env_file.as_deref() {
            validate_unquoted("--env-file", env_file)?;
        }
        let under_home = workdir.starts_with("/home/") || workdir.starts_with("/root/");
        Ok(ServiceUnit {
            description: &self.name,
            user: self.user.as_deref(),
            group: None,
            state_directory: None,
            working_directory: &workdir,
            environment_file: env_file.as_deref(),
            checks: &[],
            binary: &binary,
            memory_max: self.memory_max.as_deref(),
            protect_home: if under_home { "read-only" } else { "true" },
            writable: Some(&workdir),
            user_mode: self.scope == Scope::User,
            allow_privileged_ports: self.allow_privileged_ports,
        }
        .render())
    }

    pub(super) fn render_launchd(&self) -> Result<String, AppErr> {
        let binary = display(&self.binary);
        let workdir = display(&self.workdir);
        let environment = launchd::collect_environment(self.env_file.as_deref())?;
        Ok(LaunchdPlist {
            name: &self.name,
            binary: &binary,
            working_directory: &workdir,
            environment,
        }
        .render())
    }
}

pub(super) fn show(args: &ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let workdir = workdir(args)?;
    let options = parse_options(args, workdir, None)?;
    let format = args
        .value::<String>("format")
        .map_err(|error| usage_error(error.to_string()))?;
    let target = match format.as_deref() {
        Some("systemd") => "systemd",
        Some("launchd") => "launchd",
        Some(other) => {
            return Err(usage_error(format!(
                "--format `{other}` is unsupported; expected `systemd` or `launchd`"
            )));
        }
        None if cfg!(target_os = "macos") => "launchd",
        None => "systemd",
    };
    let binary = executable().map_err(io_failure("current executable"))?;
    let spec = ServiceSpec::from_options(&options, binary)?;
    let rendered = if target == "launchd" {
        spec.render_launchd()?
    } else {
        spec.render_systemd()?
    };
    Ok(BuiltinOutcome::ok(Output::text(rendered)))
}
