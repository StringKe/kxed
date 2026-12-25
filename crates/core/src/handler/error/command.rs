use super::{AppErr, INTERNAL_MESSAGE};
use crate::http::StatusCode;
use std::panic::Location;

/// 命令进程给错误定的退出类别，只由框架与 [`usage_error`](crate::command::usage_error) 设置。
/// 业务自取的 code 不参与退出码判定，与框架用词相同也不会被改写。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandExit {
    /// 64：参数或用法错误。
    Usage,
    /// 70：命令冲突与命令体 panic。
    Software,
    /// 78：配置错误。
    Config,
    /// 130：被停机信号打断。
    Interrupted,
    /// 1，不带 `error:` 前缀：操作者在确认提示上答了否。
    Cancelled,
}

/// 只在本进程内读的几项（命令进程的原文与退出类别、错误上报的源码位置），不进 wire 与响应体；
/// 相等比较不看它们，两个 `internal` 错误仍然相等。装箱是为了让 `AppErr` 留在 clippy `result_large_err` 的 128 字节以内。
#[derive(Clone, Debug, Default)]
pub(super) struct CommandFacts(Option<Box<Facts>>);

#[derive(Clone, Debug, Default)]
struct Facts {
    cause: Option<String>,
    exit: Option<CommandExit>,
    origin: Option<&'static Location<'static>>,
}

/// [`AppErr::internal`] 与 `?` 把字符串、io、配置错误转成 500 的源码位置，`Display` 是 `file:line:column`。
/// `AppErr` 转成响应时附在 response extensions 上，host 写错误上报时读取。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppErrOrigin(&'static Location<'static>);

impl std::fmt::Display for AppErrOrigin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let at = self.0;
        write!(formatter, "{}:{}:{}", at.file(), at.line(), at.column())
    }
}

impl PartialEq for CommandFacts {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for CommandFacts {}

impl AppErr {
    /// [`AppErr::internal`] 与 `From<String>`、`From<io::Error>`、`From<ConfigError>` 没发给对端的原文。
    /// 命令行没有对端要隐藏，命令进程的 `error:` 行与 `--json` 的 message 用它代替 `internal error`。
    pub fn internal_cause(&self) -> Option<&str> {
        self.command.0.as_deref()?.cause.as_deref()
    }

    #[doc(hidden)]
    pub fn command_exit(&self) -> Option<CommandExit> {
        self.command.0.as_deref()?.exit
    }

    #[doc(hidden)]
    #[must_use]
    pub fn with_command_exit(mut self, exit: CommandExit) -> Self {
        self.command.0.get_or_insert_default().exit = Some(exit);
        self
    }

    /// 500 是在哪一行产生的；只有 [`AppErr::internal`] 与 `?` 转来的字符串、io、配置错误有位置。
    pub fn origin(&self) -> Option<AppErrOrigin> {
        self.command.0.as_deref()?.origin.map(AppErrOrigin)
    }

    #[track_caller]
    pub(super) fn hidden(cause: String) -> Self {
        let mut error = Self::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_MESSAGE);
        let facts = error.command.0.get_or_insert_default();
        facts.cause = Some(cause);
        facts.origin = Some(Location::caller());
        error
    }
}
