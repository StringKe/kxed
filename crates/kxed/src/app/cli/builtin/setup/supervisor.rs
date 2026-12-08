//! `service run`：便携式前台进程守护（零 `unsafe`、不依赖 `libc`），用于 macOS launchd、容器与无 systemd 环境。

use super::service::{executable, workdir, WORKDIR};
use super::systemd::io_failure;
use crate::app::cli::builtin::{flag, optional, Builtin, BuiltinOutcome};
use crate::app::cli::exit::{CONFIG, SUCCESS};
use crate::AppErr;
use axum::http::StatusCode;
use kxed_core::command::{usage_error, ArgKind, CommandTier, Output, ParsedArgs};
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

const DEFAULT_BACKOFF: Duration = Duration::from_secs(1);
const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
const DEFAULT_STABLE_RESET: Duration = Duration::from_secs(60);
const DEFAULT_STOP_GRACE: Duration = Duration::from_secs(35);
const POLL_INTERVAL: Duration = Duration::from_millis(25);

const PID_FILE: kxed_core::command::ArgSpec = optional(
    "pid-file",
    ArgKind::Value,
    "Write the supervisor PID atomically to PATH and remove it on exit",
    "PATH",
);
const BACKOFF: kxed_core::command::ArgSpec = optional(
    "backoff",
    ArgKind::Value,
    "Initial restart backoff duration (e.g. 1s, 500ms); defaults to 1s",
    "DUR",
);
const MAX_BACKOFF: kxed_core::command::ArgSpec = optional(
    "max-backoff",
    ArgKind::Value,
    "Maximum exponential restart backoff duration; defaults to 30s",
    "DUR",
);
const MAX_RESTARTS: kxed_core::command::ArgSpec = optional(
    "max-restarts",
    ArgKind::Value,
    "Maximum consecutive restarts before failing; unlimited if omitted",
    "N",
);
const SKIP_CHECK: kxed_core::command::ArgSpec = flag(
    "skip-check",
    "Skip the pre-start `config check` before spawning `serve`",
);

pub(in crate::app::cli::builtin) const RUN: Builtin = Builtin {
    path: &["service", "run"],
    about: "Run this binary in the foreground under a portable supervisor with config preflight, exponential backoff and graceful SIGTERM forwarding",
    args: &[WORKDIR, PID_FILE, BACKOFF, MAX_BACKOFF, MAX_RESTARTS, SKIP_CHECK],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: |_, args| Box::pin(run_command(args)),
};

