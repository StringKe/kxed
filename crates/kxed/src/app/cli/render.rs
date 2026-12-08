#[path = "style.rs"]
pub(super) mod style;

use super::exit;
use super::globals::ColorMode;
use super::text::{cell, printable, printable_value};
use crate::AppErr;
use kxed_core::command::{CommandExit, Output, Record, Table};
#[cfg(any(test, feature = "testing"))]
use parking_lot::Mutex;
use std::future::Future;
use std::io::{IsTerminal, Write};
#[cfg(any(test, feature = "testing"))]
use std::sync::Arc;

/// 命令进程的 stdout 与 stderr：stdout 只放结果，错误、提示与日志都写 stderr。
/// 进程里接真实终端，`App::call` 换成内存缓冲；着色仅在终端或 `--color always` 时启用。
pub(crate) struct Console {
    out: Box<dyn Write + Send>,
    err: Box<dyn Write + Send>,
    out_auto: bool,
    err_auto: bool,
    out_ansi: bool,
    err_ansi: bool,
    input: Input,
    json: bool,
}

/// 确认提示从哪里读回答。没有终端时不提示，破坏性命令必须带 `--force`。
enum Input {
    Terminal,
    Absent,
    /// 用例里顶替终端的输入全文，读到的是它的第一行；空串即 EOF。
    #[cfg(test)]
    Scripted(String),
}

/// `App::call` 读回的输出。
#[cfg(any(test, feature = "testing"))]
#[derive(Clone, Default)]
pub(crate) struct Captured {
    out: Arc<Mutex<Vec<u8>>>,
    err: Arc<Mutex<Vec<u8>>>,
}

#[cfg(any(test, feature = "testing"))]
impl Captured {
    pub(crate) fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.out.lock()).into_owned()
    }

    pub(crate) fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.err.lock()).into_owned()
    }
}

#[cfg(any(test, feature = "testing"))]
struct Buffer(Arc<Mutex<Vec<u8>>>);

