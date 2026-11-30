use super::{Cell, IntoRow};
use crate::handler::AppErr;
use serde::Serialize;
use serde_json::{Map, Value};
use std::borrow::Cow;

/// 命令的结果。facade 按 `--json` 选择渲染：文本模式是表格或原文，JSON 模式是 [`Output::to_json`] 的一份文档。
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Output {
    /// 成功且没有要输出的内容。
    None,
    Text(String),
    Table(Table),
    /// 键值类结果：文本模式两列，JSON 是一个对象。
    Record(Record),
    /// 任意可序列化的结果：文本模式输出缩进的 JSON。
    Value(Value),
    /// 由 [`Output::failed`] 得到：结果照常输出，命令以 1 退出。
    Failed(Box<Output>),
    /// 由 [`Output::interrupted`] 得到：已完成的部分照常输出，再报告这个错误并按它退出。
    Interrupted(Box<Output>, Box<AppErr>),
    /// 由 [`Output::with_note`] 得到：主体照常输出到 stdout，附带说明写到 stderr。
    WithNote(Box<Output>, String),
}

impl Output {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    /// 序列化失败是命令自身的缺陷，按 [`AppErr::wiring`] 的 500 报告。
    #[track_caller]
    pub fn value(value: &impl Serialize) -> Result<Self, AppErr> {
        serde_json::to_value(value)
            .map(Self::Value)
            .map_err(AppErr::wiring)
    }

    /// 部分成功：成功的条目仍要给出，所以结果照常输出，只把退出码改成 1。全部失败时直接返回 `AppErr`。
    #[must_use]
    pub fn failed(self) -> Self {
        match self {
            Self::Failed(_) => self,
            output => Self::Failed(Box::new(output)),
        }
    }

    /// 做到一半被一个错误打断：已完成的部分不能丢，所以结果照常输出，随后报告 `error`，退出码按它算（503 是 69）。
    /// 一步都没完成时直接返回 `AppErr`。
    #[must_use]
    pub fn interrupted(self, error: impl Into<AppErr>) -> Self {
        Self::Interrupted(Box::new(self), Box::new(error.into()))
    }

    /// 附带一条写到 stderr 的说明；文本模式下 stdout 保持纯净，JSON 模式下形状不变。
    #[must_use]
    pub fn with_note(self, note: impl Into<String>) -> Self {
        Self::WithNote(Box::new(self), note.into())
    }

    pub fn is_failed(&self) -> bool {
        match self {
            Self::Failed(_) | Self::Interrupted(..) => true,
            Self::WithNote(output, _) => output.is_failed(),
            _ => false,
        }
    }

    /// [`Output::interrupted`] 带的错误。
    pub fn error(&self) -> Option<&AppErr> {
        match self {
            Self::Interrupted(_, error) => Some(&**error),
            Self::Failed(output) | Self::WithNote(output, _) => output.error(),
            _ => None,
        }
    }

    /// 去掉 [`Output::failed`]、[`Output::interrupted`] 与 [`Output::with_note`] 包装后的结果本身。
    pub fn body(&self) -> &Self {
        match self {
            Self::Failed(output) | Self::Interrupted(output, _) | Self::WithNote(output, _) => {
                output.body()
            }
            output => output,
        }
    }

    /// 经 [`Output::with_note`] 附加在外层的 stderr 说明，按附加顺序返回。
    pub fn notes(&self) -> Vec<&str> {
        let mut list = Vec::new();
        let mut current = self;
        loop {
            match current {
                Self::WithNote(inner, note) => {
                    list.push(note.as_str());
                    current = inner;
                }
                Self::Failed(inner) | Self::Interrupted(inner, _) => current = inner,
                _ => break,
            }
        }
        list.reverse();
        list
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::None => Value::Null,
            Self::Text(text) => Value::String(text.clone()),
            Self::Table(table) => table.to_json(),
            Self::Record(record) => record.to_json(),
            Self::Value(value) => value.clone(),
            Self::Failed(output) | Self::Interrupted(output, _) | Self::WithNote(output, _) => {
                output.to_json()
            }
        }
    }
}

impl From<()> for Output {
    fn from((): ()) -> Self {
        Self::None
    }
}

