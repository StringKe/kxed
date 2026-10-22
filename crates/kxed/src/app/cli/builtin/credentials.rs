//! 加密配置文件的两条命令：明文只经 stdout 与 stdin 进出，命令不在磁盘上写明文临时文件。

use super::{config_error, ready, Builtin, BuiltinOutcome};
use crate::app::App;
use futures_util::future::BoxFuture;
use kxed_core::command::{usage_error, CommandTier, Output, ParsedArgs, Record};
use kxed_core::{AppErr, ConfigError, ExposeSecret, SecretString, MAX_CREDENTIALS_BYTES};
use std::io::{IsTerminal, Read};

pub(super) const SHOW: Builtin = Builtin {
    path: &["credentials", "show"],
    about: "Print the decrypted credentials file of the selected environment; the output contains secrets",
    args: &[],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_show,
};

pub(super) const UPDATE: Builtin = Builtin {
    path: &["credentials", "update"],
    about: "Replace the credentials file of the selected environment with the TOML read from stdin, encrypted with KXED_CREDENTIALS_KEY",
    args: &[],
    optional_values: &[],
    tier: CommandTier::Offline,
    run: run_update,
};

fn run_show(app: App, _: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    ready(show(&app).map(BuiltinOutcome::ok))
}

fn show(app: &App) -> Result<Output, AppErr> {
    let file = app.loader().credentials_file().map_err(config_error)?;
    let Some(plaintext) = file.read().map_err(config_error)? else {
        return Err(config_error(ConfigError::Credentials {
            path: file.path().to_path_buf(),
            message: "does not exist; create it with `credentials update`".to_owned(),
        }));
    };
    Ok(Output::text(plaintext.expose_secret().trim_end()))
}

fn run_update(app: App, _: ParsedArgs) -> BoxFuture<'static, Result<BuiltinOutcome, AppErr>> {
    Box::pin(async move {
        let plaintext = tokio::task::spawn_blocking(read_stdin)
            .await
            .map_err(AppErr::internal)??;
        update(&app, &plaintext).map(BuiltinOutcome::ok)
    })
}

/// 输出只有文件、环境与键的个数，不回显写入的值。
pub(super) fn update(app: &App, plaintext: &SecretString) -> Result<Record, AppErr> {
    let file = app.loader().credentials_file().map_err(config_error)?;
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
