use serde_json::Value;

/// 小写化后按非字母数字切分；CJK 字符没有空格分词，每个字单独成词。
pub(super) fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for character in text.chars().flat_map(char::to_lowercase) {
        if is_cjk(character) {
            flush(&mut current, &mut tokens);
            tokens.push(character.to_string());
        } else if character.is_alphanumeric() {
            current.push(character);
        } else {
            flush(&mut current, &mut tokens);
        }
    }
    flush(&mut current, &mut tokens);
    tokens
}

/// 每个查询词都必须出现；得分是全部查询词在可搜索字段里的出现次数之和。
pub(super) fn score(document: &Value, fields: &[String], terms: &[String]) -> Option<u32> {
    let tokens: Vec<String> = fields
        .iter()
        .filter_map(|field| document.get(field))
        .flat_map(strings)
        .flat_map(|text| tokenize(&text))
        .collect();
    let mut total = 0_u32;
    for term in terms {
        let count = tokens.iter().filter(|token| *token == term).count();
        if count == 0 {
            return None;
        }
        total = total.saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
    }
    Some(total)
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items.iter().flat_map(strings).collect(),
        _ => Vec::new(),
    }
}

fn flush(current: &mut String, tokens: &mut Vec<String>) {
    if !current.is_empty() {
        tokens.push(std::mem::take(current));
    }
}

fn is_cjk(character: char) -> bool {
    matches!(
        character,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2FA1F}'
    )
}
