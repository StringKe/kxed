//! 高频大小写转换与字符串切片/匹配原语。

/// 将文本转换为 `snake_case`（仅保留 ASCII 字母数字，按词边界用 `_` 连接并小写）。
pub fn to_snake_case(input: &str) -> String {
    join_words(input, '_')
}

/// 将文本转换为 `kebab-case`（仅保留 ASCII 字母数字，按词边界用 `-` 连接并小写）。
pub fn to_kebab_case(input: &str) -> String {
    join_words(input, '-')
}

/// 将文本转换为 `camelCase`（首词全小写，后续各词首字母大写其余小写）。
pub fn to_camel_case(input: &str) -> String {
    let words = split_ascii_words(input);
    let mut output = String::with_capacity(input.len());
    for (index, word) in words.iter().enumerate() {
        if index == 0 {
            push_ascii_lowercase(&mut output, word);
        } else {
            push_capitalized(&mut output, word);
        }
    }
    output
}

/// 将文本转换为 `PascalCase`（各词首字母大写其余小写）。
pub fn to_pascal_case(input: &str) -> String {
    let words = split_ascii_words(input);
    let mut output = String::with_capacity(input.len());
    for word in &words {
        push_capitalized(&mut output, word);
    }
    output
}

/// 将文本转换为 `Title Case`（各词首字母大写其余小写，以单个空格连接）。
pub fn to_title_case(input: &str) -> String {
    let words = split_ascii_words(input);
    let mut output = String::with_capacity(input.len());
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            output.push(' ');
        }
        push_capitalized(&mut output, word);
    }
    output
}

/// 跳过空字符串与纯空白项后，使用 `sep` 拼接非空片段。
pub fn join_non_empty<I, S>(parts: I, sep: &str) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut output = String::new();
    let mut first = true;
    for part in parts {
        let piece = part.as_ref().trim();
        if piece.is_empty() {
            continue;
        }
        if !first {
            output.push_str(sep);
        }
        output.push_str(piece);
        first = false;
    }
    output
}

/// 返回首个 `needle` 之后的子串；`needle` 为空或未找到时返回 `None`。
pub fn after<'a>(input: &'a str, needle: &str) -> Option<&'a str> {
    if needle.is_empty() {
        return None;
    }
    input.split_once(needle).map(|(_, tail)| tail)
}

/// 返回首个 `needle` 之前的子串；`needle` 为空或未找到时返回 `None`。
pub fn before<'a>(input: &'a str, needle: &str) -> Option<&'a str> {
    if needle.is_empty() {
        return None;
    }
    input.split_once(needle).map(|(head, _)| head)
}

/// 返回首个 `start` 之后、其后首个 `end` 之前的子串；任一边界为空或缺失返回 `None`。
pub fn between<'a>(input: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let tail = after(input, start)?;
    before(tail, end)
}

/// 判断字符串是否以 `prefixes` 中任意前缀开头。
pub fn starts_with_any(input: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| input.starts_with(prefix))
}

/// 判断字符串是否以 `suffixes` 中任意后缀结尾。
pub fn ends_with_any(input: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|suffix| input.ends_with(suffix))
}

fn join_words(input: &str, separator: char) -> String {
    let words = split_ascii_words(input);
    let mut output = String::with_capacity(input.len());
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            output.push(separator);
        }
        push_ascii_lowercase(&mut output, word);
    }
    output
}

fn push_ascii_lowercase(output: &mut String, word: &str) {
    for ch in word.chars() {
        output.push(ch.to_ascii_lowercase());
    }
}

fn push_capitalized(output: &mut String, word: &str) {
    let mut chars = word.chars();
    if let Some(first) = chars.next() {
        output.push(first.to_ascii_uppercase());
        for ch in chars {
            output.push(ch.to_ascii_lowercase());
        }
    }
}

fn split_ascii_words(input: &str) -> Vec<&str> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut words = Vec::new();
    let mut index = 0;

    while index < len {
        while index < len && !bytes[index].is_ascii_alphanumeric() {
            index += 1;
        }
        if index >= len {
            break;
        }
        let mut word_start = index;
        index += 1;
        while index < len && bytes[index].is_ascii_alphanumeric() {
            let prev = bytes[index - 1];
            let curr = bytes[index];
            let next = bytes.get(index + 1).copied();
            let boundary = ((prev.is_ascii_lowercase() || prev.is_ascii_digit())
                && curr.is_ascii_uppercase())
                || (prev.is_ascii_uppercase()
                    && curr.is_ascii_uppercase()
                    && next.is_some_and(|n| n.is_ascii_lowercase()));
            if boundary {
                words.push(&input[word_start..index]);
                word_start = index;
            }
            index += 1;
        }
        words.push(&input[word_start..index]);
    }
    words
}