#[cfg(any(test, feature = "testing"))]
impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Console {
    /// auto 着色交给 anstream 判定：终端才着色，并遵守 `NO_COLOR` 与 `CLICOLOR_FORCE`。
    pub(crate) fn stdio() -> Self {
        let colored = |choice| choice != anstream::ColorChoice::Never;
        let out_auto = colored(anstream::AutoStream::choice(&std::io::stdout()));
        let err_auto = colored(anstream::AutoStream::choice(&std::io::stderr()));
        let terminal = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
        Self {
            out: Box::new(std::io::stdout()),
            err: Box::new(std::io::stderr()),
            out_auto,
            err_auto,
            out_ansi: out_auto,
            err_ansi: err_auto,
            input: if terminal {
                Input::Terminal
            } else {
                Input::Absent
            },
            json: false,
        }
    }

    /// 视为非终端：auto 不着色，破坏性命令必须带 `--force`。
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn buffered() -> (Self, Captured) {
        let captured = Captured::default();
        let console = Self {
            out: Box::new(Buffer(captured.out.clone())),
            err: Box::new(Buffer(captured.err.clone())),
            out_auto: false,
            err_auto: false,
            out_ansi: false,
            err_ansi: false,
            input: Input::Absent,
            json: false,
        };
        (console, captured)
    }

    /// 带终端的内存 console：确认提示读 `typed` 的第一行，用例据此覆盖操作者的每种回答。
    #[cfg(test)]
    pub(crate) fn on_terminal(typed: &str) -> (Self, Captured) {
        let (mut console, captured) = Self::buffered();
        console.input = Input::Scripted(typed.to_owned());
        (console, captured)
    }

    pub(super) fn configure(&mut self, json: bool, color: ColorMode) {
        self.json = json;
        (self.out_ansi, self.err_ansi) = match color {
            ColorMode::Auto => (self.out_auto, self.err_auto),
            ColorMode::Always => (true, true),
            ColorMode::Never => (false, false),
        };
    }

    pub(super) fn interactive(&self) -> bool {
        !matches!(self.input, Input::Absent)
    }

    /// 读操作者对确认提示的回答，EOF 得到空串；终端上等待期间不回显，提示之前预先键入的输入被丢弃。
    /// 返回的 future 不借用 console，等待输入时它仍是 `Send`。
    pub(super) fn answer(&self) -> impl Future<Output = std::io::Result<String>> + Send + 'static {
        let known = match &self.input {
            Input::Terminal => None,
            Input::Absent => Some(String::new()),
            #[cfg(test)]
            Input::Scripted(typed) => Some(typed.lines().next().unwrap_or_default().to_owned()),
        };
        async move {
            if let Some(line) = known {
                return Ok(line);
            }
            #[cfg(unix)]
            let _hidden = kxed_core::command::EchoOff::stdin()?;
            let read = tokio::task::spawn_blocking(|| {
                let mut line = String::new();
                std::io::stdin().read_line(&mut line).map(|_| line)
            });
            read.await.map_err(std::io::Error::other)?
        }
    }

    /// 帮助与版本写 stdout 并以 0 结束，其余是用法错误，写 stderr 并以 64 结束；`note` 是 clap 说不出的原因。
    pub(super) fn clap_error(&mut self, error: &clap::Error, note: Option<&str>) -> u8 {
        let rendered = error.render();
        if !error.use_stderr() {
            let text = styled(&rendered, self.out_ansi);
            let _ = write!(self.out, "{text}");
            return exit::SUCCESS;
        }
        if self.json {
            let mut message = rendered.to_string();
            if let Some(note) = note {
                message = format!("{}\n\nnote: {note}", message.trim_end());
            }
            let message = message.trim_end().trim_start_matches("error: ");
            self.json_error(kxed_core::command::USAGE_CODE, message, exit::USAGE);
        } else {
            let text = styled(&rendered, self.err_ansi);
            let _ = write!(self.err, "{text}");
            if let Some(note) = note {
                let prefix = style::paint(style::NOTE, "note:", self.err_ansi);
                let _ = writeln!(self.err, "\n{prefix} {note}");
            }
        }
        exit::USAGE
    }

    pub(super) fn output(&mut self, output: &Output) {
        if self.json {
            let document = serde_json::to_string_pretty(&output.to_json()).unwrap_or_default();
            let _ = writeln!(self.out, "{document}");
            return;
        }
        match output.body() {
            Output::Text(text) => {
                let _ = writeln!(self.out, "{}", printable(text.trim_end_matches('\n')));
            }
            Output::Table(table) => {
                self.table(table);
                for note in table.notes() {
                    self.note(note);
                }
            }
            Output::Record(record) => {
                self.record(record);
                for note in record.notes() {
                    self.note(note);
                }
            }
            Output::Value(value) => {
                let shown = printable_value(value);
                let document = serde_json::to_string_pretty(&shown).unwrap_or_default();
                let _ = writeln!(self.out, "{document}");
            }
            // `None` 没有内容；失败标记已被 `body` 去掉。
            _ => {}
        }
        for note in output.notes() {
            self.note(note);
        }
    }

    /// 写出错误并返回它对应的退出码。
    pub(super) fn error(&mut self, error: &AppErr) -> u8 {
        self.error_with_note(error, None)
    }

    /// `note` 是错误本身说不出的改法；`--json` 下并进 message，stderr 仍是一份文档。
    pub(super) fn error_with_note(&mut self, error: &AppErr, note: Option<&str>) -> u8 {
        let exit = exit::code_of(error);
        let message = printable(&exit::message_of(error));
        if self.json {
            let message = match note {
                Some(note) => format!("{message}\n\nnote: {note}"),
                None => message,
            };
            self.json_error(&exit::error_code(error, exit), &message, exit);
            return exit;
        }
        if error.command_exit() == Some(CommandExit::Cancelled) {
            let _ = writeln!(self.err, "{message}");
        } else {
            let prefix = style::paint(style::ERROR, "error:", self.err_ansi);
            let _ = writeln!(self.err, "{prefix} {message}");
        }
        if let Some(note) = note {
            self.note(note);
        }
        exit
    }

    /// 结果之外的一行说明，写 stderr；`--json` 下不写，脚本从结果文档里读结构化字段。
    pub(super) fn note(&mut self, note: &str) {
        if !self.json {
            let prefix = style::paint(style::NOTE, "note:", self.err_ansi);
            let _ = writeln!(self.err, "{prefix} {}", printable(note));
        }
    }

    /// 演练模式下在着色终端提示不会写入变更；管道与 `--json` 下静默。
    pub(super) fn dry_run_notice(&mut self) {
        if !self.json && self.err_ansi {
            let badge = style::dry_run_badge(true);
            let _ = writeln!(self.err, "{badge} no changes will be applied");
        }
    }

    /// 确认提示写 stderr，stdout 仍只有结果。
    pub(super) fn prompt(&mut self, text: &str) {
        let _ = write!(self.err, "{text}");
        let _ = self.err.flush();
    }

    fn json_error(&mut self, code: &str, message: &str, exit: u8) {
        let document = serde_json::json!({
            "error": { "code": code, "message": message, "exit": exit }
        });
        let _ = writeln!(self.err, "{document}");
    }

    fn table(&mut self, table: &Table) {
        if table.rows().is_empty() {
            let empty = style::paint(style::RULE, table.empty_message(), self.out_ansi);
            let _ = writeln!(self.out, "{empty}");
        } else {
            let header: Vec<String> = table
                .columns()
                .iter()
                .map(|column| column.to_uppercase())
                .collect();
            let rows: Vec<Vec<String>> = table
                .rows()
                .iter()
                .map(|row| row.iter().map(|value| cell(&value.text())).collect())
                .collect();
            let text = style::format_table(header, rows, self.out_ansi);
            let _ = writeln!(self.out, "{text}");
        }
        if let Some(next) = table.next() {
            let label = style::paint(style::RECORD_KEY, "next:", self.out_ansi);
            let _ = writeln!(self.out, "{label} {}", cell(next));
        }
        for (key, value) in table.fields() {
            let label = style::paint(style::RECORD_KEY, &format!("{key}:"), self.out_ansi);
            let value = style::paint_value(&cell(&value.text()), self.out_ansi);
            let _ = writeln!(self.out, "{label} {value}");
        }
    }

    fn record(&mut self, record: &Record) {
        let rows: Vec<Vec<String>> = record
            .fields()
            .iter()
            .map(|(key, value)| vec![(*key).to_owned(), cell(&value.text())])
            .collect();
        let text = style::format_record(rows, self.out_ansi);
        if !text.is_empty() {
            let _ = writeln!(self.out, "{text}");
        }
    }
}

fn styled(text: &clap::builder::StyledStr, ansi: bool) -> String {
    if ansi {
        text.ansi().to_string()
    } else {
        text.to_string()
    }
}
