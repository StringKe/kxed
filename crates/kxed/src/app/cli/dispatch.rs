use super::builtin::{BuiltinOutcome, CONFIG_CHECK};
use super::confirm::{confirm, require_terminal};
use super::globals::{FORCE, Globals, Scanned, refused_by_serve};
use super::render::Console;
use super::tree::{self, Entry, Resolved, Tree};
use super::{args, exit};
use crate::server::metrics::build_info::{KXED_VERSION, UNKNOWN_VERSION};
use crate::{App, AppCtx, AppErr};
use clap::error::ErrorKind;
use kxed_core::command::{
    CommandTier, JSON_OPTION, ParsedArgs, RESERVED_ROOTS, offline_state, usage_error,
};
use std::cell::Cell;
use std::ffi::OsString;
use std::future::Future;
use std::path::Path;

/// 分发结果：启动服务（已应用 `--env`），或命令已执行完、结果已写出，只剩退出码。
pub(crate) enum Dispatched {
    Serve(Box<App>),
    Exit(u8),
}

/// 解析出的一条命令与它的执行选项。
pub(super) struct Invocation {
    pub(super) entry: Entry,
    pub(super) parsed: ParsedArgs,
    pub(super) globals: Globals,
    pub(super) force: bool,
    /// 程序名之后的原始命令行，确认提示照它回显。
    pub(super) line: String,
}

/// argv 含程序名。没有参数、只有全局选项或第一个命令是 `serve` 时启动服务；否则按命令树解析并执行一条命令。
pub(crate) async fn dispatch(app: App, argv: Vec<OsString>, console: &mut Console) -> Dispatched {
    Box::pin(dispatch_inner(app, argv, console)).await
}

async fn dispatch_inner(app: App, argv: Vec<OsString>, console: &mut Console) -> Dispatched {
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
        .is_some_and(|word| !RESERVED_ROOTS.contains(&word.as_str()));
    if runs_command && !tree.conflicts().is_empty() && !scanned.names(&CONFIG_CHECK) {
        let error = exit::conflict(tree.conflicts().join("; "));
        return Dispatched::Exit(console.error(&error));
    }
    let mut command = tree.command(program(&argv), version(&app));
    let matches = match command.try_get_matches_from_mut(argv.iter()) {
        Ok(matches) => matches,
        Err(error) => {
            let note = (error.kind() == ErrorKind::InvalidSubcommand)
                .then(|| {
                    tree::unregistered(&scanned.words, &readers)
                        .or_else(|| tree::missing_feature(&scanned.words, &readers))
                })
                .flatten();
            return Dispatched::Exit(console.clap_error(&error, note.as_deref()));
        }
    };
    let (entry, leaf) = match tree.resolve(&matches) {
        Resolved::Serve(leaf) => {
            if let Some(option) = refused_by_serve(leaf) {
                let error = usage_error(format!(
                    "--{option} applies to commands; serve writes logs and no result (KXED_LOG_FORMAT=json selects JSON logs)"
                ));
                return Dispatched::Exit(console.error(&error));
            }
            let globals = Globals::from_matches(&matches, leaf);
            return match with_config_options(app, &globals) {
                Ok(mut app) => {
                    app.log_verbosity = globals.verbose;
                    Dispatched::Serve(Box::new(app))
                }
                Err(error) => Dispatched::Exit(console.error(&error)),
            };
        }
        Resolved::Run(entry, leaf) => (entry, leaf),
    };
    let globals = Globals::from_matches(&matches, leaf);
    console.configure(globals.json, globals.color);
    let invocation = Invocation {
        entry,
        parsed: args::parsed(entry.args(), leaf),
        globals,
        force: entry.destructive() && leaf.get_flag(FORCE),
        line: line(&argv),
    };
    let running = &mut *console;
    let (result, queried) = PRESENCE_QUERIED
        .scope(Cell::new(false), async move {
            let result = Box::pin(run(app, invocation, running)).await;
            (result, PRESENCE_QUERIED.with(Cell::get))
        })
        .await;
    let presence = queried.then(|| presence_note(entry));
    match result {
        // 结果先写出；停机收尾失败的说明跟在后面，退出码按它给。
        Ok(outcome) => {
            console.output(&outcome.output);
            if let Some(note) = &presence {
                console.note(note);
            }
            Dispatched::Exit(match &outcome.after {
                Some(error) => console.error(error),
                None => outcome.code,
            })
        }
        Err(error) => {
            let note = process_note(entry, &error).or(presence);
            Dispatched::Exit(console.error_with_note(&error, note.as_deref()))
        }
    }
}

tokio::task_local! {
    /// 本次分发的命令体是否调用过在线查询；命令体与分发在同一个 task 里执行。
    static PRESENCE_QUERIED: Cell<bool>;
}

/// `AppCtxPresence` 的查询调用它：在分发的命令里记下一次，命令结束后写一行 note；服务进程与测试 harness 里什么都不做。
pub(crate) fn note_presence_query() {
    let _ = PRESENCE_QUERIED.try_with(|queried| queried.set(true));
}

/// 在线查询不报错，只是看不到任何连接：返回值照常，note 说明原因与改法。
fn presence_note(entry: Entry) -> String {
    format!(
        "\"{}\" ran online queries in a command process, which has no client connections: is_online, online_count, topic_members and topic_presence see only this process and report nobody online; read presence in a serving process, for example in the run of a Task",
        entry.name()
    )
}

