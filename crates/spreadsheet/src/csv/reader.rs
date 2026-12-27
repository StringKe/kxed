use crate::csv::CsvOptions;
use crate::{CellValue, RawRow, SpreadsheetError};
use std::io::{BufRead, Cursor};

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// 零外部依赖流式 RFC 4180 CSV 读取器：支持 UTF-8 BOM、自定义分隔符、多行引号单元格、精确起始行号与未闭合引号拦截。
pub struct CsvReader<R: BufRead> {
    reader: R,
    options: CsvOptions,
    bytes_read: usize,
    current_line: u64,
    rows_emitted: usize,
    bom_checked: bool,
    eof: bool,
    pending: Vec<u8>,
}

impl<'a> CsvReader<Cursor<&'a [u8]>> {
    pub fn from_bytes(bytes: &'a [u8], options: CsvOptions) -> Result<Self, SpreadsheetError> {
        if bytes.len() > options.max_bytes {
            return Err(SpreadsheetError::SyncLimitExceeded {
                bytes: bytes.len(),
                max_bytes: options.max_bytes,
                rows: None,
                max_rows: options.max_rows,
            });
        }
        Ok(Self::new(Cursor::new(bytes), options))
    }
}

impl<R: BufRead> CsvReader<R> {
    pub fn new(reader: R, options: CsvOptions) -> Self {
        Self {
            reader,
            options,
            bytes_read: 0,
            current_line: 1,
            rows_emitted: 0,
            bom_checked: false,
            eof: false,
            pending: Vec::new(),
        }
    }

    #[cfg(feature = "object-store")]
    pub(crate) fn reader_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    /// 读取下一条非空逻辑记录（首条为表头，之后为数据行）。
    pub fn read_record(&mut self) -> Result<Option<(u64, Vec<String>)>, SpreadsheetError> {
        self.strip_bom_once()?;
        loop {
            let Some(first) = self.read_byte()? else {
                return Ok(None);
            };
            if self.advance_if_line_break(first)? {
                continue;
            }
            self.pending.push(first);
            let start_line = self.current_line;
            let record = self.parse_record(start_line)?;
            if record.len() > self.options.max_columns {
                return Err(SpreadsheetError::TooManyColumns {
                    count: record.len(),
                    max: self.options.max_columns,
                });
            }
            return Ok(Some((start_line, record)));
        }
    }

    /// 读取表头与全部数据行（强制校验最大行数与最大列数）。
    pub fn read_all(mut self) -> Result<(Vec<String>, Vec<RawRow>), SpreadsheetError> {
        let Some((_, headers)) = self.read_record()? else {
            return Err(SpreadsheetError::EmptyHeader);
        };
        let mut rows = Vec::new();
        while let Some((line, fields)) = self.read_record()? {
            if self.rows_emitted >= self.options.max_rows {
                return Err(SpreadsheetError::TooManyRows {
                    max: self.options.max_rows,
                });
            }
            self.rows_emitted += 1;
            let cells = fields
                .into_iter()
                .map(|text| {
                    if text.is_empty() {
                        CellValue::Empty
                    } else {
                        CellValue::Text(text)
                    }
                })
                .collect();
            rows.push(RawRow { line, cells });
        }
        Ok((headers, rows))
    }

    fn strip_bom_once(&mut self) -> Result<(), SpreadsheetError> {
        if self.bom_checked {
            return Ok(());
        }
        self.bom_checked = true;
        let mut buf = self.reader.fill_buf()?;
        if buf.starts_with(UTF8_BOM) {
            self.reader.consume(UTF8_BOM.len());
            self.bytes_read += UTF8_BOM.len();
            return Ok(());
        }
        if !buf.is_empty() && buf.len() < UTF8_BOM.len() && buf[0] == UTF8_BOM[0] {
            let mut probe = Vec::with_capacity(UTF8_BOM.len());
            while probe.len() < UTF8_BOM.len() {
                buf = self.reader.fill_buf()?;
                if buf.is_empty() {
                    break;
                }
                let take = (UTF8_BOM.len() - probe.len()).min(buf.len());
                probe.extend_from_slice(&buf[..take]);
                self.reader.consume(take);
                self.bytes_read += take;
            }
            if probe != UTF8_BOM {
                for byte in probe.into_iter().rev() {
                    self.pending.push(byte);
                }
            }
        }
        Ok(())
    }

    fn advance_if_line_break(&mut self, byte: u8) -> Result<bool, SpreadsheetError> {
        if byte == b'\n' {
            self.current_line += 1;
            return Ok(true);
        }
        if byte == b'\r' {
            if self.peek_byte()? == Some(b'\n') {
                let _ = self.read_byte()?;
            }
            self.current_line += 1;
            return Ok(true);
        }
        Ok(false)
    }

    fn parse_record(&mut self, start_line: u64) -> Result<Vec<String>, SpreadsheetError> {
        let mut fields = Vec::new();
        let delimiter = self.options.delimiter;
        loop {
            let (text, ended_by) = self.parse_field(start_line, delimiter)?;
            fields.push(text);
            if fields.len() > self.options.max_columns {
                return Err(SpreadsheetError::TooManyColumns {
                    count: fields.len(),
                    max: self.options.max_columns,
                });
            }
            match ended_by {
                FieldEnd::Delimiter => continue,
                FieldEnd::Record | FieldEnd::Eof => return Ok(fields),
            }
        }
    }

