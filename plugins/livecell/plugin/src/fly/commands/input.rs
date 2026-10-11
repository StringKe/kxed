//! 密码与 TOTP 密钥的读取。终端上不回显地提示输入，管道与重定向下读 stdin 的第一行：两条路径都不经过 argv，
//! 破坏性命令的确认提示在命令体之前已经读完自己那一行，与这里不冲突。

use kxed_core::command::usage_error;
use kxed_core::{AppErr, ExposeSecret, SecretString};
use std::io::IsTerminal;

/// 终端上输两次并比对，输错不会落成一个没人知道的密码；管道下只有一行，调用方对内容负责。
pub(super) async fn password() -> Result<SecretString, AppErr> {
    if !std::io::stdin().is_terminal() {
        return piped("password").await;
    }
    let first = prompt("Password: ").await?;
    let again = prompt("Confirm password: ").await?;
    if first.expose_secret() != again.expose_secret() {
        return Err(usage_error("the two passwords do not match"));
    }
    Ok(first)
}

pub(super) async fn totp_secret() -> Result<SecretString, AppErr> {
    if std::io::stdin().is_terminal() {
        prompt("Base32 TOTP secret: ").await
    } else {
        piped("base32 TOTP secret").await
    }
}

/// 提示写到控制终端并关掉回显，输入不进 stdout，也不留在滚动缓冲里。
async fn prompt(label: &'static str) -> Result<SecretString, AppErr> {
    let line = tokio::task::spawn_blocking(move || rpassword::prompt_password(label))
        .await
        .map_err(AppErr::internal)?
        .map_err(|error| usage_error(format!("cannot read from the terminal: {error}")))?;
    if line.is_empty() {
        return Err(usage_error("nothing was entered"));
    }
    Ok(SecretString::from(line))
}

/// 读到的行原地截掉换行后交给 `SecretString`，不留明文副本。
async fn piped(what: &'static str) -> Result<SecretString, AppErr> {
    let mut line = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map(|_| line)
    })
    .await
    .map_err(AppErr::internal)?
    .map_err(|error| usage_error(format!("cannot read the {what} from stdin: {error}")))?;
    line.truncate(line.trim_end_matches(['\r', '\n']).len());
    if line.is_empty() {
        return Err(usage_error(format!("stdin is empty; pipe the {what}")));
    }
    Ok(SecretString::from(line))
}
