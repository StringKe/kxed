//! CSV 的读写边界。导入的字节是不可信输入：先按字节与行数上限整份解析，任何一行写入之前就拒绝超限的文件；
//! 导出把以公式字符开头的文本单元格前补 `'`，电子表格打开时不把它当公式执行。

use csv::{ErrorKind, ReaderBuilder, StringRecord, WriterBuilder};
use serde_json::Value;
use std::collections::BTreeSet;

pub const MAX_IMPORT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_IMPORT_ROWS: usize = 1000;
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// 一份已解析的导入文件：列名行之后的每一行带着它在文件里的起始行号（列名行是第 1 行）。
#[derive(Debug)]
pub(crate) struct Sheet {
    pub header: Vec<String>,
    pub rows: Vec<SheetRow>,
}

#[derive(Debug)]
pub(crate) struct SheetRow {
    pub line: u64,
    pub cells: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SheetError {
    TooLarge,
    TooManyRows,
    NoHeader,
    BlankColumn,
    DuplicateColumn(String),
    Encoding(u64),
    Malformed(u64),
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Sheet, SheetError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(SheetError::TooLarge);
    }
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let mut reader = ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(bytes);
    let mut records = reader.records();
    let header = match records.next() {
        Some(record) => record.map_err(classify)?,
        None => return Err(SheetError::NoHeader),
    };
    let mut quotes = Quotes::new(bytes, &header);
    let header = columns(&header)?;
    let mut rows = Vec::new();
    for record in records {
        let record = record.map_err(classify)?;
        quotes.next(&record)?;
        if rows.len() == MAX_IMPORT_ROWS {
            return Err(SheetError::TooManyRows);
        }
        let line = record.position().map_or(0, csv::Position::line);
        let cells = record.iter().map(str::to_owned).collect();
        rows.push(SheetRow { line, cells });
    }
    quotes.finish()?;
    Ok(Sheet { header, rows })
}

/// csv 读到文件末尾仍在引号里时不报错，未闭合的引号会把之后的行并进一个单元格；合法的一行里 `"` 总是成对出现，
/// 所以逐行按原始字节数引号，奇数就按引号不配对拒绝整个文件。
struct Quotes<'a> {
    bytes: &'a [u8],
    start: usize,
    line: u64,
}

impl<'a> Quotes<'a> {
    fn new(bytes: &'a [u8], first: &StringRecord) -> Self {
        let position = first.position();
        Self {
            bytes,
            start: position.map_or(0, |at| at.byte() as usize),
            line: position.map_or(1, csv::Position::line),
        }
    }

    fn next(&mut self, record: &StringRecord) -> Result<(), SheetError> {
        let Some(position) = record.position() else {
            return Ok(());
        };
        self.check(position.byte() as usize)?;
        self.start = position.byte() as usize;
        self.line = position.line();
        Ok(())
    }

    fn finish(&self) -> Result<(), SheetError> {
        self.check(self.bytes.len())
    }

    fn check(&self, end: usize) -> Result<(), SheetError> {
        let raw = self.bytes.get(self.start..end).unwrap_or_default();
        match raw.iter().filter(|byte| **byte == b'"').count() % 2 {
            0 => Ok(()),
            _ => Err(SheetError::Malformed(self.line)),
        }
    }
}

fn columns(header: &StringRecord) -> Result<Vec<String>, SheetError> {
    let mut seen = BTreeSet::new();
    let mut names = Vec::with_capacity(header.len());
    for cell in header {
        let name = cell.trim();
        if name.is_empty() {
            return Err(SheetError::BlankColumn);
        }
        if !seen.insert(name.to_owned()) {
            return Err(SheetError::DuplicateColumn(name.to_owned()));
        }
        names.push(name.to_owned());
    }
    Ok(names)
}

fn classify(error: csv::Error) -> SheetError {
    let line = error.position().map_or(0, csv::Position::line);
    match error.kind() {
        ErrorKind::Utf8 { .. } => SheetError::Encoding(line),
        _ => SheetError::Malformed(line),
    }
}

/// 下载的第一块：BOM 让 Excel 按 UTF-8 打开，随后是列名行。
pub(crate) fn header_chunk(columns: &[String]) -> Vec<u8> {
    let mut chunk = BOM.to_vec();
    chunk.extend(write_rows(std::iter::once(columns.to_vec())));
    chunk
}

pub(crate) fn write_rows(rows: impl IntoIterator<Item = Vec<String>>) -> Vec<u8> {
    let mut writer = WriterBuilder::new().from_writer(Vec::new());
    for row in rows {
        // 写进内存缓冲只会因字段数不一致失败，同一份列清单产出的行不会。
        writer
            .write_record(&row)
            .expect("CSV rows share one column list");
    }
    writer
        .into_inner()
        .expect("an in-memory CSV buffer flushes")
}

/// 一个单元格的文本：标量原样，对象与数组写成 JSON，缺失与 null 是空串。
pub(crate) fn cell(value: Option<&Value>) -> String {
    let text = match value {
        None | Some(Value::Null) => return String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => return number.to_string(),
        Some(Value::Bool(flag)) => return flag.to_string(),
        Some(other) => other.to_string(),
    };
    let formula = text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    if formula && text.parse::<f64>().is_err() {
        format!("'{text}")
    } else {
        text
    }
}