    fn parse_field(
        &mut self,
        start_line: u64,
        delimiter: u8,
    ) -> Result<(String, FieldEnd), SpreadsheetError> {
        let Some(first) = self.read_byte()? else {
            return Ok((String::new(), FieldEnd::Eof));
        };
        if first == b'"' {
            return self.parse_quoted_field(start_line, delimiter);
        }
        if first == delimiter {
            return Ok((String::new(), FieldEnd::Delimiter));
        }
        if self.advance_if_line_break(first)? {
            return Ok((String::new(), FieldEnd::Record));
        }
        let mut raw = vec![first];
        loop {
            self.consume_until_any(&mut raw, |b| {
                b == delimiter || b == b'\n' || b == b'\r' || b == b'"'
            })?;
            let Some(byte) = self.read_byte()? else {
                break;
            };
            if byte == delimiter {
                return finish_field(raw, start_line, FieldEnd::Delimiter);
            }
            if self.advance_if_line_break(byte)? {
                return finish_field(raw, start_line, FieldEnd::Record);
            }
            if byte == b'"' {
                return Err(malformed(
                    start_line,
                    "unexpected quote inside unquoted field",
                ));
            }
            raw.push(byte);
        }
        finish_field(raw, start_line, FieldEnd::Eof)
    }

    fn parse_quoted_field(
        &mut self,
        start_line: u64,
        delimiter: u8,
    ) -> Result<(String, FieldEnd), SpreadsheetError> {
        let mut raw = Vec::new();
        loop {
            self.consume_until_any(&mut raw, |b| b == b'"' || b == b'\n' || b == b'\r')?;
            let Some(byte) = self.read_byte()? else {
                return Err(malformed(start_line, "unclosed quoted field"));
            };
            if byte == b'"' {
                match self.read_byte()? {
                    Some(b'"') => raw.push(b'"'),
                    Some(next) if next == delimiter => {
                        return finish_field(raw, start_line, FieldEnd::Delimiter);
                    }
                    Some(next) if self.advance_if_line_break(next)? => {
                        return finish_field(raw, start_line, FieldEnd::Record);
                    }
                    None => return finish_field(raw, start_line, FieldEnd::Eof),
                    Some(_) => {
                        return Err(malformed(
                            start_line,
                            "unexpected character after closing quote",
                        ));
                    }
                }
                continue;
            }
            if byte == b'\n' || (byte == b'\r' && self.peek_byte()? != Some(b'\n')) {
                self.current_line += 1;
            }
            raw.push(byte);
        }
    }

    fn consume_until_any(
        &mut self,
        raw: &mut Vec<u8>,
        stop: impl Fn(u8) -> bool,
    ) -> Result<(), SpreadsheetError> {
        if !self.pending.is_empty() || self.eof {
            return Ok(());
        }
        loop {
            let buf = self.reader.fill_buf()?;
            if buf.is_empty() {
                self.eof = true;
                return Ok(());
            }
            let pos = buf.iter().position(|&byte| stop(byte));
            let run_len = pos.unwrap_or(buf.len());
            let remaining = self.options.max_bytes.saturating_sub(self.bytes_read);
            if run_len > remaining {
                let over = remaining + 1;
                self.reader.consume(over);
                self.bytes_read += over;
                return Err(self.sync_limit_exceeded());
            }
            if run_len > 0 {
                raw.extend_from_slice(&buf[..run_len]);
                self.reader.consume(run_len);
                self.bytes_read += run_len;
            }
            if pos.is_some() {
                return Ok(());
            }
        }
    }

    fn sync_limit_exceeded(&self) -> SpreadsheetError {
        SpreadsheetError::SyncLimitExceeded {
            bytes: self.bytes_read,
            max_bytes: self.options.max_bytes,
            rows: Some(self.rows_emitted),
            max_rows: self.options.max_rows,
        }
    }

    fn read_byte(&mut self) -> Result<Option<u8>, SpreadsheetError> {
        if let Some(byte) = self.pending.pop() {
            return Ok(Some(byte));
        }
        if self.eof {
            return Ok(None);
        }
        let buf = self.reader.fill_buf()?;
        if buf.is_empty() {
            self.eof = true;
            return Ok(None);
        }
        let byte = buf[0];
        self.reader.consume(1);
        self.bytes_read += 1;
        if self.bytes_read > self.options.max_bytes {
            return Err(self.sync_limit_exceeded());
        }
        Ok(Some(byte))
    }

    fn peek_byte(&mut self) -> Result<Option<u8>, SpreadsheetError> {
        if let Some(&byte) = self.pending.last() {
            return Ok(Some(byte));
        }
        if self.eof {
            return Ok(None);
        }
        let buf = self.reader.fill_buf()?;
        if buf.is_empty() {
            self.eof = true;
            return Ok(None);
        }
        Ok(Some(buf[0]))
    }
}

enum FieldEnd {
    Delimiter,
    Record,
    Eof,
}

fn finish_field(
    raw: Vec<u8>,
    line: u64,
    ended_by: FieldEnd,
) -> Result<(String, FieldEnd), SpreadsheetError> {
    let text = String::from_utf8(raw).map_err(|_| SpreadsheetError::InvalidUtf8 { line })?;
    Ok((text, ended_by))
}

fn malformed(line: u64, detail: &str) -> SpreadsheetError {
    SpreadsheetError::MalformedCsv {
        line,
        detail: detail.to_owned(),
    }
}
