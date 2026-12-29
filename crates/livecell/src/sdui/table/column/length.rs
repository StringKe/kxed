/// 只放行能安全写进 inline style 的长度：数字加单位，或纯字母与连字符的关键字。
/// 放开任意字符串等于让 `10px;position:fixed` 这类声明直接进样式。
pub(crate) fn css_length(raw: &str) -> Option<&str> {
    let text = raw.trim();
    if text.is_empty() || text.len() > 24 {
        return None;
    }
    if text
        .bytes()
        .all(|byte| byte.is_ascii_alphabetic() || byte == b'-')
    {
        return Some(text);
    }
    let mut digits = 0usize;
    let mut unit = 0usize;
    for byte in text.bytes() {
        match byte {
            b'0'..=b'9' | b'.' if unit == 0 => digits += 1,
            b'%' => unit += 1,
            byte if byte.is_ascii_alphabetic() => unit += 1,
            _ => return None,
        }
    }
    (digits > 0 && unit <= 4).then_some(text)
}
