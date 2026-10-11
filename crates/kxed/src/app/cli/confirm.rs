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
    if !console.interactive() {
        return Err(usage_error(format!(
            "\"{name}\" is destructive; pass --force to run it without a terminal"
        )));
    }
    let environment = environment()?;
    console.prompt(&format!(
        "Run \"{line}\" in environment \"{environment}\"? [y/N] "
    ));
    let answer = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map(|_| line)
    })
    .await
    .map_err(exit::failure)?
    .map_err(exit::failure)?;
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        return Ok(());
    }
    Err(exit::cancelled())
}
