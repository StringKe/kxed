use crate::AppErr;
use crate::logging::LoggingError;
use kxed_core::command::{CommandExit, USAGE_CODE};
use kxed_core::http::StatusCode;
use kxed_core::plugin::PluginError;
use kxed_core::{CallFailure, ConfigError, FailureClass};
use kxed_runtime::fabric::FabricConfigError;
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

/// `--json` 错误里显示的 code。退出码看 `AppErr::command_exit`，业务错误自取同名 code 不会被改写。
pub(crate) const CONFIG_CODE: &str = "config";
const PANIC_CODE: &str = "panic";
const CONFLICT_CODE: &str = "command_conflict";
const INTERRUPTED_CODE: &str = "interrupted";
const CANCELLED_CODE: &str = "cancelled";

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
/// plugin 阶段的失败按 `PluginError::is_configuration` 归类：配置判定、依赖图、登记与 `build` 阶段都算，`config check` 判 78 的错误启动时也是 78。
pub(crate) fn is_config_error(error: &(dyn Error + 'static)) -> bool {
    let mut current = Some(error);
    while let Some(error) = current {
        let fabric = matches!(
            error.downcast_ref::<FabricConfigError>(),
            Some(FabricConfigError::Invalid(_) | FabricConfigError::Repository(_))
        );
        let plugin = error
            .downcast_ref::<PluginError>()
            .is_some_and(PluginError::is_configuration);
        let logging = matches!(
            error.downcast_ref::<LoggingError>(),
            Some(
                LoggingError::InvalidFilter { .. }
                    | LoggingError::InvalidFormat(_)
                    | LoggingError::NonUnicodeEnvironment(_)
            )
        );
        if fabric || plugin || logging || error.is::<ConfigError>() || error.is::<ConfigErrors>() {
            return true;
        }
        current = error.source();
    }
    false
}

/// 命令结果到退出码：框架定的类别优先（用法 64、冲突与 panic 70、配置 78、信号 130），命令体自己的错误按可重试一类 69、其余 1。
pub(crate) fn code_of(error: &AppErr) -> u8 {
    match error.command_exit() {
        Some(CommandExit::Usage) => USAGE,
        Some(CommandExit::Config) => CONFIG,
        Some(CommandExit::Software) => SOFTWARE,
        Some(CommandExit::Interrupted) => INTERRUPTED,
        Some(CommandExit::Cancelled) => FAILURE,
        None if error.status() == StatusCode::SERVICE_UNAVAILABLE
            || error.class() == FailureClass::NotExecuted =>
        {
            UNAVAILABLE
        }
        None => FAILURE,
    }
}

/// JSON 错误里的 `code`：`AppErr` 自带的码优先，否则按退出类别给出。
pub(crate) fn error_code(error: &AppErr, exit: u8) -> String {
    let fallback = match exit {
        USAGE => USAGE_CODE,
        CONFIG => CONFIG_CODE,
        UNAVAILABLE => "unavailable",
        _ => "error",
    };
    error.code().unwrap_or(fallback).to_owned()
}

/// 命令行上要给运维看的原文：`internal` 一类转换藏起来的原因优先于固定的 `internal error`。
pub(crate) fn message_of(error: &AppErr) -> String {
    error
        .internal_cause()
        .map_or_else(|| error.to_string(), str::to_owned)
}

pub(crate) fn config_failure(error: impl fmt::Display) -> AppErr {
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
        .with_code(CONFIG_CODE)
        .with_command_exit(CommandExit::Config)
}

/// 命令进程的启动失败：配置错误 78，其余按服务不可用 69，文案原样给运维看。
pub(crate) fn startup_failure(error: &(dyn Error + 'static)) -> AppErr {
    if is_config_error(error) {
        return config_failure(error);
    }
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// 框架自己的收尾失败：不经 `AppErr::internal`，那会多写一条标着 handler 的 error 日志。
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
    .with_command_exit(CommandExit::Software)
}

pub(crate) fn conflict(message: String) -> AppErr {
    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, message)
        .with_code(CONFLICT_CODE)
        .with_command_exit(CommandExit::Software)
}

/// 运维在确认提示上答了否：这是他自己的决定，不是用法错误，以 1 退出且不带 `error:` 前缀。
pub(crate) fn cancelled() -> AppErr {
    AppErr::new(StatusCode::CONFLICT, "Cancelled.")
        .with_code(CANCELLED_CODE)
        .with_command_exit(CommandExit::Cancelled)
}

pub(crate) fn interrupted() -> AppErr {
    AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "interrupted by a shutdown signal; the command process shut down",
    )
    .with_code(INTERRUPTED_CODE)
    .with_command_exit(CommandExit::Interrupted)
}

