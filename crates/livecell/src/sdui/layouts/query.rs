//! 布局组件的 query string 往返。可分享、可回退、可粘贴的状态进 URL，页签因此写在地址里。
//! 改写只动自己那一个键，其余键按原顺序原样保留：同页还可能有表格查询键与产品自己的参数，重排或丢弃它们会让浏览器回退落到另一个页面状态。

/// 读一个键的值。重复键取最后一个，与浏览器和手写 URL 的行为一致。
pub(crate) fn value(query: &str, key: &str) -> Option<String> {
    form_urlencoded::parse(query.trim_start_matches('?').as_bytes())
        .filter(|(name, _)| name == key)
        .map(|(_, value)| value.into_owned())
        .last()
}

/// 把一个键写回 query string，其余键原样保留。空值表示删除该键。
pub(crate) fn replace_value(query: &str, key: &str, value: &str) -> String {
    let mut parts: Vec<String> = raw_pairs(query)
        .filter(|segment| segment_key(segment) != key)
        .map(str::to_string)
        .collect();
    if !value.is_empty() {
        parts.push(pair(key, value));
    }
    parts.join("&")
}

/// 拼出完整地址。query 为空时只留路径，path 为空时留下相对当前地址的 query。
pub(crate) fn location(path: &str, query: &str) -> String {
    if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    }
}

pub(crate) fn pair(key: &str, value: &str) -> String {
    format!(
        "{}={}",
        kxed_utils::codec::encode_url_component(key),
        kxed_utils::codec::encode_url_component(value)
    )
}

/// 原样保留的 segment 只在比较归属时解码键名。
pub(crate) fn segment_key(segment: &str) -> String {
    form_urlencoded::parse(segment.as_bytes())
        .next()
        .map(|(key, _)| key.into_owned())
        .unwrap_or_default()
}

pub(crate) fn raw_pairs(query: &str) -> impl Iterator<Item = &str> + '_ {
    query
        .trim_start_matches('?')
        .split('&')
        .filter(|segment| !segment.is_empty())
}
