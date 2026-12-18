//! 通用 URL query 标签参数读写：保留其余查询参数，支持自定义参数名与按需重置关联参数。

/// 从 URL query 解析指定键名的非空值。
pub fn parse_tab_query(query: Option<&str>, key: &str) -> Option<String> {
    let raw = query?.trim_start_matches('?');
    (!raw.is_empty()).then(|| {
        form_urlencoded::parse(raw.as_bytes())
            .find(|(k, _)| k == key)
            .map(|(_, value)| value.into_owned())
            .filter(|value| !value.is_empty())
    })?
}

/// 在保留其余查询参数的前提下写入或更新 `<key>=<slug>`，并可顺带清除需要随切换重置的参数。
pub fn with_tab_query(
    path: &str,
    query: Option<&str>,
    key: &str,
    slug: &str,
    reset_keys: &[String],
) -> (String, String) {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in query
        .into_iter()
        .flat_map(|q| form_urlencoded::parse(q.trim_start_matches('?').as_bytes()))
    {
        if k != key && !reset_keys.iter().any(|drop_key| drop_key == k.as_ref()) {
            ser.append_pair(&k, &v);
        }
    }
    ser.append_pair(key, slug);
    let encoded = ser.finish();
    (format!("{path}?{encoded}"), encoded)
}