/// 命令进程里 `push`、`broadcast`、要在本机执行订阅者的 `emit`、Resident 调用与 `#[dispatch]` 被拒绝时各自的 code。
const REFUSED_IN_COMMAND_PROCESS: [&str; 3] = ["closed", "resident_closed", "dispatch_no_executor"];

/// 错误本身只说服务不可用，改法要另说：离线命令里用到要 plugin 的能力是去掉 `offline`；
/// 启动档命令里的出站投递与调用被拒，是因为命令进程没有连接也不在集群里，改法是提交 Task 让服务进程去做。
fn process_note(entry: Entry, error: &AppErr) -> Option<String> {
    if error.code() == Some("rpc_placement_conflict") {
        return kxed_runtime::procedure::placement_remediation();
    }
    if !matches!(entry, Entry::Registration(_)) {
        return None;
    }
    if entry.tier() == CommandTier::Offline {
        return (exit::code_of(error) == exit::UNAVAILABLE).then(|| {
            format!(
                "\"{}\" is an offline command: no plugin is started, so Task, Event, Resident and plugin state are unavailable in it; if it needs them, remove `offline` from its command attribute",
                entry.name()
            )
        });
    }
    let refused = error
        .code()
        .is_some_and(|code| REFUSED_IN_COMMAND_PROCESS.contains(&code));
    refused.then(|| {
        format!(
            "\"{}\" runs in a command process, which has no client connections, hosts no Resident, runs no #[dispatch] function or event subscriber and is not part of the cluster: push, broadcast, Resident calls, #[dispatch] calls and an emit to default or every_process subscribers are refused in it; submit a Task and let a serving process do the work (an event reaches its durable subscribers, and all subscribers when emitted with .within(..))",
            entry.name()
        )
    })
}

pub(super) async fn run(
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
    let app = with_config_options(app, &globals)?;
    let name = entry.name();
    kxed_core::install_handler_panic_hook();
    let registration = match entry {
        Entry::Builtin(builtin) => {
            if globals.json {
                parsed.set_flag(JSON_OPTION);
            }
            return catch(&name, (builtin.run)(app, parsed)).await;
        }
        Entry::Registration(registration) => registration,
    };
    // 参数先于确认校验：写错的命令行以 64 结束，不会先让运维对一条跑不了的命令答 y。
    let command = (registration.parse)(&parsed).map_err(|error| usage_error(error.to_string()))?;
    let dry_run = is_dry_run(entry, &parsed);
    let confirming = registration.destructive && !force && !dry_run;
    if confirming {
        require_terminal(console, &name)?;
    }
    if dry_run {
        console.dry_run_notice();
    }
    let loader = app.loader();
    let prompted = name.clone();
    // `Command::check` 先于确认：目标不存在这类错误在提示之前返回。确认先于命令体：答 n 时什么都没有改。
    let body = move |context: AppCtx| async move {
        let mut command = command;
        (registration.check)(&*command, &context).await?;
        if confirming {
            let target = (registration.target)(&mut *command, &context).await?;
            let environment = || {
                let repository = loader.load().map_err(exit::config_failure)?;
                Ok(repository.environment().to_owned())
            };
            confirm(console, &prompted, &line, target, environment).await?;
        }
        (registration.run)(command, context).await
    };
    match entry.tier() {
        CommandTier::Offline => {
            let repository = app.loader().load().map_err(exit::config_failure)?;
            let state = offline_state(repository).map_err(exit::failure)?;
            let plugin_builtins = app.serves_plugin_procedures();
            let api_version = app.api_version.unwrap_or(1);
            state
                .insert(
                    "kxed",
                    kxed_runtime::procedure::RpcDescribeMeta {
                        api_version,
                        plugin_builtins,
                    },
                )
                .map_err(exit::failure)?;
            let output = catch(&name, body(AppCtx::new(state))).await?;
            Ok(BuiltinOutcome::ok(output))
        }
        _ => app.run_booted(&name, body).await,
    }
}

/// 演练参数无副作用：自动跳过破坏性确认与 `--force` 要求。
fn is_dry_run(entry: Entry, parsed: &ParsedArgs) -> bool {
    parsed.has_flag("dry-run")
        || parsed.has_flag("dry_run")
        || entry
            .args()
            .iter()
            .any(|spec| spec.long == Some("dry-run") && parsed.has_flag(spec.name))
}

async fn catch<T>(
    name: &str,
    future: impl Future<Output = Result<T, AppErr>>,
) -> Result<T, AppErr> {
    kxed_core::catch_handler_panic(("command", String::from(name)), future)
        .await
        .map_err(|caught| exit::panicked(name, caught.location.as_deref()))?
}

fn with_config_options(mut app: App, globals: &Globals) -> Result<App, AppErr> {
    if globals.env.is_none() && globals.config_dir.is_none() && globals.env_file.is_none() {
        return Ok(app);
    }
    let mut loader = app.config_loader.take().unwrap_or_default();
    if let Some(config_dir) = &globals.config_dir {
        loader = loader.config_dir(config_dir.clone());
    }
    if let Some(env_file) = &globals.env_file {
        loader = loader.env_file(env_file.clone());
    }
    if let Some(environment) = &globals.env {
        loader = loader
            .environment(environment.clone())
            .map_err(exit::config_failure)?;
    }
    app.config_loader = Some(loader);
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
