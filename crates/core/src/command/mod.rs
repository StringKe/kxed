//! 应用 binary 自带的运维命令合同。这里只有静态声明与 trait，不依赖命令行解析库：
//! facade 用 clap 按 [`CommandRegistration`] 建命令树并渲染 [`Output`]，plugin 只依赖 kxed-core 就能贡献命令。

mod args;
mod cell;
#[cfg(unix)]
mod echo;
mod output;
mod page;
mod process;
mod registration;
mod route;
mod row;
mod secret_input;
mod stat;
#[cfg(test)]
mod tests;

pub use crate::handler::CommandExit;
pub use args::{
    ArgError, ArgKind, ArgSpec, CommandArg, ParseArg, ParsedArgs, Validate, validate_in,
};
pub use cell::Cell;
#[cfg(unix)]
pub use echo::EchoOff;
/// trait 与 derive 同名：`#[derive(Command)]` 生成参数声明与登记，`impl Command` 写命令体。
pub use kxed_macros::Command;
pub use output::{Output, Record, Table};
pub use page::{MAX_PAGE_LIMIT, MAX_RUN_ROWS, PAGE_LIMIT, assert_page_limits, empty_page, page_of};
pub use process::{CommandProcess, offline_state};
pub use registration::{
    COLOR_OPTION, CONFIG_DIR_OPTION, CommandGroup, CommandRegistration, CommandTier,
    ENV_FILE_OPTION, ENV_OPTION, FORCE_OPTION, GLOBAL_OPTIONS, JSON_OPTION, RESERVED_ROOTS,
    RESERVED_SHORTS, VERBOSE_OPTION, VERBOSE_SHORT, assert_names, command_groups,
    command_registrations, is_path_segment, owner_of,
};
#[doc(hidden)]
pub use route::RouteNames;
pub use route::{RouteInfo, RouteKind};
pub use row::IntoRow;
pub use secret_input::{prompt_password, prompt_secret};
pub use stat::{StatFn, StatSections};

use crate::AppCtx;
use crate::handler::AppErr;
use crate::http::StatusCode;
use std::any::Any;
use std::future::Future;
use std::pin::Pin;

/// 类型擦除后的命令体 future，[`CommandRegistration::run`] 返回它。
pub type CommandFuture = Pin<Box<dyn Future<Output = Result<Output, AppErr>> + Send + 'static>>;

/// 一条命令的执行体。字段由 `#[derive(Command)]` 从命令行解析出来，`run` 拿到命令进程的上下文：
/// 启动档是全部 plugin 已启动的 `AppCtx`，离线档只带配置（见 [`offline_state`]）。
#[diagnostic::on_unimplemented(
    message = "`{Self}` derives Command but does not implement it",
    label = "add `impl Command for {Self} {{ async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {{ .. }} }}`"
)]
pub trait Command: Sized + Send + Sync + 'static {
    /// `run` 之前的只读校验，缺省不校验。破坏性命令的确认提示排在它之后：目标不存在这类错误在这里返回，运维不会先对一条注定失败的命令答 `y`。
    fn check(&self, ctx: &AppCtx) -> impl Future<Output = Result<(), AppErr>> + Send {
        let _ = ctx;
        std::future::ready(Ok(()))
    }

    /// 破坏性命令的确认提示里写在命令行之后的目标，例如按用户名解析到的账户 id 与库里存的写法，运维回车前能核对改的是哪一条；
    /// 在 `check` 之后、只在要提示时求值，缺省不写。解析结果写回自己的参数（如 `--id` 字段），`run` 改的就是提示里核对过的那一条；
    /// 带 `--force` 或没有终端时不提示、不求值，这些字段可能仍是空的，`run` 按同一规则自己解析，不能直接 `expect`。
    fn target(
        &mut self,
        ctx: &AppCtx,
    ) -> impl Future<Output = Result<Option<String>, AppErr>> + Send {
        let _ = ctx;
        std::future::ready(Ok(None))
    }

    /// 上下文与 `check`、Task、Resident 和 `#[dispatch]` 一样按引用给出；要带进 `tokio::spawn` 时 `ctx.clone()`。
    fn run(self, ctx: &AppCtx) -> impl Future<Output = Result<Output, AppErr>> + Send;
}

/// [`CommandRegistration::parse`] 装箱的命令值。
pub type ParsedCommand = Box<dyn Any + Send + Sync>;

/// 类型擦除后的 [`Command::check`] future，[`CommandRegistration::check`] 返回它。
pub type CommandCheck<'a> = Pin<Box<dyn Future<Output = Result<(), AppErr>> + Send + 'a>>;

/// 类型擦除后的 [`Command::target`] future，[`CommandRegistration::target`] 返回它。
pub type CommandTarget<'a> =
    Pin<Box<dyn Future<Output = Result<Option<String>, AppErr>> + Send + 'a>>;

fn not_parsed<T>() -> AppErr {
    AppErr::wiring(format_args!(
        "command arguments are not {}",
        std::any::type_name::<T>()
    ))
}

/// derive 给 [`CommandRegistration::check`]、[`CommandRegistration::target`] 与 [`CommandRegistration::run`] 的函数指针。
#[doc(hidden)]
pub struct ErasedCommand {
    pub check: for<'a> fn(&'a (dyn Any + Send + Sync), &'a AppCtx) -> CommandCheck<'a>,
    pub target: for<'a> fn(&'a mut (dyn Any + Send + Sync), &'a AppCtx) -> CommandTarget<'a>,
    pub run: fn(ParsedCommand, AppCtx) -> CommandFuture,
}

/// derive 只在这一处要求 `T: Command`：没写 `impl Command` 时编译器只报一条。
#[doc(hidden)]
pub const fn erased_entry<T: Command>() -> ErasedCommand {
    ErasedCommand {
        check: erased_check::<T>,
        target: erased_target::<T>,
        run: erased_run::<T>,
    }
}

fn erased_target<'a, T: Command>(
    parsed: &'a mut (dyn Any + Send + Sync),
    ctx: &'a AppCtx,
) -> CommandTarget<'a> {
    Box::pin(async move {
        let command = parsed.downcast_mut::<T>().ok_or_else(not_parsed::<T>)?;
        command.target(ctx).await
    })
}

fn erased_check<'a, T: Command>(
    parsed: &'a (dyn Any + Send + Sync),
    ctx: &'a AppCtx,
) -> CommandCheck<'a> {
    Box::pin(async move {
        let command = parsed.downcast_ref::<T>().ok_or_else(not_parsed::<T>)?;
        command.check(ctx).await
    })
}

/// 取回 `parse` 装箱的命令值再执行。
fn erased_run<T: Command>(parsed: ParsedCommand, ctx: AppCtx) -> CommandFuture {
    Box::pin(async move {
        let command = parsed.downcast::<T>().map_err(|_| not_parsed::<T>())?;
        command.run(&ctx).await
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
