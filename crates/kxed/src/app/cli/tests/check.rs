//! `Command::check` 在分发里的次序：先于破坏性命令的确认提示，失败时不提示也不执行命令体；没有终端又缺 `--force` 时连它也不执行。
//! `Command::target` 解析到的目标写进提示，写回参数的结果带到 `run`。离线档与启动档（经 `App::run_booted` 启动全部 plugin）是同一次序。

use super::super::dispatch::{Invocation, run};
use super::super::exit;
use super::super::globals::Globals;
use super::super::render::Console;
use super::super::tree::Entry;
use crate::app::config_check_tests::runtime_with;
use crate::{App, AppCtx, AppErr};
use kxed_core::command::{
    ArgError, Command, CommandExit, CommandRegistration, CommandTier, ErasedCommand, Output,
    ParsedArgs, ParsedCommand, erased_entry,
};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static TARGET_EXISTS: AtomicBool = AtomicBool::new(false);
static CHECKED: AtomicU32 = AtomicU32::new(0);
static RAN: AtomicU32 = AtomicU32::new(0);
static RAN_ON: AtomicU32 = AtomicU32::new(0);

/// 目标不存在时 `check` 以 404 失败；`target` 把解析到的 id 写回 `resolved`，`run` 记下它执行的是哪一条。
struct DropTarget {
    resolved: Option<u32>,
}

impl Command for DropTarget {
    async fn check(&self, _: &AppCtx) -> Result<(), AppErr> {
        CHECKED.fetch_add(1, Ordering::SeqCst);
        if TARGET_EXISTS.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(AppErr::new(
                kxed_core::http::StatusCode::NOT_FOUND,
                "the target does not exist",
            ))
        }
    }

    async fn target(&mut self, _: &AppCtx) -> Result<Option<String>, AppErr> {
        self.resolved = Some(7);
        Ok(Some("target 7 \"stored\"".to_owned()))
    }

    async fn run(self, _: &AppCtx) -> Result<Output, AppErr> {
        RAN.fetch_add(1, Ordering::SeqCst);
        RAN_ON.store(self.resolved.unwrap_or(0), Ordering::SeqCst);
        Ok(Output::None)
    }
}

fn parse(_: &ParsedArgs) -> Result<ParsedCommand, ArgError> {
    Ok(Box::new(DropTarget { resolved: None }))
}

const ERASED: ErasedCommand = erased_entry::<DropTarget>();

/// 不经 inventory 登记：这两条声明只在本文件里出现，别的用例看到的命令树不变。
const fn drop_decl(path: &'static [&'static str], tier: CommandTier) -> CommandRegistration {
    CommandRegistration {
        path,
        about: "Drop the target",
        long_about: "",
        args: &[],
        tier,
        destructive: true,
        owners: &[],
        source: "kxed::app::cli::tests::check::DropTarget",
        parse,
        check: ERASED.check,
        target: ERASED.target,
        run: ERASED.run,
    }
}

static OFFLINE_DROP: CommandRegistration =
    drop_decl(&["check-order", "drop"], CommandTier::Offline);
static BOOTED_DROP: CommandRegistration =
    drop_decl(&["check-order", "booted-drop"], CommandTier::Boot);

/// 返回命令的结局、写到 stderr 的内容，以及这一次里 `check` 与命令体各执行了几次。
async fn dropped(
    registration: &'static CommandRegistration,
    console: (Console, super::super::render::Captured),
    force: bool,
) -> Attempt {
    dropped_with(registration, console, ParsedArgs::new(), force).await
}

async fn dropped_with(
    registration: &'static CommandRegistration,
    console: (Console, super::super::render::Captured),
    parsed: ParsedArgs,
    force: bool,
) -> Attempt {
    let (mut console, captured) = console;
    let (checked, ran) = (CHECKED.load(Ordering::SeqCst), RAN.load(Ordering::SeqCst));
    let invocation = Invocation {
        entry: Entry::Registration(registration),
        parsed,
        globals: Globals::default(),
        force,
        line: registration.path.join(" "),
    };
    let app = App::new().without_logging().config(runtime_with(&[]));
    let outcome = Box::pin(run(app, invocation, &mut console)).await.map(drop);
    Attempt {
        outcome,
        prompt: captured.stderr(),
        checked: CHECKED.load(Ordering::SeqCst) - checked,
        ran: RAN.load(Ordering::SeqCst) - ran,
    }
}

