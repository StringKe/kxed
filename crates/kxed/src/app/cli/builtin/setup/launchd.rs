//! macOS `launchd` 后端：纯函数渲染标准 XML plist 并经 `launchctl` 管理用户级 LaunchAgent。

use super::systemd::{home_dir, io_failure, place_unit, unavailable, unlink};
use crate::AppErr;
use axum::http::StatusCode;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) struct LaunchdPlist<'a> {
    pub(crate) name: &'a str,
    pub(crate) binary: &'a str,
    pub(crate) working_directory: &'a str,
    pub(crate) environment: BTreeMap<String, String>,
}

impl LaunchdPlist<'_> {
    pub(crate) fn label(&self) -> String {
        label_of(self.name)
    }

    pub(crate) fn stdout_path(&self) -> String {
        format!("{}/logs/{}.out.log", self.working_directory, self.name)
    }

    pub(crate) fn stderr_path(&self) -> String {
        format!("{}/logs/{}.err.log", self.working_directory, self.name)
    }

    pub(crate) fn render(&self) -> String {
        let label = escape_xml(&self.label());
        let binary = escape_xml(self.binary);
        let workdir = escape_xml(self.working_directory);
        let stdout = escape_xml(&self.stdout_path());
        let stderr = escape_xml(&self.stderr_path());
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
        out.push_str("<plist version=\"1.0\">\n");
        out.push_str("<dict>\n");
        push_kv(&mut out, "Label", &format!("<string>{label}</string>"));
        out.push_str("  <key>ProgramArguments</key>\n");
        out.push_str("  <array>\n");
        for arg in [
            binary.as_str(),
            "service",
            "run",
            "--workdir",
            workdir.as_str(),
        ] {
            out.push_str(&format!("    <string>{arg}</string>\n"));
        }
        out.push_str("  </array>\n");
        push_kv(
            &mut out,
            "WorkingDirectory",
            &format!("<string>{workdir}</string>"),
        );
        push_kv(&mut out, "RunAtLoad", "<true/>");
        out.push_str("  <key>KeepAlive</key>\n");
        out.push_str("  <dict>\n");
        out.push_str("    <key>Crashed</key>\n");
        out.push_str("    <true/>\n");
        out.push_str("  </dict>\n");
        push_kv(&mut out, "ExitTimeOut", "<integer>30</integer>");
        push_kv(
            &mut out,
            "StandardOutPath",
            &format!("<string>{stdout}</string>"),
        );
        push_kv(
            &mut out,
            "StandardErrorPath",
            &format!("<string>{stderr}</string>"),
        );
        if !self.environment.is_empty() {
            out.push_str("  <key>EnvironmentVariables</key>\n");
            out.push_str("  <dict>\n");
            for (key, value) in &self.environment {
                let key = escape_xml(key);
                let value = escape_xml(value);
                out.push_str(&format!("    <key>{key}</key>\n"));
                out.push_str(&format!("    <string>{value}</string>\n"));
            }
            out.push_str("  </dict>\n");
        }
        out.push_str("</dict>\n");
        out.push_str("</plist>\n");
        out
    }
}

fn push_kv(out: &mut String, key: &str, value_xml: &str) {
    out.push_str(&format!("  <key>{key}</key>\n"));
    out.push_str(&format!("  {value_xml}\n"));
}

pub(crate) fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

pub(super) fn label_of(name: &str) -> String {
    format!("io.kxed.{name}")
}

