//! 加密配置文件的两条命令：明文只经 stdout 与 stdin 进出，命令不在磁盘上写明文临时文件。

use super::{config_error, flag, ready, Builtin, BuiltinOutcome};
use crate::app::App;
use futures_util::future::BoxFuture;
use kxed_core::command::{usage_error, CommandTier, Output, ParsedArgs, Record};
use kxed_core::{AppErr, ConfigError, ExposeSecret, SecretString, MAX_CREDENTIALS_BYTES};
use std::io::{IsTerminal, Read, Write};

pub(super) const SHOW: Builtin = Builtin {
    path: &["credentials", "show"],
    about: "Print the decrypted credentials file of the selected environment byte for byte; the output contains secrets",
    args: &[],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_show,
};

pub(super) const UPDATE: Builtin = Builtin {
    path: &["credentials", "update"],
    about: "Replace the credentials file of the selected environment with the TOML read from stdin, encrypted with KXED_CREDENTIALS_KEY; an existing file must decrypt with that key",
    args: &[flag(
        "rekey",
        "Replace an existing file that KXED_CREDENTIALS_KEY cannot decrypt, to change the key",
    )],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_update,
};

const REKEY_HINT: &str =
    "nothing was written; to replace the file with one encrypted with this KXED_CREDENTIALS_KEY, pass --rekey";

fn run_show(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(show(&app, &args).map(BuiltinOutcome::ok))
}

/// 文本模式把明文原样写到 stdout，不经终端输出的控制字符清理：清理会改掉 CRLF 与字符串里的 C1、双向控制符，
/// `show | update` 往返就不再是同一份文件。`--json` 下明文是一个 JSON 字符串，转义同样不丢字符。
fn show(app: &App, args: &ParsedArgs) -> Result<Output, AppErr> {
    let plaintext = existing(app)?;
    if args.has_flag("json") {
        return Ok(Output::text(plaintext.expose_secret()));
    }
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(plaintext.expose_secret().as_bytes())
        .and_then(|()| stdout.flush())
        .map_err(AppErr::internal)?;
    Ok(Output::None)
}

fn existing(app: &App) -> Result<SecretString, AppErr> {
    let file = app.loader().credentials_file().map_err(config_error)?;
    file.read().map_err(config_error)?.ok_or_else(|| {
        config_error(ConfigError::Credentials {
            path: file.path().to_path_buf(),
            message: "does not exist; create it with `credentials update`".to_owned(),
        })
    })
}

fn run_update(app: App, args: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    Box::pin(async move {
        let plaintext = tokio::task::spawn_blocking(read_stdin)
            .await
            .map_err(AppErr::internal)??;
        update(&app, &plaintext, args.has_flag("rekey")).map(BuiltinOutcome::ok)
    })
}

/// 已有文件先要用当前密钥解得开：`{ show; printf ..; } | update` 里 `show` 因密钥不对失败时，stdin 只剩追加的一段，
/// 不拦下就会把整份 secret 换成残缺的明文。换密钥要显式写 `--rekey`。输出只有文件与环境，不回显写入的值。
pub(super) fn update(app: &App, plaintext: &SecretString, rekey: bool) -> Result<Record, AppErr> {
    let file = app.loader().credentials_file().map_err(config_error)?;
    if !rekey {
        file.read().map_err(|error| match error {
            ConfigError::Credentials { path, message } => config_error(ConfigError::Credentials {
                path,
                message: format!("{message}; {REKEY_HINT}"),
            }),
            error => config_error(error),
        })?;
    }
    file.write(plaintext.expose_secret())
        .map_err(config_error)?;
    Ok(Record::new()
        .field("file", file.path().display().to_string())
        .field("environment", file.environment().to_owned()))
}

/// 终端上直接输入的明文会显示在屏幕上，所以只收管道或重定向；空输入多半是管道前一条命令失败，写下去会清空全部 secret。
fn read_stdin() -> Result<SecretString, AppErr> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(usage_error(
            "credentials update reads the whole TOML document from stdin; pipe it, for example `./app credentials show | sed .. | ./app credentials update`",
        ));
    }
    let mut bytes = Vec::new();
    stdin
        .lock()
        .take(MAX_CREDENTIALS_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| usage_error(format!("cannot read stdin: {error}")))?;
    let text = String::from_utf8(bytes).map_err(|_| usage_error("stdin is not UTF-8"))?;
    if text.trim().is_empty() {
        return Err(usage_error(
            "stdin is empty; pipe the complete TOML document, an empty file is not written",
        ));
    }
    Ok(SecretString::from(text))
}