struct Attempt {
    outcome: Result<(), AppErr>,
    prompt: String,
    checked: u32,
    ran: u32,
}

/// 两档共用计数器，所以在一个用例里依次走：启动档每一步都真的启动并停掉全部 plugin。
#[tokio::test]
async fn check_runs_before_the_prompt_and_the_prompt_before_the_command() {
    for registration in [&OFFLINE_DROP, &BOOTED_DROP] {
        let name = registration.path.join(" ");
        // 目标不存在：答 y 也轮不到，提示没有写出。
        TARGET_EXISTS.store(false, Ordering::SeqCst);
        for force in [false, true] {
            let missing = dropped(registration, Console::on_terminal("y\n"), force).await;
            let error = missing.outcome.expect_err("the target does not exist");
            assert_eq!(
                error.status(),
                kxed_core::http::StatusCode::NOT_FOUND,
                "{error}"
            );
            assert_eq!(
                missing.prompt, "",
                "{name}, force {force}: nothing was asked"
            );
            assert_eq!((missing.checked, missing.ran), (1, 0), "{name}, {force}");
        }

        // 目标存在：校验通过后才提示，答 n 时命令体不执行。
        TARGET_EXISTS.store(true, Ordering::SeqCst);
        let declined = dropped(registration, Console::on_terminal("n\n"), false).await;
        let error = declined.outcome.expect_err("declined");
        assert_eq!(error.command_exit(), Some(CommandExit::Cancelled), "{name}");
        assert!(declined.prompt.contains("[y/N]"), "{}", declined.prompt);
        assert_eq!((declined.checked, declined.ran), (1, 0), "{name}");

        let confirmed = dropped(registration, Console::on_terminal("y\n"), false).await;
        assert!(confirmed.outcome.is_ok(), "{name}");
        assert!(confirmed.prompt.contains(&name), "{}", confirmed.prompt);
        let resolved = format!("\"{name}\" (target 7 \"stored\") in environment");
        assert!(confirmed.prompt.contains(&resolved), "{}", confirmed.prompt);
        assert_eq!((confirmed.checked, confirmed.ran), (1, 1), "{name}");
        assert_eq!(
            RAN_ON.load(Ordering::SeqCst),
            7,
            "{name}: run acts on the confirmed target"
        );

        let forced = dropped(registration, Console::buffered(), true).await;
        assert!(forced.outcome.is_ok(), "{name}");
        assert_eq!(forced.prompt, "", "{name}: --force does not ask");
        assert_eq!((forced.checked, forced.ran), (1, 1), "{name}");
        assert_eq!(
            RAN_ON.load(Ordering::SeqCst),
            0,
            "{name}: target only runs before a prompt"
        );

        // 没有终端又缺 --force 是用法错误，在校验之前返回；启动档连 plugin 都没有启动。
        let refused = dropped(registration, Console::buffered(), false).await;
        let error = refused.outcome.expect_err("--force is required");
        assert_eq!(exit::code_of(&error), exit::USAGE, "{name}");
        assert_eq!((refused.checked, refused.ran), (0, 0), "{name}");

        // 传入 --dry-run 时无副作用：即使无终端且未带 --force 也跳过确认直接运行。
        for flag in ["dry-run", "dry_run"] {
            let mut parsed = ParsedArgs::new();
            parsed.set_flag(flag);
            let dry = dropped_with(registration, Console::buffered(), parsed, false).await;
            assert!(dry.outcome.is_ok(), "{name} ({flag})");
            assert_eq!(dry.prompt, "", "{name} ({flag}): dry-run does not ask");
            assert_eq!((dry.checked, dry.ran), (1, 1), "{name} ({flag})");
        }
    }
}
