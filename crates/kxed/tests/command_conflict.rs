#![cfg(feature = "testing")]
//! 命令树冲突：同一路径声明两次、一条路径既是命令又是组、应用命令占用内建命令。独立的测试 binary，
//! inventory 里的冲突声明不影响其他测试。分发任何命令都以 70 拒绝，预检把每条冲突列为一条错误。

use kxed::prelude::*;

mod first {
    use kxed::prelude::*;

    #[derive(Command)]
    #[command(name = "orders replay")]
    pub struct Replay {}

    impl Command for Replay {
        async fn run(self, _: &AppCtx) -> Result<Output, AppErr> {
            Ok(Output::text("first"))
        }
    }
}

mod second {
    use kxed::prelude::*;

    #[derive(Command)]
    #[command(name = "orders replay")]
    pub struct Replay {}

    impl Command for Replay {
        async fn run(self, _: &AppCtx) -> Result<Output, AppErr> {
            Ok(Output::text("second"))
        }
    }
}

#[derive(Command)]
#[command(name = "orders")]
struct Orders {}

impl Command for Orders {
    async fn run(self, _: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text("orders"))
    }
}

#[derive(Command)]
#[command(name = "about", offline)]
struct About {}

impl Command for About {
    async fn run(self, _: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text("about"))
    }
}

/// 应用可以往内建组里加命令，`task export` 本身不冲突。
#[derive(Command)]
#[command(name = "task export")]
struct TaskExport {}

impl Command for TaskExport {
    async fn run(self, _: &AppCtx) -> Result<Output, AppErr> {
        Ok(Output::text("export"))
    }
}

const DUPLICATE: &str = "command \"orders replay\" is declared by command_conflict::first::Replay and command_conflict::second::Replay";

fn app() -> App {
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .expect("override");
    App::new().without_logging().config(loader)
}

fn mentions(text: &str, path: &str, sources: &[&str]) -> bool {
    text.lines().any(|line| {
        line.contains(&format!("command \"{path}\""))
            && sources.iter().all(|source| line.contains(source))
    })
}

fn assert_all_conflicts(text: &str) {
    assert!(text.contains(DUPLICATE), "{text}");
    assert!(
        mentions(
            text,
            "orders",
            &[
                "command_conflict::Orders",
                "command_conflict::first::Replay"
            ]
        ) || mentions(
            text,
            "orders",
            &[
                "command_conflict::Orders",
                "command_conflict::second::Replay"
            ]
        ),
        "leaf and group: {text}"
    );
    assert!(
        mentions(text, "about", &["kxed", "command_conflict::About"]),
        "builtin: {text}"
    );
    assert!(!text.contains("task export"), "{text}");
}

#[kxed::tokio::test]
async fn every_dispatch_exits_70_and_names_both_declarations() {
    // 裸 `orders` 是被冲突挤出命令树的叶子：也要报冲突，不能被当成缺子命令的用法错误。
    for argv in [
        &["orders", "replay"][..],
        &["orders"][..],
        &["orders", "--help"][..],
        &["about"][..],
        &["task", "export"][..],
        &["--env", "test", "task", "export"][..],
    ] {
        let outcome = app().call(argv.iter().copied()).await;
        assert_eq!(outcome.code, 70, "{argv:?}: {}", outcome.stderr);
        assert!(outcome.stdout.is_empty(), "{argv:?}: {}", outcome.stdout);
        assert_all_conflicts(&outcome.stderr);
    }
}

#[kxed::tokio::test]
async fn the_config_check_lists_each_conflict_and_exits_78() {
    let report = app().check_config();
    assert!(!report.is_ok(), "{report}");
    assert_all_conflicts(&report.errors.join("\n"));

    let outcome = app().call(["config", "check"]).await;
    assert_eq!(outcome.code, 78, "{}\n{}", outcome.stdout, outcome.stderr);
    assert!(
        outcome.stdout.starts_with("config check: FAIL"),
        "{}",
        outcome.stdout
    );
    assert_all_conflicts(&outcome.stdout);
}
