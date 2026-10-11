use super::exit;
use super::globals::ColorMode;
use crate::AppErr;
use anstyle::{AnsiColor, Style};
use kxed_core::command::{CommandExit, Output, Record, Table};
#[cfg(any(test, feature = "testing"))]
use parking_lot::Mutex;
use std::future::Future;
use std::io::{IsTerminal, Write};
#[cfg(any(test, feature = "testing"))]
use std::sync::Arc;

const HEADING: Style = Style::new().bold();
const ERROR: Style = Style::new()
    .bold()
    .fg_color(Some(anstyle::Color::Ansi(AnsiColor::Red)));

/// 命令进程的 stdout 与 stderr：stdout 只放结果，错误、提示与日志都写 stderr。
/// 进程里接真实终端，`App::call` 换成内存缓冲；表格单元格不着色，只给表头与错误前缀着色。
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

    /// 读操作者对确认提示的回答，EOF 得到空串。返回的 future 不借用 console，等待输入时它仍是 `Send`。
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
                let _ = writeln!(self.err, "\nnote: {note}");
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
                let document = serde_json::to_string_pretty(value).unwrap_or_default();
                let _ = writeln!(self.out, "{document}");
            }
            // `None` 没有内容；失败标记已被 `body` 去掉。
            _ => {}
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
            let prefix = paint(ERROR, "error:", self.err_ansi);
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
            let _ = writeln!(self.err, "note: {}", printable(note));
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
            let _ = writeln!(self.out, "{}", table.empty_message());
        } else {
            let header = table.columns().iter().map(|column| column.to_uppercase());
            let rows = table
                .rows()
                .iter()
                .map(|row| row.iter().map(|cell| printable(&cell.text())).collect());
            let text = grid(Some(header.collect()), rows.collect());
            let mut lines = text.lines();
            if let Some(header) = lines.next() {
                let _ = writeln!(self.out, "{}", paint(HEADING, header, self.out_ansi));
            }
            for line in lines {
                let _ = writeln!(self.out, "{line}");
            }
        }
        if let Some(next) = table.next() {
            let _ = writeln!(self.out, "next: {}", printable(next));
        }
    }

    fn record(&mut self, record: &Record) {
        let rows = record
            .fields()
            .iter()
            .map(|(key, cell)| vec![(*key).to_owned(), printable(&cell.text())])
            .collect();
        let text = grid(None, rows);
        if !text.is_empty() {
            let _ = writeln!(self.out, "{text}");
        }
    }
}

/// kubectl 风格：无边框，列间两个空格，不按终端宽度截断；comfy-table 按显示宽度对齐中日韩字符。
fn grid(header: Option<Vec<String>>, rows: Vec<Vec<String>>) -> String {
    let mut grid = comfy_table::Table::new();
    grid.load_style(comfy_table::presets::NOTHING);
    let width = header
        .as_ref()
        .map(Vec::len)
        .or_else(|| rows.first().map(Vec::len))
        .unwrap_or(0);
    if let Some(header) = header {
        grid.set_header(header);
    }
    for row in rows {
        grid.add_row(row);
    }
    for index in 0..width {
        let right = if index + 1 == width { 0 } else { 2 };
        if let Some(column) = grid.column_mut(index) {
            column.set_padding((0, right));
        }
    }
    grid.trim_fmt()
}

/// 文本输出里的值可能来自远端节点或存储：控制字符换成 U+FFFD，转义序列到不了操作者的终端。
/// `--json` 由 serde_json 转义，不经过这里。
pub(super) fn printable(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\n' | '\t' => character,
            other if other.is_control() => char::REPLACEMENT_CHARACTER,
            other => other,
        })
        .collect()
}

fn styled(text: &clap::builder::StyledStr, ansi: bool) -> String {
    if ansi {
        text.ansi().to_string()
    } else {
        text.to_string()
    }
}

fn paint(style: Style, text: &str, ansi: bool) -> String {
    if ansi {
        format!("{style}{text}{style:#}")
    } else {
        text.to_owned()
    }
}