#[derive(Debug, Clone)]
pub(crate) struct SupervisorOptions {
    pub(crate) program: PathBuf,
    pub(crate) check_args: Vec<String>,
    pub(crate) serve_args: Vec<String>,
    pub(crate) workdir: PathBuf,
    pub(crate) pid_file: Option<PathBuf>,
    pub(crate) backoff: Duration,
    pub(crate) max_backoff: Duration,
    pub(crate) stable_reset: Duration,
    pub(crate) stop_grace: Duration,
    pub(crate) max_restarts: Option<u32>,
    pub(crate) skip_check: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SupervisorOutcome {
    Stopped,
    ConfigInvalid,
}

async fn run_command(args: ParsedArgs) -> Result<BuiltinOutcome, AppErr> {
    let options = parse_options(&args)?;
    let outcome = run_with_shutdown(options, shutdown_signal()).await?;
    Ok(match outcome {
        SupervisorOutcome::Stopped => BuiltinOutcome::with_code(Output::text(""), SUCCESS),
        SupervisorOutcome::ConfigInvalid => BuiltinOutcome::with_code(
            Output::text("config check failed (exit 78); supervisor stopped"),
            CONFIG,
        ),
    })
}

fn parse_options(args: &ParsedArgs) -> Result<SupervisorOptions, AppErr> {
    let workdir = workdir(args)?;
    if !workdir.is_dir() {
        return Err(usage_error(format!(
            "{} is not a directory",
            workdir.display()
        )));
    }
    let pid_file = args
        .value::<PathBuf>("pid-file")
        .map_err(|error| usage_error(error.to_string()))?;
    let backoff = parse_duration_arg(args, "backoff", DEFAULT_BACKOFF)?;
    let max_backoff = parse_duration_arg(args, "max-backoff", DEFAULT_MAX_BACKOFF)?;
    if max_backoff < backoff {
        return Err(usage_error("--max-backoff must be >= --backoff"));
    }
    let max_restarts = args
        .value::<u32>("max-restarts")
        .map_err(|error| usage_error(error.to_string()))?;
    let program = executable().map_err(io_failure("current executable"))?;
    Ok(SupervisorOptions {
        program,
        check_args: vec!["config".to_owned(), "check".to_owned()],
        serve_args: vec!["serve".to_owned()],
        workdir,
        pid_file,
        backoff,
        max_backoff,
        stable_reset: DEFAULT_STABLE_RESET,
        stop_grace: DEFAULT_STOP_GRACE,
        max_restarts,
        skip_check: args.has_flag("skip-check"),
    })
}

fn parse_duration_arg(
    args: &ParsedArgs,
    name: &'static str,
    default: Duration,
) -> Result<Duration, AppErr> {
    match args
        .value::<String>(name)
        .map_err(|error| usage_error(error.to_string()))?
    {
        Some(text) => kxed_duration::parse_duration(&text)
            .map_err(|error| usage_error(format!("--{name} `{text}`: {error}"))),
        None => Ok(default),
    }
}

pub(crate) async fn run_with_shutdown<F>(
    options: SupervisorOptions,
    shutdown: F,
) -> Result<SupervisorOutcome, AppErr>
where
    F: Future<Output = ()>,
{
    let _pid_guard = match &options.pid_file {
        Some(path) => Some(PidFileGuard::create(path)?),
        None => None,
    };
    if !options.skip_check && !run_config_check(&options)? {
        return Ok(SupervisorOutcome::ConfigInvalid);
    }

    let mut shutdown = pin!(shutdown);
    let mut current_backoff = options.backoff;
    let mut restarts: u32 = 0;

    loop {
        let mut child = Command::new(&options.program)
            .args(&options.serve_args)
            .current_dir(&options.workdir)
            .spawn()
            .map_err(io_failure(&options.program))?;
        let started_at = Instant::now();

        let exit_status = loop {
            if let Some(status) = child.try_wait().map_err(io_failure(&options.program))? {
                break Some(status);
            }
            tokio::select! {
                () = &mut shutdown => {
                    terminate_child_for(&mut child, options.stop_grace).await;
                    break None;
                }
                () = tokio::time::sleep(POLL_INTERVAL) => {}
            }
        };

        let Some(status) = exit_status else {
            return Ok(SupervisorOutcome::Stopped);
        };

        match status.code() {
            Some(0) => return Ok(SupervisorOutcome::Stopped),
            Some(78) => return Ok(SupervisorOutcome::ConfigInvalid),
            other => {
                if started_at.elapsed() >= options.stable_reset {
                    current_backoff = options.backoff;
                }
                if let Some(max) = options.max_restarts {
                    if restarts >= max {
                        return Err(AppErr::new(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            format!(
                                "child exited ({other:?}) and reached --max-restarts={max}; supervisor giving up"
                            ),
                        ));
                    }
                }
                restarts = restarts.saturating_add(1);
                tracing::warn!(
                    reason = "child_exited",
                    code = ?other,
                    restarts,
                    backoff_ms = current_backoff.as_millis() as u64,
                    "supervised child exited unexpectedly; scheduling restart"
                );
                tokio::select! {
                    () = &mut shutdown => return Ok(SupervisorOutcome::Stopped),
                    () = tokio::time::sleep(current_backoff) => {}
                }
                current_backoff = current_backoff.saturating_mul(2).min(options.max_backoff);
            }
        }
    }
}

fn run_config_check(options: &SupervisorOptions) -> Result<bool, AppErr> {
    let status = Command::new(&options.program)
        .args(&options.check_args)
        .current_dir(&options.workdir)
        .status()
        .map_err(io_failure(&options.program))?;
    Ok(status.success())
}

async fn terminate_child_for(child: &mut Child, grace: Duration) {
    let pid = child.id();
    send_sigterm(pid);
    let deadline = Instant::now() + grace;
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[cfg(unix)]
fn send_sigterm(pid: u32) {
    let _ = Command::new("/bin/kill")
        .args(["-TERM", &pid.to_string()])
        .status();
}

#[cfg(not(unix))]
fn send_sigterm(_pid: u32) {}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let ctrl_c = tokio::signal::ctrl_c();
        match &mut sigterm {
            Some(term) => {
                tokio::select! {
                    _ = ctrl_c => {}
                    _ = term.recv() => {}
                }
            }
            None => {
                let _ = ctrl_c.await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

struct PidFileGuard {
    path: PathBuf,
    pid_text: String,
}

impl PidFileGuard {
    fn create(path: &Path) -> Result<Self, AppErr> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(io_failure(parent))?;
            }
        }
        let pid = std::process::id();
        let pid_text = format!("{pid}\n");
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "kxed.pid".to_owned());
        let temporary = path.with_file_name(format!(".{name}.{pid}.tmp"));
        let write_result = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .and_then(|mut file| {
                file.write_all(pid_text.as_bytes())
                    .and_then(|()| file.sync_all())
            })
            .and_then(|()| std::fs::rename(&temporary, path));
        if let Err(error) = write_result {
            let _ = std::fs::remove_file(&temporary);
            return Err(io_failure(path)(error));
        }
        Ok(Self {
            path: path.to_path_buf(),
            pid_text,
        })
    }
}

impl Drop for PidFileGuard {
    fn drop(&mut self) {
        if let Ok(content) = std::fs::read_to_string(&self.path) {
            if content == self.pid_text {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}
