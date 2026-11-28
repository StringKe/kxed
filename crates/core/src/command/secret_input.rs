//! 运维命令读密码与密钥。stdin 与 stderr 都是终端时关掉回显、提示写 stderr，stdin 是管道或重定向时读它的第一行：两条路径都不经过 argv，用的是破坏性命令确认提示的同一对 fd 与同一判定，不要求进程有控制终端。
//! 确认提示在命令体之前已经读完自己那一行，其后已到达的输入在关回显时丢弃，操作者在提示出现之后输入。

use super::usage_error;
use crate::handler::AppErr;
use crate::{ExposeSecret, SecretString};
use std::io::{BufRead, IsTerminal, Stdin, Write};

/// 终端上输两次并比对，输错不会落成一个没人知道的密码；管道下只有一行，调用方对内容负责。
/// `min_chars` 写进提示，运维在输入之前就知道长度要求。
pub async fn prompt_password(min_chars: usize) -> Result<SecretString, AppErr> {
    const WHAT: &str = "password";
    let stdin = std::io::stdin();
    if !prompting(stdin.is_terminal(), std::io::stderr().is_terminal(), WHAT)? {
        return piped(WHAT).await;
    }
    // 守卫留在这个 future 里：命令被信号打断时 future 被丢弃，回显随之恢复，不必等阻塞中的读返回。
    let _hidden = hidden(&stdin, WHAT)?;
    let first = prompted(format!("Password (at least {min_chars} characters): ")).await?;
    let again = prompted("Confirm password: ".to_owned()).await?;
    matching(first, again)
}

/// 只输一次的密钥：终端上关回显提示 `label`，管道下读第一行；`what` 写进报错。
pub async fn prompt_secret(what: &'static str, label: &str) -> Result<SecretString, AppErr> {
    let stdin = std::io::stdin();
    if !prompting(stdin.is_terminal(), std::io::stderr().is_terminal(), what)? {
        return piped(what).await;
    }
    let _hidden = hidden(&stdin, what)?;
    prompted(label.to_owned()).await
}

#[cfg(unix)]
fn hidden(stdin: &Stdin, _what: &str) -> Result<super::EchoOff, AppErr> {
    super::EchoOff::on(std::os::fd::AsFd::as_fd(stdin)).map_err(terminal_error)
}

/// 关回显只实现了 Unix 的 termios；其他平台不在终端上明文回显密钥，改从 stdin 管道读。
#[cfg(not(unix))]
fn hidden(_stdin: &Stdin, what: &str) -> Result<(), AppErr> {
    Err(usage_error(format!(
        "hidden terminal input is only available on Unix; pipe the {what} on stdin"
    )))
}

/// 提示输入（true）还是读管道（false）。stdin 是终端而 stderr 被重定向时提示写不到终端上，命令会在一块没有提示的屏幕上等输入，所以按用法错误拒绝。
fn prompting(stdin_terminal: bool, stderr_terminal: bool, what: &str) -> Result<bool, AppErr> {
    if stdin_terminal && !stderr_terminal {
        return Err(usage_error(format!(
            "the prompt for the {what} is written to stderr, which is not a terminal; do not redirect stderr, or pass the {what} on stdin"
        )));
    }
    Ok(stdin_terminal)
}

fn matching(first: SecretString, again: SecretString) -> Result<SecretString, AppErr> {
    if first.expose_secret() != again.expose_secret() {
        return Err(usage_error("the two passwords do not match"));
    }
    Ok(first)
}

fn terminal_error(error: std::io::Error) -> AppErr {
    usage_error(format!("cannot read from the terminal: {error}"))
}

async fn prompted(label: String) -> Result<SecretString, AppErr> {
    let line = tokio::task::spawn_blocking(move || {
        read_secret(&mut std::io::stdin().lock(), &mut std::io::stderr(), &label)
    })
    .await
    .map_err(AppErr::internal)?
    .map_err(terminal_error)?;
    if line.expose_secret().is_empty() {
        return Err(usage_error("nothing was entered"));
    }
    Ok(line)
}

async fn piped(what: &'static str) -> Result<SecretString, AppErr> {
    let line = tokio::task::spawn_blocking(|| {
        read_secret(&mut std::io::stdin().lock(), &mut std::io::sink(), "")
    })
    .await
    .map_err(AppErr::internal)?
    .map_err(|error| usage_error(format!("cannot read the {what} from stdin: {error}")))?;
    if line.expose_secret().is_empty() {
        return Err(usage_error(format!("stdin is empty; pipe the {what}")));
    }
    Ok(line)
}

/// 提示写到 `prompts`，再从 `input` 读一行；读到的行原地截掉换行后交给 `SecretString`，不留明文副本。EOF 得到空串。
fn read_secret(
    input: &mut impl BufRead,
    prompts: &mut impl Write,
    label: &str,
) -> std::io::Result<SecretString> {
    prompts.write_all(label.as_bytes())?;
    prompts.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    line.truncate(line.trim_end_matches(['\r', '\n']).len());
    Ok(SecretString::from(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::CommandExit;
    use std::io::Cursor;

    fn typed(input: &str, label: &str) -> (String, String) {
        let mut prompts = Vec::new();
        let secret = read_secret(&mut Cursor::new(input), &mut prompts, label).expect("read");
        let prompts = String::from_utf8(prompts).expect("utf-8 prompt");
        (secret.expose_secret().to_owned(), prompts)
    }

    /// 提示先于读取写出且不带读到的内容；每次只取一行，行尾的 LF 与 CRLF 都截掉，EOF 是空串。
    #[test]
    fn a_secret_is_one_line_and_the_prompt_never_carries_it() {
        let (secret, prompts) = typed("correct horse\r\nsecond line\n", "Password: ");
        assert_eq!(secret, "correct horse");
        assert_eq!(prompts, "Password: ");
        assert_eq!(typed("no newline", "").0, "no newline");
        assert_eq!(typed("", "Password: ").0, "");

        let mut input = Cursor::new("first\nagain\n");
        let mut prompts = Vec::new();
        let first = read_secret(&mut input, &mut prompts, "Password: ").expect("first");
        let again = read_secret(&mut input, &mut prompts, "Confirm password: ").expect("again");
        assert_eq!(first.expose_secret(), "first");
        assert_eq!(again.expose_secret(), "again");
        assert_eq!(prompts, b"Password: Confirm password: ");
    }

    /// stdin 决定提示还是读管道；stdin 是终端而 stderr 不是时提示不可见，按用法错误拒绝，不去读终端。
    #[test]
    fn a_prompt_needs_both_stdin_and_stderr_on_a_terminal() {
        assert!(prompting(true, true, "password").expect("both terminals"));
        assert!(!prompting(false, true, "password").expect("piped stdin"));
        assert!(!prompting(false, false, "password").expect("piped stdin"));
        let refused = prompting(true, false, "password").expect_err("an invisible prompt");
        assert_eq!(refused.command_exit(), Some(CommandExit::Usage));
        assert!(refused.to_string().contains("stderr"), "{refused}");
    }

    /// 两次输入不一致是用法错误，密码不会落成其中任何一个。
    #[test]
    fn two_different_passwords_are_refused() {
        let secret = |text: &str| SecretString::from(text.to_owned());
        let kept = matching(secret("same-password"), secret("same-password")).expect("equal");
        assert_eq!(kept.expose_secret(), "same-password");
        let refused = matching(secret("one-password"), secret("another")).expect_err("differ");
        assert_eq!(refused.command_exit(), Some(CommandExit::Usage));
        assert!(!refused.to_string().contains("another"), "{refused}");
    }
}
