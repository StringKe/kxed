//! topic 与 matchit 路由之间的一一映射：`.` 分段换成 `/`，含 `/` 的 topic 不匹配任何模式。

pub(crate) fn path_of(topic: &str) -> Option<String> {
    if topic.is_empty() || topic.contains('/') {
        return None;
    }
    Some(format!("/{}", topic.replace('.', "/")))
}

/// 模式里出现 `/` 会与 `.` 分段混淆，直接拒绝。
pub(crate) fn route_of(pattern: &str) -> Result<String, String> {
    if pattern.is_empty() || pattern.contains('/') {
        return Err(format!(
            "topic pattern {pattern:?} must be non-empty and use '.' between segments"
        ));
    }
    Ok(format!("/{}", pattern.replace('.', "/")))
}