/// 命令体已经成功、结果已写出，停机收尾却失败：以 1 退出并说明命令已执行，运维不会因为非零退出而重跑。
pub(crate) fn shutdown_after_success(name: &str, error: impl fmt::Display) -> AppErr {
    failure(format!(
        "command \"{name}\" completed and its result is above, but the command process failed to shut down cleanly: {error}; do not run it again because of this exit status"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::plugin::PluginPhase;

    fn during(phase: PluginPhase, source: PluginError) -> PluginError {
        PluginError::Lifecycle {
            plugin: "orders",
            phase,
            source: Box::new(source),
        }
    }

    /// 表里每一行是一类错误与它的退出码；业务错误用了框架的 code 字符串也按业务错误算。
    #[test]
    fn exit_codes_follow_the_framework_category_not_the_code_text() {
        let business = |status: StatusCode, code: &'static str| {
            AppErr::new(status, "business").with_code(code)
        };
        let cases: Vec<(&str, AppErr, u8)> = vec![
            ("usage", kxed_core::command::usage_error("x"), USAGE),
            ("config", config_failure("x"), CONFIG),
            (
                "config via ?",
                AppErr::from(ConfigError::Unavailable),
                CONFIG,
            ),
            ("panic", panicked("orders retry", None), SOFTWARE),
            ("conflict", conflict("x".to_owned()), SOFTWARE),
            ("interrupted", interrupted(), INTERRUPTED),
            ("cancelled", cancelled(), FAILURE),
            (
                "503",
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "x"),
                UNAVAILABLE,
            ),
            (
                "startup",
                startup_failure(&std::io::Error::other("x")),
                UNAVAILABLE,
            ),
            (
                "plugin start",
                startup_failure(&during(PluginPhase::Start, PluginError::message("x"))),
                UNAVAILABLE,
            ),
            (
                "plugin configuration",
                startup_failure(&during(PluginPhase::Start, PluginError::config("x"))),
                CONFIG,
            ),
            (
                "plugin build",
                startup_failure(&during(PluginPhase::Build, PluginError::message("x"))),
                CONFIG,
            ),
            (
                "plugin graph",
                startup_failure(&PluginError::MissingDependency {
                    plugin: "orders",
                    dependency: "SeaOrmPlugin",
                }),
                CONFIG,
            ),
            ("internal", AppErr::internal("x"), FAILURE),
            ("404", AppErr::not_found(), FAILURE),
            (
                "shutdown after success",
                shutdown_after_success("a", "x"),
                FAILURE,
            ),
            (
                "business usage",
                business(StatusCode::CONFLICT, "usage"),
                FAILURE,
            ),
            (
                "business config",
                business(StatusCode::CONFLICT, "config"),
                FAILURE,
            ),
            (
                "business panic",
                business(StatusCode::CONFLICT, "panic"),
                FAILURE,
            ),
            (
                "business command_conflict",
                business(StatusCode::CONFLICT, "command_conflict"),
                FAILURE,
            ),
            (
                "business interrupted",
                business(StatusCode::SERVICE_UNAVAILABLE, "interrupted"),
                UNAVAILABLE,
            ),
        ];
        for (name, error, code) in cases {
            assert_eq!(code_of(&error), code, "{name}");
        }
    }

    #[test]
    fn json_codes_and_messages_show_what_the_operator_needs() {
        let internal = AppErr::internal("cannot open /var/lib/app/orders.csv");
        assert_eq!(message_of(&internal), "cannot open /var/lib/app/orders.csv");
        assert_eq!(error_code(&internal, code_of(&internal)), "error");
        let config = AppErr::from(ConfigError::Unavailable);
        assert_eq!(error_code(&config, code_of(&config)), CONFIG_CODE);
        assert_ne!(message_of(&config), "internal error");
        let plain = AppErr::new(StatusCode::CONFLICT, "order is already paid");
        assert_eq!(message_of(&plain), "order is already paid");
        let coded = plain.with_code("order_paid");
        assert_eq!(error_code(&coded, FAILURE), "order_paid");
    }
}
