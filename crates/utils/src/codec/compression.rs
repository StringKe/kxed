//! 有界流式压缩与解压（`compression` feature）：强制 `max_bytes` 防止压缩炸弹 OOM。

use flate2::read::{DeflateDecoder, GzDecoder};
use flate2::write::{DeflateEncoder, GzEncoder};
use flate2::Compression;
use std::fmt;
use std::io::{self, Read, Write};

/// 默认有界解压内存上限（32 MiB）。
pub const DEFAULT_MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

const STREAM_CHUNK_BYTES: usize = 8 * 1024;

/// 流式压缩或有界解压错误。
#[derive(Debug)]
#[non_exhaustive]
pub enum DecompressError {
    /// 解压输出超过调用方声明的字节上限，已立即中止读取。
    LimitExceeded { limit: usize },
    /// 底层压缩流损坏或发生 I/O 错误。
    Io(io::Error),
}

impl fmt::Display for DecompressError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded { limit } => {
                write!(
                    formatter,
                    "decompressed payload exceeded limit of {limit} bytes"
                )
            }
            Self::Io(error) => write!(formatter, "compression stream error: {error}"),
        }
    }
}

impl std::error::Error for DecompressError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::LimitExceeded { .. } => None,
            Self::Io(error) => Some(error),
        }
    }
}

impl From<io::Error> for DecompressError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// 将字节切片压缩为 Gzip 格式。
pub fn gzip_compress(input: &[u8]) -> Result<Vec<u8>, DecompressError> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(input)?;
    Ok(encoder.finish()?)
}

/// 将字节切片压缩为原始 Deflate 格式。
pub fn deflate_compress(input: &[u8]) -> Result<Vec<u8>, DecompressError> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(input)?;
    Ok(encoder.finish()?)
}

/// 将字节切片压缩为 Zstd 格式（`level = 0` 使用 Zstd 默认压缩级别）。
pub fn zstd_compress(input: &[u8], level: i32) -> Result<Vec<u8>, DecompressError> {
    Ok(zstd::stream::encode_all(input, level)?)
}

/// 有界 Gzip 解压：输出超过 `max_bytes` 时立即中断并返回 `DecompressError::LimitExceeded`。
pub fn gunzip_bounded(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, DecompressError> {
    gunzip_reader_bounded(input, max_bytes)
}

/// 从任意 `Read` 流执行有界 Gzip 解压。
pub fn gunzip_reader_bounded<R: Read>(
    reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, DecompressError> {
    let decoder = GzDecoder::new(reader);
    read_bounded(decoder, max_bytes)
}

/// 有界 Deflate 解压：输出超过 `max_bytes` 时立即中断并返回 `DecompressError::LimitExceeded`。
pub fn inflate_bounded(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, DecompressError> {
    inflate_reader_bounded(input, max_bytes)
}

/// 从任意 `Read` 流执行有界 Deflate 解压。
pub fn inflate_reader_bounded<R: Read>(
    reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, DecompressError> {
    let decoder = DeflateDecoder::new(reader);
    read_bounded(decoder, max_bytes)
}

/// 有界 Zstd 解压：输出超过 `max_bytes` 时立即中断并返回 `DecompressError::LimitExceeded`。
pub fn zstd_decompress_bounded(input: &[u8], max_bytes: usize) -> Result<Vec<u8>, DecompressError> {
    zstd_decompress_reader_bounded(input, max_bytes)
}

/// 从任意 `Read` 流执行有界 Zstd 解压。
pub fn zstd_decompress_reader_bounded<R: Read>(
    reader: R,
    max_bytes: usize,
) -> Result<Vec<u8>, DecompressError> {
    let decoder = zstd::stream::read::Decoder::new(reader)?;
    read_bounded(decoder, max_bytes)
}

fn read_bounded<R: Read>(mut reader: R, max_bytes: usize) -> Result<Vec<u8>, DecompressError> {
    let mut output = Vec::with_capacity(max_bytes.min(STREAM_CHUNK_BYTES));
    let mut chunk = [0u8; STREAM_CHUNK_BYTES];
    loop {
        let remaining = max_bytes.saturating_sub(output.len());
        let to_read = remaining.saturating_add(1).min(chunk.len());
        let read_len = reader.read(&mut chunk[..to_read])?;
        if read_len == 0 {
            return Ok(output);
        }
        if output.len().saturating_add(read_len) > max_bytes {
            return Err(DecompressError::LimitExceeded { limit: max_bytes });
        }
        output.extend_from_slice(&chunk[..read_len]);
    }
}
