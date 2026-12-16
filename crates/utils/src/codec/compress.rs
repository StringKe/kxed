//! 有界流式解压工具：基于 `flate2` 提供防 zip-bomb 的 GZIP（RFC 1952）与原始 DEFLATE（RFC 1951）解压。

use flate2::bufread::{DeflateDecoder, GzDecoder};
use std::fmt;
use std::io::{self, Cursor, Read};

const CHUNK_BYTES: usize = 8 * 1024;
const INITIAL_CAPACITY_CAP: usize = 64 * 1024;

/// 有界解压错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CompressionError {
    /// 压缩流格式非法、损坏、被截断、校验失败或尾部含多余字节。
    InvalidData(String),
    /// 解压产出超过调用方声明的字节上限。
    LimitExceeded { limit: usize },
}

impl fmt::Display for CompressionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidData(reason) => write!(formatter, "invalid compressed data: {reason}"),
            Self::LimitExceeded { limit } => {
                write!(formatter, "decompressed payload exceeds {limit} bytes")
            }
        }
    }
}

impl std::error::Error for CompressionError {}

/// 按 `max_bytes` 上限安全解压单成员 RFC 1952 GZIP 数据，超出上限立即中止，避免 zip-bomb 内存放大。
pub fn gunzip_bounded(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, CompressionError> {
    if input.is_empty() {
        return Err(CompressionError::InvalidData("empty gzip input".to_owned()));
    }
    let mut decoder = GzDecoder::new(Cursor::new(input));
    let out = read_bounded(&mut decoder, input.len(), max_bytes)?;
    let consumed = decoder.into_inner().position() as usize;
    if consumed != input.len() {
        return Err(CompressionError::InvalidData(
            "trailing bytes after gzip stream".to_owned(),
        ));
    }
    Ok(out)
}

/// 按 `max_bytes` 上限安全解压原始 RFC 1951 DEFLATE 数据，超出上限立即中止，避免 zip-bomb 内存放大。
pub fn inflate_bounded(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, CompressionError> {
    if input.is_empty() {
        return Err(CompressionError::InvalidData(
            "empty deflate input".to_owned(),
        ));
    }
    let mut decoder = DeflateDecoder::new(Cursor::new(input));
    let out = read_bounded(&mut decoder, input.len(), max_bytes)?;
    let consumed = decoder.into_inner().position() as usize;
    if consumed != input.len() {
        return Err(CompressionError::InvalidData(
            "trailing bytes after deflate stream".to_owned(),
        ));
    }
    Ok(out)
}

fn read_bounded<R: Read>(
    reader: &mut R,
    hint_len: usize,
    max_bytes: usize,
) -> Result<Vec<u8>, CompressionError> {
    let mut out = Vec::with_capacity(hint_len.min(max_bytes).min(INITIAL_CAPACITY_CAP));
    let mut scratch = [0u8; CHUNK_BYTES];
    loop {
        let remaining = max_bytes.saturating_sub(out.len());
        let to_read = remaining.saturating_add(1).min(scratch.len());
        match reader.read(&mut scratch[..to_read]) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                if n > remaining {
                    return Err(CompressionError::LimitExceeded { limit: max_bytes });
                }
                out.extend_from_slice(&scratch[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(CompressionError::InvalidData(error.to_string())),
        }
    }
}
