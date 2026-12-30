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

/// 一列的宽度变量名。列名里不能直接写进变量名的字符换成 `_` 加码点。
pub(super) fn width_property(name: &str) -> String {
    use std::fmt::Write as _;
    let mut property = String::from("--kxed-col-");
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            property.push(ch);
        } else {
            let _ = write!(property, "_{:x}", u32::from(ch));
        }
    }
    property
}
