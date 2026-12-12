use super::RELATION_QUERY_KEY;

/// 从 URL query 解析 `relation` 参数值。
pub fn parse_relation_query(query: Option<&str>) -> Option<String> {
    let raw = query?.trim_start_matches('?');
    (!raw.is_empty()).then(|| {
        form_urlencoded::parse(raw.as_bytes())
            .find(|(key, _)| key == RELATION_QUERY_KEY)
            .map(|(_, value)| value.into_owned())
            .filter(|value| !value.is_empty())
    })?
}

/// 在保留其余查询参数的前提下写入或更新 `relation=<slug>`。
pub fn with_relation_query(path: &str, query: Option<&str>, slug: &str) -> (String, String) {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in query
        .into_iter()
        .flat_map(|q| form_urlencoded::parse(q.trim_start_matches('?').as_bytes()))
    {
        if k != RELATION_QUERY_KEY {
            ser.append_pair(&k, &v);
        }
    }
    ser.append_pair(RELATION_QUERY_KEY, slug);
    let encoded = ser.finish();
    (format!("{path}?{encoded}"), encoded)
}
