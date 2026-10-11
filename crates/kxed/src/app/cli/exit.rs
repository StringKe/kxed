use crate::AppErr;
use axum::http::StatusCode;
use kxed_core::command::USAGE_CODE;
use kxed_core::{CallFailure, ConfigError, FailureClass};
use kxed_fabric::FabricConfigError;
use std::error::Error;
use std::fmt;
use std::process::ExitCode;

pub(crate) const SUCCESS: u8 = 0;
pub(crate) const FAILURE: u8 = 1;
/// sysexits 的 `EX_USAGE`，覆盖 clap 缺省的 2。
pub(crate) const USAGE: u8 = 64;
pub(crate) const UNAVAILABLE: u8 = 69;
pub(crate) const SOFTWARE: u8 = 70;
pub(crate) const CONFIG: u8 = 78;
pub(crate) const INTERRUPTED: u8 = 130;

/// 只在命令进程内部用来区分退出码的 `AppErr` 码。
pub(crate) const CONFIG_CODE: &str = "config";
const PANIC_CODE: &str = "panic";
const CONFLICT_CODE: &str = "command_conflict";
const INTERRUPTED_CODE: &str = "interrupted";
pub(crate) const CANCELLED_CODE: &str = "cancelled";

/// 命令以非零状态结束；分发器已把错误写到 stderr，`#[kxed::main]` 据此给出退出码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    pub code: u8,
}

impl fmt::Display for Exit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "command exited with {}", self.code)
    }
}

impl Error for Exit {}

/// `start` 一次报出的多条 section 校验错误，按配置错误退出 78。
#[derive(Debug)]
pub(crate) struct ConfigErrors(pub(crate) Vec<ConfigError>);

impl fmt::Display for ConfigErrors {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let messages: Vec<String> = self.0.iter().map(ToString::to_string).collect();
        formatter.write_str(&messages.join("; "))
    }
}

impl Error for ConfigErrors {}

/// `#[kxed::main]` 的展开出口：runtime 已关闭，日志 guard 已 flush，这里只打印并给出退出码。
#[doc(hidden)]
pub fn exit_code(result: crate::Result<()>) -> ExitCode {
    let Err(error) = result else {
        return ExitCode::SUCCESS;
    };
    if let Some(exit) = error.downcast_ref::<Exit>() {
        return ExitCode::from(exit.code);
    }
    eprintln!("error: {error}");
    ExitCode::from(if is_config_error(&*error) {
        CONFIG
    } else {
        FAILURE
    })
}

/// 启动错误常把 `ConfigError` 包在 plugin 或启动错误里，按 source 链逐层判定。
pub(crate) fn is_config_error(error: &(dyn Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(error) = current {
        let fabric = matches!(
            error.downcast_ref::<FabricConfigError>(),
            Some(FabricConfigError::Invalid(_) | FabricConfigError::Repository(_))
        );
        if fabric || error.is::<ConfigError>() || error.is::<ConfigErrors>() {
            return true;
        }
        current = error.source();
    }
    false
}

/// 命令结果到退出码：用法错误 64，可重试一类 69，冲突与 panic 70，配置 78，其余 1。
pub(crate) fn code_of(error: &AppErr) -> u8 {
    match error.code() {
        Some(USAGE_CODE) => USAGE,
        Some(CONFIG_CODE) => CONFIG,
        Some(PANIC_CODE | CONFLICT_CODE) => SOFTWARE,
        Some(INTERRUPTED_CODE) => INTERRUPTED,
        _ if error.status() == StatusCode::SERVICE_UNAVAILABLE
            || error.class() == FailureClass::NotExecuted =>
        {
            UNAVAILABLE
        }
        _ => FAILURE,
    }
}

/// JSON 错误里的 `code`：`AppErr` 自带的码优先，否则按退出码给出类别。
pub(crate) fn error_code(error: &AppErr, exit: u8) -> String {
    let fallback = if exit == UNAVAILABLE {
        "unavailable"
    } else {
        "error"
    };
    error.code().unwrap_or(fallback).to_owned()
}

pub(crate) fn config_failure(error: impl fmt::Display) -> AppErr {
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).with_code(CONFIG_CODE)
}

/// 命令进程的启动失败：配置错误 78，其余按服务不可用 69，文案原样给运维看。
pub(crate) fn startup_failure(error: &(dyn Error + 'static)) -> AppErr {
    if is_config_error(error) {
        return config_failure(error);
    }
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// 命令体或停机收尾失败时不能用 `AppErr::internal`：它把文案换成 `internal error`，运维看不到原因。
pub(crate) fn failure(error: impl fmt::Display) -> AppErr {
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

pub(crate) fn panicked(name: &str, location: Option<&str>) -> AppErr {
    let at = location.map_or_else(String::new, |location| format!(" at {location}"));
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("command \"{name}\" panicked{at}"),
    )
    .with_code(PANIC_CODE)
}

pub(crate) fn conflict(message: String) -> AppErr {
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, message).with_code(CONFLICT_CODE)
}

/// 运维在确认提示上答了否：这是他自己的决定，不是用法错误，以 1 退出且不带 `error:` 前缀。
pub(crate) fn cancelled() -> AppErr {
    AppErr::new(StatusCode::CONFLICT, "Cancelled.").with_code(CANCELLED_CODE)
}

pub(crate) fn interrupted() -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "interrupted by a shutdown signal; the command process shut down",
    )
    .with_code(INTERRUPTED_CODE)
}
