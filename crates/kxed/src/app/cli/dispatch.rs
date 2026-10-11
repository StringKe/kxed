use super::builtin::{BuiltinOutcome, CONFIG_CHECK};
use super::confirm::confirm;
use super::globals::{Globals, Scanned, FORCE};
use super::render::Console;
use super::tree::{self, Entry, Resolved, Tree, SERVE};
use super::{args, exit};
use crate::runtime::metrics::build_info::{KXED_VERSION, UNKNOWN_VERSION};
use crate::{App, AppCtx, AppErr};
use clap::error::ErrorKind;
use kxed_core::command::{offline_state, usage_error, CommandTier, ParsedArgs};
use std::ffi::OsString;
use std::future::Future;
use std::path::Path;

/// 分发结果：启动服务（已应用 `--env`），或命令已执行完、结果已写出，只剩退出码。
pub(crate) enum Dispatched {
    Serve(Box<App>),
    Exit(u8),
}

/// 解析出的一条命令与它的执行选项。
struct Invocation {
    entry: Entry,
    parsed: ParsedArgs,
    globals: Globals,
    force: bool,
    /// 程序名之后的原始命令行，确认提示照它回显。
    line: String,
}

/// argv 含程序名。没有参数、只有全局选项或第一个命令是 `serve` 时启动服务；否则按命令树解析并执行一条命令。
pub(crate) async fn dispatch(app: App, argv: Vec<OsString>, console: &mut Console) -> Dispatched {
    if argv.len() <= 1 {
        return Dispatched::Serve(Box::new(app));
    }
    let scanned = Scanned::scan(&argv);
    console.configure(scanned.json, scanned.color);
    let readers = app.command_readers();
    let tree = Tree::collect(&readers);
    // 冲突的声明不进树，clap 只会把它报成缺子命令，所以先于解析判定。
    // `config check` 把冲突列为报告里的错误并以 78 结束，CI 预检能看到全部问题。
    let runs_command = scanned
        .words
        .first()
        .is_some_and(|word| word != SERVE && word != "help");
    if runs_command && !tree.conflicts().is_empty() && !scanned.names(&CONFIG_CHECK) {
        let error = exit::conflict(tree.conflicts().join("; "));
        return Dispatched::Exit(console.error(&error));
    }
    let mut command = tree.command(program(&argv), version(&app));
    let matches = match command.try_get_matches_from_mut(argv.iter()) {
        Ok(matches) => matches,
        Err(error) => {
            let note = (error.kind() == ErrorKind::InvalidSubcommand)
                .then(|| tree::unregistered(&scanned.words, &readers))
                .flatten();
            return Dispatched::Exit(console.clap_error(&error, note.as_deref()));
        }
    };
    let (entry, leaf) = match tree.resolve(&matches) {
        Resolved::Serve(leaf) => {
            return match with_environment(app, Globals::from_matches(leaf).env) {
                Ok(app) => Dispatched::Serve(Box::new(app)),
                Err(error) => Dispatched::Exit(console.error(&error)),
            };
        }
        Resolved::Run(entry, leaf) => (entry, leaf),
    };
    let globals = Globals::from_matches(leaf);
    console.configure(globals.json, globals.color);
    let invocation = Invocation {
        entry,
        parsed: args::parsed(entry.args(), leaf),
        globals,
        force: entry.destructive() && leaf.get_flag(FORCE),
        line: line(&argv),
    };
    match run(app, invocation, console).await {
        Ok(outcome) => {
            console.output(&outcome.output);
            Dispatched::Exit(outcome.code)
        }
        Err(error) => Dispatched::Exit(console.error(&error)),
    }
}

async fn run(
    mut app: App,
    invocation: Invocation,
    console: &mut Console,
) -> Result<BuiltinOutcome, AppErr> {
    let Invocation {
        entry,
        mut parsed,
        globals,
        force,
        line,
    } = invocation;
    // `config check` 自己报告日志变量的错误：它要在未改动的日志设置上判定，并照常输出整份报告。
    if entry.path() != CONFIG_CHECK {
        app.install_command_logging(globals.verbose)
            .map_err(exit::config_failure)?;
    }
    let app = with_environment(app, globals.env)?;
    let name = entry.name();
    if entry.destructive() && !force {
        let environment = || {
            let repository = app.loader().load().map_err(exit::config_failure)?;
            Ok(repository.environment().to_owned())
        };
        confirm(console, &name, &line, environment).await?;
    }
    kxed_core::install_handler_panic_hook();
    let decl = match entry {
        Entry::Builtin(builtin) => {
            if globals.json {
                parsed.set_flag("json");
            }
            return catch(&name, (builtin.run)(app, parsed)).await;
        }
        Entry::Decl(decl) => decl,
    };
    let command = (decl.parse)(&parsed).map_err(|error| usage_error(error.to_string()))?;
    match entry.tier() {
        CommandTier::Offline => {
            let repository = app.loader().load().map_err(exit::config_failure)?;
            let state = offline_state(repository).map_err(exit::failure)?;
            let output = catch(&name, (decl.run)(command, AppCtx::new(state))).await?;
            Ok(BuiltinOutcome::ok(output))
        }
        CommandTier::Boot => {
            app.run_booted(&name, move |context| (decl.run)(command, context))
                .await
        }
    }
}

async fn catch<T>(
    name: &str,
    future: impl Future<Output = Result<T, AppErr>>,
) -> Result<T, AppErr> {
    kxed_core::catch_handler_panic("command", future)
        .await
        .map_err(|caught| exit::panicked(name, caught.location.as_deref()))?
}

fn with_environment(mut app: App, environment: Option<String>) -> Result<App, AppErr> {
    if let Some(environment) = environment {
        let loader = app.config_loader.take().unwrap_or_default();
        let loader = loader
            .environment(environment)
            .map_err(exit::config_failure)?;
        app.config_loader = Some(loader);
    }
    Ok(app)
}

fn program(argv: &[OsString]) -> String {
    argv.first()
        .and_then(|program| Path::new(program).file_name())
        .map_or_else(
            || "app".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
}

fn line(argv: &[OsString]) -> String {
    let words: Vec<String> = argv
        .iter()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    words.join(" ")
}

/// `--version` 同时给出应用版本与 kxed 版本。
fn version(app: &App) -> String {
    let app_version = app.version.as_deref().unwrap_or(UNKNOWN_VERSION);
    format!("{app_version} (kxed {KXED_VERSION})")
}
