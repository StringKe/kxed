//! 布局组件的 query string 往返。可分享、可回退、可粘贴的状态进 URL，页签因此写在地址里。
//! 改写只动自己那一个键，其余键按原顺序原样保留：同页还可能有表格查询键与产品自己的参数，
//! 重排或丢弃它们会让浏览器回退落到另一个页面状态。

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// query 分量里只保留 URL 无需转义的四个符号，其余一律 percent 编码，
/// `&`、`=`、`+` 与空格因此不会把一个值拆成两段。
const QUERY_ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// 读一个键的值。重复键取最后一个，与浏览器和手写 URL 的行为一致。
pub(crate) fn value(query: &str, key: &str) -> Option<String> {
    pairs(query)
        .filter(|segment| decode(key_of(segment)) == key)
        .map(|segment| decode(segment.split_once('=').map_or("", |(_, value)| value)))
        .last()
}

/// 把一个键写回 query string，其余键原样保留。空值表示删除该键。
pub(crate) fn with_value(query: &str, key: &str, value: &str) -> String {
    let mut parts: Vec<String> = pairs(query)
        .filter(|segment| decode(key_of(segment)) != key)
        .map(str::to_string)
        .collect();
    if !value.is_empty() {
        parts.push(format!("{}={}", encode(key), encode(value)));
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

fn pairs(query: &str) -> impl Iterator<Item = &str> + '_ {
    query
        .trim_start_matches('?')
        .split('&')
        .filter(|segment| !segment.is_empty())
}

fn key_of(segment: &str) -> &str {
    segment.split_once('=').map_or(segment, |(key, _)| key)
}

fn encode(raw: &str) -> String {
    utf8_percent_encode(raw, QUERY_ESCAPE).to_string()
}

/// 表单编码里 `+` 是空格，必须先还原再 percent 解码，否则 `%2B` 会被一并改写。
fn decode(raw: &str) -> String {
    let spaced = raw.replace('+', " ");
    percent_decode_str(&spaced).decode_utf8_lossy().into_owned()
}
