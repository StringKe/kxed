//! 节点路径的写法：根是 `$`，标识符键用 `.key`，其余键用带 JSON 转义的 `["key"]`，
//! 数组下标用 `[i]`。复制出的路径因此能直接贴进 JavaScript 或 JSONPath 工具里使用。

/// 路径上的一段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonSegment<'a> {
    Key(&'a str),
    Index(usize),
}

/// 在父路径后追加一段。
pub fn json_path_child(parent: &str, segment: JsonSegment<'_>) -> String {
    match segment {
        JsonSegment::Index(index) => format!("{parent}[{index}]"),
        JsonSegment::Key(key) if is_identifier(key) => format!("{parent}.{key}"),
        JsonSegment::Key(key) => {
            let quoted = serde_json::to_string(key).expect("string key serializes");
            format!("{parent}[{quoted}]")
        }
    }
}

fn is_identifier(key: &str) -> bool {
    let mut characters = key.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_' || first == '$')
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '$'
        })
}
