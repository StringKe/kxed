//! RFC 9110 §14.1.2 单段 `Range` 请求头解析，替代 `http-range-header`。

/// 已校验的闭区间字节范围 `[start, end]`（`start <= end < total_len`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    /// 当前区间的字节长度。
    pub const fn len(&self) -> u64 {
        self.end - self.start + 1
    }

    pub const fn is_empty(&self) -> bool {
        false
    }
}

/// 单段 Range 解析失败原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeError {
    /// 语法非法或包含多段范围（调用方应忽略 Range 返回 200）。
    InvalidSyntax,
    /// 语法合法但超出资源长度（调用方应返回 416）。
    Unsatisfiable,
}

/// 按 RFC 9110 解析单个 `bytes=...` 范围：支持 `start-end`、`start-` 与 `-suffix`。
/// 多段范围（含 `,`）返回 `RangeError::InvalidSyntax`。
pub fn parse_single_range(header: &str, total_len: u64) -> Result<ByteRange, RangeError> {
    let trimmed = header.trim();
    let Some(spec) = trimmed.strip_prefix("bytes=").or_else(|| {
        let (unit, rest) = trimmed.split_once('=')?;
        unit.eq_ignore_ascii_case("bytes").then_some(rest)
    }) else {
        return Err(RangeError::InvalidSyntax);
    };
    let spec = spec.trim();
    if spec.is_empty() || spec.contains(',') {
        return Err(RangeError::InvalidSyntax);
    }
    let Some((start_str, end_str)) = spec.split_once('-') else {
        return Err(RangeError::InvalidSyntax);
    };
    if end_str.contains('-') {
        return Err(RangeError::InvalidSyntax);
    }
    if start_str.is_empty() {
        let suffix = parse_digits(end_str)?;
        if suffix == 0 || total_len == 0 {
            return Err(RangeError::Unsatisfiable);
        }
        let start = total_len.saturating_sub(suffix);
        return Ok(ByteRange {
            start,
            end: total_len - 1,
        });
    }
    let start = parse_digits(start_str)?;
    if total_len == 0 || start >= total_len {
        return Err(RangeError::Unsatisfiable);
    }
    if end_str.is_empty() {
        return Ok(ByteRange {
            start,
            end: total_len - 1,
        });
    }
    let end = parse_digits(end_str)?;
    if end < start {
        return Err(RangeError::InvalidSyntax);
    }
    Ok(ByteRange {
        start,
        end: end.min(total_len - 1),
    })
}

fn parse_digits(input: &str) -> Result<u64, RangeError> {
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RangeError::InvalidSyntax);
    }
    input.parse::<u64>().map_err(|_| RangeError::InvalidSyntax)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_single_ranges() {
        assert_eq!(
            parse_single_range("bytes=0-9", 100),
            Ok(ByteRange { start: 0, end: 9 })
        );
        assert_eq!(
            parse_single_range("bytes=90-", 100),
            Ok(ByteRange { start: 90, end: 99 })
        );
        assert_eq!(
            parse_single_range("bytes=-10", 100),
            Ok(ByteRange { start: 90, end: 99 })
        );
        assert_eq!(
            parse_single_range("bytes=50-500", 100),
            Ok(ByteRange { start: 50, end: 99 })
        );
        assert_eq!(
            parse_single_range("bytes=-500", 100),
            Ok(ByteRange { start: 0, end: 99 })
        );
    }

    #[test]
    fn rejects_invalid_and_unsatisfiable_ranges() {
        assert_eq!(
            parse_single_range("bytes=0-1, 2-3", 100),
            Err(RangeError::InvalidSyntax)
        );
        assert_eq!(
            parse_single_range("bytes=10-5", 100),
            Err(RangeError::InvalidSyntax)
        );
        assert_eq!(
            parse_single_range("bytes=100-105", 100),
            Err(RangeError::Unsatisfiable)
        );
        assert_eq!(
            parse_single_range("bytes=-0", 100),
            Err(RangeError::Unsatisfiable)
        );
        assert_eq!(
            parse_single_range("bytes=0-0", 0),
            Err(RangeError::Unsatisfiable)
        );
    }
}
