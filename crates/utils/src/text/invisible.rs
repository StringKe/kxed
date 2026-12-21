//! 不可见字符、双向控制字符拦截与统一文本规范化入口。
//! 码位集合对齐 Unicode `Default_Ignorable_Code_Point` 与双向控制符（清单见同目录 `invisible.txt`）。

use unicode_normalization::UnicodeNormalization;

/// 判断字符是否属于双向控制符或 Unicode `Default_Ignorable_Code_Point`（全仓共享清单 `invisible.txt`）。
pub const fn is_invisible_or_bidi_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// 判断字符是否为账户/标识文本禁止出现的控制字符或不可见/双向控制字符。
pub const fn is_forbidden_identifier_char(ch: char) -> bool {
    ch.is_control() || is_invisible_or_bidi_char(ch)
}

/// 判断文本是否包含任何控制字符、双向控制字符或不可见字符。
pub fn contains_invisible_or_control(input: &str) -> bool {
    input.chars().any(is_forbidden_identifier_char)
}

/// 移除文本中的所有控制字符、双向控制字符与不可见字符。
pub fn strip_invisible_and_control(input: &str) -> String {
    input
        .chars()
        .filter(|ch| !is_forbidden_identifier_char(*ch))
        .collect()
}

/// 统一展示文本规范化：执行 NFKC 规范化、剔除控制与不可见/双向字符并裁剪首尾空白。
pub fn normalize_display_text(input: &str) -> String {
    let cleaned: String = input
        .nfkc()
        .filter(|ch| !is_forbidden_identifier_char(*ch))
        .collect();
    cleaned.trim().to_owned()
}

/// 统一标识文本规范化：先拒绝含控制或不可见/双向字符的输入，再执行 NFKC 与首尾裁剪；结果为空则返回 `None`。
pub fn normalize_identifier(input: &str) -> Option<String> {
    if contains_invisible_or_control(input) {
        return None;
    }
    let normalized: String = input.nfkc().collect();
    let trimmed = normalized.trim();
    if trimmed.is_empty() || contains_invisible_or_control(trimmed) {
        return None;
    }
    Some(trimmed.to_owned())
}

/// 判断文本是否为安全的展示或账户名：非空、首尾无空白、字符数不超过 `max_chars` 且不含控制/不可见/双向字符。
pub fn is_safe_display_text(input: &str, max_chars: usize) -> bool {
    !input.is_empty()
        && input.trim() == input
        && input.chars().count() <= max_chars
        && !contains_invisible_or_control(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invisible_characters_match_the_shared_list() {
        let listed: Vec<std::ops::RangeInclusive<u32>> = include_str!("invisible.txt")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let (start, end) = line.split_once("..").unwrap_or((line, line));
                let hex = |value: &str| u32::from_str_radix(value, 16).unwrap();
                hex(start)..=hex(end)
            })
            .collect();
        for code in 0..=0x10FFFF_u32 {
            if let Some(ch) = char::from_u32(code) {
                let expected = listed.iter().any(|range| range.contains(&code));
                assert_eq!(is_invisible_or_bidi_char(ch), expected, "U+{code:04X}");
            }
        }
    }

    #[test]
    fn safe_display_text_and_normalization_reject_bidi_control_and_invisible_chars() {
        assert!(is_safe_display_text("Alice Admin", 80));
        assert!(is_safe_display_text("张伟", 80));
        for bad in [
            "",
            " alice",
            "alice ",
            "x\n1",
            "tab\tbed",
            "bell\u{0007}",
            "rtl\u{202E}txt",
            "mark\u{200F}",
            "isolate\u{2067}",
            "admin\u{200B}",
            "ad\u{00AD}min",
            "join\u{2060}er",
            "\u{FEFF}bom",
        ] {
            assert!(!is_safe_display_text(bad, 80), "{bad:?}");
        }
        assert!(!is_safe_display_text(&"a".repeat(81), 80));

        assert_eq!(
            normalize_identifier("  Ａｌｉｃｅ  "),
            Some("Alice".to_owned())
        );
        assert_eq!(normalize_identifier("   "), None);
        assert_eq!(normalize_identifier("al\u{200B}ice"), None);
        assert_eq!(normalize_identifier("al\u{202E}ice"), None);
        assert_eq!(normalize_identifier("al\nice"), None);

        assert_eq!(
            normalize_display_text("  Ａｌ\u{200B}ｉｃｅ\u{202E}  "),
            "Alice"
        );
        assert_eq!(strip_invisible_and_control("a\u{00AD}b\nc\u{FEFF}"), "abc");
    }
}
