//! CSV 的读写边界。导入的字节是不可信输入：先按字节与行数上限整份解析，任何一行写入之前就拒绝超限的文件；
//! 导出把以公式字符开头的文本单元格前补 `'`，电子表格打开时不把它当公式执行。

use csv::{ErrorKind, ReaderBuilder, StringRecord, WriterBuilder};
use serde_json::Value;
use std::collections::BTreeSet;

pub const MAX_IMPORT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_IMPORT_ROWS: usize = 1000;
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// 一份已解析的导入文件：列名行与之后的每一行都带着它在文件里的起始行号（文件第一行是第 1 行，`\r\n`、`\n`、`\r` 都算换行），带换行的引号单元格按起始行计，所以数据行号严格递增但不一定逐行加 1。
#[derive(Debug)]
pub(crate) struct Sheet {
    pub header: Vec<String>,
    #[cfg(any(test, feature = "fuzz"))]
    pub header_line: u64,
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
    let mut scan = Scan::new(bytes);
    let header_line = scan.start(&header);
    let header = columns(&header)?;
    let mut rows = Vec::new();
    for record in records {
        let record = record.map_err(classify)?;
        let line = scan.next(&record)?;
        if rows.len() == MAX_IMPORT_ROWS {
            return Err(SheetError::TooManyRows);
        }
        let cells = record.iter().map(str::to_owned).collect();
        rows.push(SheetRow { line, cells });
    }
    scan.finish()?;
    #[cfg(not(any(test, feature = "fuzz")))]
    let _ = header_line;
    Ok(Sheet {
        header,
        #[cfg(any(test, feature = "fuzz"))]
        header_line,
        rows,
    })
}

/// 行号与引号配对都按原始字节自己数：csv 把 `\r\n` 的 `\n` 记到下一条记录里，`\r\n` 文件的数据行号会少 1；
/// csv 读到文件末尾仍在引号里时也不报错，未闭合的引号会把之后的行并进一个单元格。合法的一条记录里 `"` 总是成对出现，所以逐条数引号，奇数就按引号不配对拒绝整个文件。
struct Scan<'a> {
    bytes: &'a [u8],
    counted: usize,
    lines: u64,
    start: usize,
    line: u64,
}

impl<'a> Scan<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            counted: 0,
            lines: 1,
            start: 0,
            line: 1,
        }
    }

    /// 记录的起始行：从 csv 给的字节位置跳过前一条留下的换行与被跳过的空行，再数到这里为止的换行。
    fn start(&mut self, record: &StringRecord) -> u64 {
        let mut at = record.position().map_or(0, |at| at.byte() as usize);
        while matches!(self.bytes.get(at), Some(b'\r' | b'\n')) {
            at += 1;
        }
        self.count_to(at);
        self.start = at;
        self.line = self.lines;
        self.line
    }

    fn next(&mut self, record: &StringRecord) -> Result<u64, SheetError> {
        let end = record
            .position()
            .map_or(self.start, |at| at.byte() as usize);
        self.check(end)?;
        Ok(self.start(record))
    }

    fn finish(&self) -> Result<(), SheetError> {
        self.check(self.bytes.len())
    }

    fn count_to(&mut self, end: usize) {
        let end = end.min(self.bytes.len()).max(self.counted);
        for index in self.counted..end {
            let byte = self.bytes[index];
            let crlf = byte == b'\r' && self.bytes.get(index + 1) == Some(&b'\n');
            if byte == b'\n' || (byte == b'\r' && !crlf) {
                self.lines += 1;
            }
        }
        self.counted = end;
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
    if formula_neutral(&text) {
        format!("'{text}")
    } else {
        text
    }
}

/// 仅豁免纯十进制有限数，拦截 `\n` 换行公式以及 `+inf`、`-infinity`、`+NaN`、`+1e309` 等特殊字面量。
fn formula_neutral(text: &str) -> bool {
    if !text.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
        return false;
    }
    !plain_signed_decimal(text)
}

fn plain_signed_decimal(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(['+', '-']) else {
        return false;
    };
    let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let valid_shape = match rest.split_once('.') {
        Some((whole, frac)) => all_digits(whole) && all_digits(frac),
        None => all_digits(rest),
    };
    valid_shape && text.parse::<f64>().is_ok_and(f64::is_finite)
}

#[cfg(test)]
mod tests {
    use super::cell;
    use serde_json::json;

    #[test]
    fn formula_prefixes_and_non_decimal_numbers_are_neutralized() {
        for dangerous in [
            "=SUM(A1:A2)",
            "@SUM(A1)",
            "\t=1+1",
            "\r=1+1",
            "\n=1+1",
            "+cmd|'/C calc'!A0",
            "-1+1",
            "+inf",
            "-infinity",
            "+NaN",
            "+1e309",
            "+1e5",
            "+",
            "-",
            "+.5",
            "+5.",
        ] {
            assert_eq!(
                cell(Some(&json!(dangerous))),
                format!("'{dangerous}"),
                "{dangerous:?}"
            );
        }
        for safe in ["+42", "-42", "+3.14", "-0.25", "plain"] {
            assert_eq!(cell(Some(&json!(safe))), safe, "{safe:?}");
        }
        assert_eq!(cell(Some(&json!(-12.5))), "-12.5");
        assert_eq!(cell(None), "");
    }
}
