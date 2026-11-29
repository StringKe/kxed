use crate::spreadsheet::csv::CsvOptions;
use crate::spreadsheet::{CellValue, SpreadsheetError};
use kxed_utils::text::sanitize_spreadsheet_cell;
use std::io::Write;

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// 零外部依赖流式 RFC 4180 CSV 写入器，默认写出 UTF-8 BOM 并对文本单元格防公式注入。
pub struct CsvWriter<W: Write> {
    writer: W,
    options: CsvOptions,
    started: bool,
}

impl<W: Write> CsvWriter<W> {
    pub fn new(writer: W, options: CsvOptions) -> Self {
        Self {
            writer,
            options,
            started: false,
        }
    }

    /// 写入表头行（按需前置 UTF-8 BOM）。
    pub fn write_header<S: AsRef<str>>(&mut self, headers: &[S]) -> Result<(), SpreadsheetError> {
        self.ensure_started()?;
        self.write_fields(headers.iter().map(AsRef::as_ref), false)
    }

    /// 写入一行强类型单元格。
    pub fn write_row(&mut self, cells: &[CellValue]) -> Result<(), SpreadsheetError> {
        self.ensure_started()?;
        let sanitize = self.options.sanitize_formulas;
        let rendered: Vec<String> = cells
            .iter()
            .map(|cell| cell.to_safe_text(sanitize))
            .collect();
        self.write_fields(rendered.iter().map(String::as_str), false)
    }

    /// 写入一行文本单元格（自动按选项执行公式注入清洗）。
    pub fn write_text_row<S: AsRef<str>>(&mut self, cells: &[S]) -> Result<(), SpreadsheetError> {
        self.ensure_started()?;
        self.write_fields(
            cells.iter().map(AsRef::as_ref),
            self.options.sanitize_formulas,
        )
    }

    pub fn flush(&mut self) -> Result<(), SpreadsheetError> {
        self.writer.flush()?;
        Ok(())
    }

    pub fn into_inner(mut self) -> Result<W, SpreadsheetError> {
        self.writer.flush()?;
        Ok(self.writer)
    }

    fn ensure_started(&mut self) -> Result<(), SpreadsheetError> {
        if !self.started {
            self.started = true;
            if self.options.write_bom {
                self.writer.write_all(UTF8_BOM)?;
            }
        }
        Ok(())
    }

    fn write_fields<'a>(
        &mut self,
        fields: impl IntoIterator<Item = &'a str>,
        sanitize: bool,
    ) -> Result<(), SpreadsheetError> {
        let delimiter = self.options.delimiter;
        let mut first = true;
        for field in fields {
            if !first {
                self.writer.write_all(&[delimiter])?;
            }
            first = false;
            if sanitize {
                let safe = sanitize_spreadsheet_cell(field);
                write_escaped_field(&mut self.writer, &safe, delimiter)?;
            } else {
                write_escaped_field(&mut self.writer, field, delimiter)?;
            }
        }
        self.writer.write_all(b"\r\n")?;
        Ok(())
    }
}

fn write_escaped_field<W: Write>(
    writer: &mut W,
    field: &str,
    delimiter: u8,
) -> Result<(), SpreadsheetError> {
    let needs_quotes = field
        .as_bytes()
        .iter()
        .any(|byte| *byte == delimiter || matches!(*byte, b'"' | b'\r' | b'\n'));
    if !needs_quotes {
        writer.write_all(field.as_bytes())?;
        return Ok(());
    }
    writer.write_all(b"\"")?;
    for byte in field.as_bytes() {
        if *byte == b'"' {
            writer.write_all(b"\"\"")?;
        } else {
            writer.write_all(&[*byte])?;
        }
    }
    writer.write_all(b"\"")?;
    Ok(())
}
