use serde_json::Value;

/// 按点分路径查记录或 store 字段；顶层有同名带点键时直接命中，与 store 扁平化约定一致。
pub(crate) fn lookup<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    if let Value::Object(values) = root {
        if let Some(value) = values.get(path) {
            return Some(value);
        }
    }
    path.split('.')
        .try_fold(root, |value, segment| match value {
            Value::Object(values) => values.get(segment),
            Value::Array(values) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| values.get(index)),
            _ => None,
        })
}
