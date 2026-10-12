//! 应用 binary 自带的命令行：`#[kxed::main]` 记下 argv，`App::run` 与 `App::supervise` 经 [`dispatch`] 决定启动服务还是执行一条命令。
//! 命令树由内建命令与 inventory 里本 App 可见的 `CommandDecl` 组成，clap 只在这里使用。

mod args;
pub(crate) mod builtin;
#[cfg(test)]
mod check_tests;
mod confirm;
mod dispatch;
pub(crate) mod exit;
mod globals;
mod render;
pub(crate) mod stat;
#[cfg(test)]
mod tests;
mod text;
mod tree;

pub(crate) use dispatch::{dispatch, Dispatched};
pub use exit::{exit_code, Exit};
pub(crate) use render::Console;
pub(crate) use tree::command_conflicts;

use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static ARGV: OnceLock<Vec<OsString>> = OnceLock::new();

/// `#[kxed::main]` 的展开入口：记下含程序名的 argv。没经过它的进程（测试里直接调 `run()`）按服务路径启动。
#[doc(hidden)]
pub fn record_argv(args: std::env::ArgsOs) {
    let _ = ARGV.set(args.collect());
}

pub(crate) fn recorded_argv() -> Option<&'static [OsString]> {
    ARGV.get().map(Vec::as_slice)
}

/// 没经过 `#[kxed::main]` 的进程带着本 App 的某条命令启动时返回它的首词，只返回一次：分发没有发生，
/// 服务路径据此写一条 warn，`./app task list` 不会无声地变成启动服务。不是命令的参数（测试过滤条件等）不算。
pub(crate) fn undispatched_command(app: &crate::App) -> Option<String> {
    static REPORTED: AtomicBool = AtomicBool::new(false);
    if ARGV.get().is_some() {
        return None;
    }
    let argv: Vec<OsString> = std::env::args_os().collect();
    let word = globals::Scanned::scan(&argv).words.into_iter().next()?;
    let known = tree::Tree::collect(&app.command_readers()).has_root(&word);
    (known && !REPORTED.swap(true, Ordering::Relaxed)).then_some(word)
}
