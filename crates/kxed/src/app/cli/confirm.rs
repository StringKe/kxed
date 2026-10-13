use super::exit;
use super::render::Console;
use crate::AppErr;
use kxed_core::command::usage_error;

/// 破坏性命令执行前的确认：终端上问一次 `[y/N]`，只有 `y` 或 `yes` 放行；没有终端时必须带 `--force`。
/// 提示带上环境与完整命令行，运维在回车前能看到自己要对哪个环境做什么；`environment` 只在要提示时才求值。
pub(super) async fn confirm(
    console: &mut Console,
    name: &str,
    line: &str,
    environment: impl FnOnce() -> Result<String, AppErr>,
) -> Result<(), AppErr> {
    require_terminal(console, name)?;
    let environment = environment()?;
    console.prompt(&format!(
        "Run \"{line}\" in environment \"{environment}\"? [y/N] (input is not shown) "
    ));
    let answer = console.answer().await.map_err(exit::failure)?;
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        return Ok(());
    }
    Err(exit::cancelled())
}

/// 没有终端时不提示，缺 `--force` 是用法错误。分发在启动 plugin 之前先判一次，这类命令行不必等到连上存储才被拒绝。
pub(super) fn require_terminal(console: &Console, name: &str) -> Result<(), AppErr> {
    if console.interactive() {
        return Ok(());
    }
    Err(usage_error(format!(
        "\"{name}\" is destructive; pass --force to run it without a terminal"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::command::CommandExit;

    async fn asked(typed: &str) -> (Result<(), AppErr>, String) {
        let (mut console, captured) = Console::on_terminal(typed);
        let environment = || Ok("production".to_owned());
        let outcome = confirm(
            &mut console,
            "task dead purge",
            "task dead purge --all",
            environment,
        )
        .await;
        assert_eq!(captured.stdout(), "", "the prompt never reaches stdout");
        (outcome, captured.stderr())
    }

    /// 只有 `y` 与 `yes`（不分大小写）放行；`n`、空行、EOF 与其他回答都取消，以 1 退出且不带 `error:` 前缀。
    #[tokio::test]
    async fn only_y_and_yes_confirm_a_destructive_command() {
        for typed in ["y\n", "yes\n", "Y\n", " YES \n"] {
            let (outcome, prompt) = asked(typed).await;
            assert!(outcome.is_ok(), "{typed:?}");
            assert_eq!(
                prompt,
                "Run \"task dead purge --all\" in environment \"production\"? [y/N] (input is not shown) "
            );
        }
        for typed in ["n\n", "no\n", "\n", "", "yep\n", "y es\n"] {
            let (outcome, _) = asked(typed).await;
            let error = outcome.expect_err("anything but y or yes cancels");
            assert_eq!(
                error.command_exit(),
                Some(CommandExit::Cancelled),
                "{typed:?}"
            );
            assert_eq!(exit::code_of(&error), exit::FAILURE, "{typed:?}");
            let (mut console, captured) = Console::on_terminal("");
            assert_eq!(console.error(&error), exit::FAILURE);
            assert_eq!(captured.stderr(), "Cancelled.\n");
        }
    }

    /// 没有终端时不提示也不读输入，缺 `--force` 是用法错误；环境配置坏了时在提示之前按配置错误结束。
    #[tokio::test]
    async fn no_terminal_needs_force_and_a_broken_environment_stops_before_the_prompt() {
        let (mut console, captured) = Console::buffered();
        let unreachable = || -> Result<String, AppErr> { panic!("no prompt without a terminal") };
        let refused = confirm(
            &mut console,
            "task dead purge",
            "task dead purge",
            unreachable,
        )
        .await
        .expect_err("--force is required");
        assert_eq!(exit::code_of(&refused), exit::USAGE);
        assert!(refused.to_string().contains("--force"), "{refused}");
        assert_eq!(captured.stderr(), "");

        let (mut console, captured) = Console::on_terminal("y\n");
        let broken = || Err(exit::config_failure("server.http.bind is not an address"));
        let failed = confirm(&mut console, "task dead purge", "task dead purge", broken)
            .await
            .expect_err("the environment cannot be read");
        assert_eq!(exit::code_of(&failed), exit::CONFIG);
        assert_eq!(captured.stderr(), "", "nothing was asked");
    }
}
