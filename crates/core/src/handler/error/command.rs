use super::{AppErr, INTERNAL_MESSAGE};
use axum::http::StatusCode;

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

/// 只有命令进程读的两项，不进 wire 与响应体；相等比较不看它们，两个 `internal` 错误仍然相等。
/// 装箱是为了让 `AppErr` 留在 clippy `result_large_err` 的 128 字节以内。
#[derive(Clone, Debug, Default)]
pub(super) struct CommandFacts(Option<Box<Facts>>);

#[derive(Clone, Debug, Default)]
struct Facts {
    cause: Option<String>,
    exit: Option<CommandExit>,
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

    pub(super) fn hidden(cause: String) -> Self {
        let mut error = Self::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_MESSAGE);
        error.command.0.get_or_insert_default().cause = Some(cause);
        error
    }
}