impl From<String> for Output {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Output {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<Table> for Output {
    fn from(table: Table) -> Self {
        Self::Table(table)
    }
}

impl From<Record> for Output {
    fn from(record: Record) -> Self {
        Self::Record(record)
    }
}

/// 列名加行。列名写 snake_case，文本模式表头转成大写，JSON 模式按列名成为对象的键。
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    columns: Vec<&'static str>,
    rows: Vec<Vec<Cell>>,
    next: Option<String>,
    paged: bool,
    empty: Cow<'static, str>,
    notes: Vec<String>,
    fields: Vec<(&'static str, Cell)>,
}

impl Table {
    pub fn new(columns: impl IntoIterator<Item = &'static str>) -> Self {
        let columns: Vec<&'static str> = columns.into_iter().collect();
        debug_assert!(
            columns.iter().all(|column| is_snake_case(column)),
            "table columns must be snake_case: {columns:?}"
        );
        Self {
            columns,
            rows: Vec::new(),
            next: None,
            paged: false,
            empty: Cow::Borrowed("No results."),
            notes: Vec::new(),
            fields: Vec::new(),
        }
    }

    #[must_use]
    pub fn row(mut self, cells: impl IntoRow) -> Self {
        self.push(cells);
        self
    }

    /// 单元格数必须等于列数，否则是命令自身的缺陷，直接 panic（命令进程以 70 退出）。
    pub fn push(&mut self, cells: impl IntoRow) -> &mut Self {
        let row = cells.into_row();
        assert_eq!(
            row.len(),
            self.columns.len(),
            "table row width does not match columns {:?}",
            self.columns
        );
        self.rows.push(row);
        self
    }

    /// 分页结果：JSON 写成 `{items, next}`，文本模式在表后另起一行 `next: <cursor>`。
    #[must_use]
    pub fn paged(mut self, next: Option<String>) -> Self {
        self.paged = true;
        self.next = next;
        self
    }

    /// 没有行时文本模式输出的一行，缺省 `No results.`。
    #[must_use]
    pub fn empty(mut self, message: impl Into<Cow<'static, str>>) -> Self {
        self.empty = message.into();
        self
    }

    /// 表后的一行说明，例如这张表没能列出什么。文本模式以 `note:` 写到 stderr；JSON 的形状不变，要让脚本读到同一件事的命令自己在 `--json` 下返回带该字段的 [`Output::Value`]。
    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// 分页结果的汇总字段，例如 retry 的 `retried`：JSON 写在 `items`、`next` 同级，文本模式在 `next` 之后各占一行 `<key>: <value>`。
    #[must_use]
    pub fn field(mut self, key: &'static str, value: impl Into<Cell>) -> Self {
        debug_assert!(
            self.paged && is_snake_case(key) && !["items", "next"].contains(&key),
            "table fields need a paged table and a snake_case key other than items and next: {key}"
        );
        self.fields.push((key, value.into()));
        self
    }

    pub fn fields(&self) -> &[(&'static str, Cell)] {
        &self.fields
    }

    pub fn columns(&self) -> &[&'static str] {
        &self.columns
    }

    pub fn rows(&self) -> &[Vec<Cell>] {
        &self.rows
    }

    pub fn next(&self) -> Option<&str> {
        self.next.as_deref()
    }

    pub fn is_paged(&self) -> bool {
        self.paged
    }

    pub fn empty_message(&self) -> &str {
        &self.empty
    }

    pub fn to_json(&self) -> Value {
        let items: Vec<Value> = self
            .rows
            .iter()
            .map(|row| object(self.columns.iter().copied().zip(row)))
            .collect();
        if !self.paged {
            return Value::Array(items);
        }
        let mut page = Map::new();
        page.insert("items".to_owned(), Value::Array(items));
        page.insert(
            "next".to_owned(),
            self.next.clone().map_or(Value::Null, Value::String),
        );
        for (key, cell) in &self.fields {
            page.insert(cell.json_key(key).into_owned(), cell.json());
        }
        Value::Object(page)
    }
}

/// 键值结果，按添加顺序输出。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    fields: Vec<(&'static str, Cell)>,
    notes: Vec<String>,
}

impl Record {
    pub fn new() -> Self {
        Self::default()
    }

    /// 结果后的一行说明，例如哪个字段没读到与原因，与 [`Table::note`] 同一约定：文本模式以 `note:` 写到 stderr，JSON 的形状不变。
    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    #[must_use]
    pub fn field(mut self, key: &'static str, value: impl Into<Cell>) -> Self {
        debug_assert!(is_snake_case(key), "record keys must be snake_case: {key}");
        self.fields.push((key, value.into()));
        self
    }

    pub fn fields(&self) -> &[(&'static str, Cell)] {
        &self.fields
    }

    pub fn to_json(&self) -> Value {
        object(self.fields.iter().map(|(key, cell)| (*key, cell)))
    }
}

fn object<'a>(cells: impl Iterator<Item = (&'a str, &'a Cell)>) -> Value {
    Value::Object(
        cells
            .map(|(column, cell)| (cell.json_key(column).into_owned(), cell.json()))
            .collect(),
    )
}

fn is_snake_case(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_lowercase())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}