pub(super) fn plist_path(name: &str) -> Result<PathBuf, AppErr> {
    Ok(home_dir()?
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", label_of(name))))
}

pub(super) fn preflight() -> Result<(), AppErr> {
    if !cfg!(target_os = "macos") {
        return Err(unavailable(
            "launchd services are only managed on macOS; use systemd on Linux or `service run`",
        ));
    }
    Ok(())
}

pub(super) fn registered(name: &str) -> Result<PathBuf, AppErr> {
    let path = plist_path(name)?;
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

pub(super) fn collect_environment(
    env_file: Option<&Path>,
) -> Result<BTreeMap<String, String>, AppErr> {
    let mut vars = BTreeMap::new();
    if let Ok(env) = std::env::var("KXED_ENV") {
        if !env.trim().is_empty() {
            vars.insert("KXED_ENV".to_owned(), env);
        }
    }
    if let Some(path) = env_file {
        let content = std::fs::read_to_string(path).map_err(io_failure(path))?;
        for (key, value) in parse_env_file(&content) {
            vars.insert(key, value);
        }
    }
    Ok(vars)
}

pub(crate) fn parse_env_file(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let value = value.trim();
        let unquoted = if (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
            || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2)
        {
            &value[1..value.len() - 1]
        } else {
            value
        };
        out.push((key.to_owned(), unquoted.to_owned()));
    }
    out
}

pub(super) fn current_uid() -> Result<String, AppErr> {
    let output = Command::new("id")
        .arg("-u")
        .output()
        .map_err(|error| unavailable(&format!("cannot resolve uid via `id -u`: {error}")))?;
    if !output.status.success() {
        return Err(unavailable("`id -u` failed to resolve current uid"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn domain() -> Result<String, AppErr> {
    Ok(format!("gui/{}", current_uid()?))
}

fn service_target(name: &str) -> Result<String, AppErr> {
    Ok(format!("{}/{}", domain()?, label_of(name)))
}

pub(super) fn launchctl(args: &[&str]) -> Result<String, AppErr> {
    let output = Command::new("launchctl")
        .args(args)
        .output()
        .map_err(|error| unavailable(&format!("cannot run launchctl: {error}")))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(unavailable(&format!(
        "launchctl {} failed ({}): {}",
        args.join(" "),
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

pub(super) fn install_plist(path: &Path, text: &str, force: bool) -> Result<&'static str, AppErr> {
    place_unit(path, text, force)
}

pub(super) fn bootstrap(path: &Path) -> Result<(), AppErr> {
    let domain = domain()?;
    let path_str = path.to_string_lossy();
    launchctl(&["bootstrap", &domain, &path_str])?;
    Ok(())
}

pub(super) fn bootout_if_loaded(name: &str) -> Result<(), AppErr> {
    let target = service_target(name)?;
    let _ = launchctl(&["bootout", &target]);
    Ok(())
}

pub(super) fn kickstart(name: &str, kill_running: bool) -> Result<(), AppErr> {
    let target = service_target(name)?;
    if kill_running {
        launchctl(&["kickstart", "-k", &target])?;
    } else {
        launchctl(&["kickstart", &target])?;
    }
    Ok(())
}

pub(super) fn enable(name: &str) -> Result<(), AppErr> {
    let target = service_target(name)?;
    launchctl(&["enable", &target])?;
    Ok(())
}

pub(super) fn disable(name: &str) -> Result<(), AppErr> {
    let target = service_target(name)?;
    launchctl(&["disable", &target])?;
    Ok(())
}

pub(super) fn remove_plist(path: &Path) -> Result<bool, AppErr> {
    unlink(path)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LaunchdPrintState {
    pub(crate) loaded: bool,
    pub(crate) state: String,
    pub(crate) pid: String,
    pub(crate) working_directory: String,
}

pub(super) fn print_state(name: &str) -> Result<LaunchdPrintState, AppErr> {
    let target = service_target(name)?;
    match launchctl(&["print", &target]) {
        Ok(output) => Ok(parse_print_output(&output)),
        Err(_) => Ok(LaunchdPrintState::default()),
    }
}

pub(crate) fn parse_print_output(output: &str) -> LaunchdPrintState {
    let mut result = LaunchdPrintState {
        loaded: true,
        ..Default::default()
    };
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if let Some(value) = line.strip_prefix("state = ") {
            result.state = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("pid = ") {
            result.pid = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("working directory = ") {
            result.working_directory = value.trim().to_owned();
        }
    }
    result
}
