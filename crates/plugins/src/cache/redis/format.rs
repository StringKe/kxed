//! 值 key 的存储格式：1 字节格式标记（`1`）加 8 字节绝对期限（Unix 毫秒，大端），其后为载荷字节。
//! 标记用于区分空字节载荷与未命中；读到未知格式标记时按未命中处理并计数，避免按不匹配的头部布局解码。

const MARKER: u8 = 1;
pub(super) const HEADER: usize = 9;

pub(super) enum Stored<'a> {
    Value {
        deadline: u64,
        value: &'a [u8],
    },
    /// key 不存在，或是 `increment` 的计数（十进制整数串，不带头）。
    Absent,
    /// 格式标记不匹配或 9 字节头不完整。
    Unknown,
}

pub(super) fn encode(deadline: u64, value: &[u8]) -> Vec<u8> {
    let mut stored = Vec::with_capacity(value.len() + HEADER);
    stored.push(MARKER);
    stored.extend_from_slice(&deadline.to_be_bytes());
    stored.extend_from_slice(value);
    stored
}

pub(super) fn decode(bytes: &[u8]) -> Stored<'_> {
    if bytes.is_empty() || is_counter(bytes) {
        return Stored::Absent;
    }
    if bytes.len() < HEADER || bytes[0] != MARKER {
        return Stored::Unknown;
    }
    let mut deadline = [0_u8; 8];
    deadline.copy_from_slice(&bytes[1..HEADER]);
    Stored::Value {
        deadline: u64::from_be_bytes(deadline),
        value: &bytes[HEADER..],
    }
}

fn is_counter(bytes: &[u8]) -> bool {
    let digits = bytes.strip_prefix(b"-").unwrap_or(bytes);
    !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_marker_decodes_and_counters_read_as_absent() {
        let stored = encode(42, b"value");
        assert!(matches!(
            decode(&stored),
            Stored::Value {
                deadline: 42,
                value: b"value"
            }
        ));
        assert!(matches!(
            decode(&encode(7, b"")),
            Stored::Value {
                deadline: 7,
                value: b""
            }
        ));
        for counter in [&b"0"[..], b"17", b"-3"] {
            assert!(matches!(decode(counter), Stored::Absent), "{counter:?}");
        }
        assert!(matches!(decode(b""), Stored::Absent));
        let mut future = stored.clone();
        future[0] = 2;
        for unknown in [&future[..], &stored[..HEADER - 1], b"-", b"{\"json\":1}"] {
            assert!(matches!(decode(unknown), Stored::Unknown), "{unknown:?}");
        }
    }
}
