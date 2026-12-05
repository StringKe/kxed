//! 进程入口之外的 App 配套类型：启动后的 [`Running`]、`supervise` 返回的 [`Supervised`]、命令失败的 [`Exit`]、`plugins_with` 的 [`PluginSet`] 与地址文件 [`AddrFile`]；任何上下文读 state 与 config 的 [`AppCtxAccess`] 也在这里。

mod addr_file;
pub(crate) mod builder;
pub(crate) mod cli;
mod command;
pub(crate) mod config_check;
#[cfg(test)]
mod config_check_tests;
mod config_report;
mod cron;
mod cron_dsl;
mod deferred;
mod fabric;
pub(crate) mod health_check;
mod listeners;
mod log_setup;
mod policy;
mod procedure;
mod provide;
#[cfg(test)]
mod provide_tests;
pub(crate) mod roster;
mod running;
mod sd_notify;
mod start;
pub(crate) mod supervised;
mod task_middleware;
#[cfg(test)]
mod tests;

pub use addr_file::AddrFile;
pub(crate) use builder::App;
pub use cli::Exit;
pub use cron_dsl::{CronEntryBuilder, CronRegistrar};
pub use deferred::PluginSet;
pub use kxed_core::AppCtxAccess;
pub(crate) use listeners::Listeners;
pub use running::Running;
pub use supervised::Supervised;

/// `#[kxed::main]` 记下的构建时刻，`/stat` 与 `about` 共用。
pub(crate) fn build_generation() -> u64 {
    cron::cron_generation(0)
}
