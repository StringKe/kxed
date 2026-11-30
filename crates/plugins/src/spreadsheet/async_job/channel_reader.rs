use crate::spreadsheet::SpreadsheetError;
use bytes::Bytes;
use std::io::{BufRead, Read};
use tokio::sync::mpsc;

/// 将有界异步字节分片通道适配为 `BufRead`，供同步解析器在 `spawn_blocking` 中边拉取边解析。
pub(super) struct ChannelBufReader {
    rx: mpsc::Receiver<Result<Bytes, SpreadsheetError>>,
    current: Bytes,
    pos: usize,
    error: Option<SpreadsheetError>,
}

impl ChannelBufReader {
    pub(super) fn new(rx: mpsc::Receiver<Result<Bytes, SpreadsheetError>>) -> Self {
        Self {
            rx,
            current: Bytes::new(),
            pos: 0,
            error: None,
        }
    }

    pub(super) fn take_error(&mut self) -> Option<SpreadsheetError> {
        self.error.take()
    }
}

impl Read for ChannelBufReader {
    fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
        let buf = self.fill_buf()?;
        let count = buf.len().min(dst.len());
        dst[..count].copy_from_slice(&buf[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl BufRead for ChannelBufReader {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        while self.pos >= self.current.len() {
            self.current = Bytes::new();
            self.pos = 0;
            match self.rx.blocking_recv() {
                Some(Ok(chunk)) if chunk.is_empty() => continue,
                Some(Ok(chunk)) => self.current = chunk,
                Some(Err(error)) => {
                    let message = error.to_string();
                    self.error = Some(error);
                    return Err(std::io::Error::other(message));
                }
                None => return Ok(&[]),
            }
        }
        Ok(&self.current[self.pos..])
    }

    fn consume(&mut self, amt: usize) {
        self.pos = (self.pos + amt).min(self.current.len());
    }
}
