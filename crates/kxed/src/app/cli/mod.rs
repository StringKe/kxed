//! 应用 binary 自带的命令行：`#[kxed::main]` 记下 argv，`App::run` 与 `App::supervise` 经 [`dispatch`] 决定启动服务还是执行一条命令。
//! 命令树由内建命令与 inventory 里本 App 可见的 `CommandRegistration` 组成，clap 只在这里使用。

mod args;
pub(crate) mod builtin;
mod confirm;
mod dispatch;
pub(crate) mod exit;
mod globals;
pub(crate) mod local_http;
mod render;
pub(crate) mod stat;
#[cfg(test)]
mod tests;
mod text;
mod tree;

pub(crate) use dispatch::{dispatch, note_presence_query, Dispatched};
pub use exit::{exit_code, Exit};
pub(crate) use render::Console;
pub(crate) use tree::command_conflicts;

use std::ffi::OsString;
use std::sync::OnceLock;

static ARGV: OnceLock<Vec<OsString>> = OnceLock::new();

/// `#[kxed::main]` 的展开入口：记下含程序名的 argv。没经过它的进程（测试里直接调 `run()`）不分发命令，带着本 App 的命令运行时以 64 结束。
#[doc(hidden)]
pub fn record_argv(args: std::env::ArgsOs) {
    let _ = ARGV.set(args.collect());
}

pub(crate) fn recorded_argv() -> Option<&'static [OsString]> {
    ARGV.get().map(Vec::as_slice)
}

/// 没经过 `#[kxed::main]` 的进程带着本 App 的某条命令启动时，分发没有发生：在 stderr 说明改法并返回退出码 64，`./app task list` 不会变成启动服务。不是命令的参数（测试过滤条件等）不算，返回 `None` 照常启动。
pub(crate) fn refuse_undispatched(app: &crate::App) -> Option<u8> {
    if ARGV.get().is_some() {
        return None;
    }
    let argv: Vec<OsString> = std::env::args_os().collect();
    let word = globals::Scanned::scan(&argv).words.into_iter().next()?;
    if !tree::Tree::collect(&app.command_readers()).has_root(&word) {
        return None;
    }
    let error = kxed_core::command::usage_error(format!(
        "\"{word}\" is a command of this app, but main is not declared with #[kxed::main], so the command line was not dispatched and the server was not started; declare main with #[kxed::main]"
    ));
    Some(Console::stdio().error(&error))
}
