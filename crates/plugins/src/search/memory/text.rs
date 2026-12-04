use serde_json::Value;
use std::collections::HashMap;

/// 小写化后按非字母数字切分；CJK 字符没有空格分词，每个字单独成词。
pub(super) fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    visit_tokens(text, |token| tokens.push(token));
    tokens
}

/// 统计文档各可搜索字段中每个词项的出现次数，供倒排索引增量维护。
pub(super) fn term_freqs(document: &Value, fields: &[String]) -> Vec<(String, u32)> {
    let mut counts: HashMap<String, u32> = HashMap::new();
    for field in fields {
        if let Some(value) = document.get(field) {
            visit_value_tokens(value, &mut counts);
        }
    }
    counts.into_iter().collect()
}

fn visit_value_tokens(value: &Value, counts: &mut HashMap<String, u32>) {
    match value {
        Value::String(text) => visit_tokens(text, |token| {
            let entry = counts.entry(token).or_insert(0);
            *entry = entry.saturating_add(1);
        }),
        Value::Array(items) => {
            for item in items {
                visit_value_tokens(item, counts);
            }
        }
        _ => {}
    }
}

fn visit_tokens(text: &str, mut emit: impl FnMut(String)) {
    let mut current = String::new();
    for character in text.chars().flat_map(char::to_lowercase) {
        if is_cjk(character) {
            if !current.is_empty() {
                emit(std::mem::take(&mut current));
            }
            emit(character.to_string());
        } else if character.is_alphanumeric() {
            current.push(character);
        } else if !current.is_empty() {
            emit(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        emit(current);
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
