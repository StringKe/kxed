//! 应用 binary 自带的运维命令合同。这里只有静态声明与 trait，不依赖命令行解析库：
//! facade 用 clap 按 [`CommandDecl`] 建命令树并渲染 [`Output`]，plugin 只依赖 kxed-core 就能贡献命令。

mod args;
mod cell;
mod decl;
mod output;
mod process;
mod route;
mod row;
mod stat;
#[cfg(test)]
mod tests;

pub use crate::handler::CommandExit;
pub use args::{
    validate_in, ArgError, ArgKind, ArgSpec, CommandArg, ParseArg, ParsedArgs, Validate,
};
pub use cell::Cell;
pub use decl::{
    assert_names, command_decls, command_groups, is_path_segment, owner_of, CommandDecl,
    CommandGroup, CommandTier, COLOR_OPTION, ENV_OPTION, FORCE_OPTION, GLOBAL_OPTIONS, JSON_OPTION,
    RESERVED_ROOTS, RESERVED_SHORTS, VERBOSE_OPTION, VERBOSE_SHORT,
};
/// trait 与 derive 同名：`#[derive(Command)]` 生成参数声明与登记，`impl Command` 写命令体。
pub use kxed_macros::Command;
pub use output::{Output, Record, Table};
pub use process::{offline_state, CommandProcess};
pub use route::{RouteInfo, RouteKind};
pub use row::IntoRow;
pub use stat::{StatFn, StatSections};

use crate::handler::AppErr;
use crate::AppCtx;
use axum::http::StatusCode;
use std::any::Any;
use std::future::Future;
use std::pin::Pin;

/// 类型擦除后的命令体 future，[`CommandDecl::run`] 返回它。
pub type CommandFuture = Pin<Box<dyn Future<Output = Result<Output, AppErr>> + Send + 'static>>;

/// 一条命令的执行体。字段由 `#[derive(Command)]` 从命令行解析出来，`run` 拿到命令进程的上下文：
/// 启动档是全部 plugin 已启动的 `AppCtx`，离线档只带配置（见 [`offline_state`]）。
#[diagnostic::on_unimplemented(
    message = "`{Self}` derives Command but does not implement it",
    label = "add `impl Command for {Self} {{ async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {{ .. }} }}`"
)]
pub trait Command: Sized + Send + 'static {
    fn run(self, ctx: AppCtx) -> impl Future<Output = Result<Output, AppErr>> + Send;
}

/// derive 生成的 [`CommandDecl::run`] 指向它：取回 `parse` 装箱的命令值再执行。
#[doc(hidden)]
pub fn erased_run<T: Command>(parsed: Box<dyn Any + Send>, ctx: AppCtx) -> CommandFuture {
    Box::pin(async move {
        let command = parsed.downcast::<T>().map_err(|_| {
            AppErr::internal(format_args!(
                "command arguments are not {}",
                std::any::type_name::<T>()
            ))
        })?;
        command.run(ctx).await
    })
}

/// 用法错误：命令进程以 64 退出，与 clap 报出的参数错误同一类。
pub fn usage_error(message: impl Into<String>) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, message)
        .with_code(USAGE_CODE)
        .with_command_exit(CommandExit::Usage)
}

/// [`usage_error`] 在 `--json` 错误里显示的 code。退出码看 [`CommandExit`]，业务错误自取同名 code 不会变成 64。
pub const USAGE_CODE: &str = "usage";
