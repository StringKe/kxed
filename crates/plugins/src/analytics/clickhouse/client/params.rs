/// 低于服务端默认上限一半，留出方括号与其他参数的余量。
pub(super) const ARRAY_PARAM_BYTES: usize = 64 * 1024;
/// 元素之间的逗号编码后是 `%2C`。
const ENCODED_SEPARATOR: usize = 3;

/// 用户值只进入 `param_*` URL 参数，语句里只有 `{name:Type}` 占位符。
#[derive(Clone, Default)]
pub(in crate::analytics::clickhouse) struct Params {
    pairs: Vec<(String, String)>,
}

impl Params {
    pub(in crate::analytics::clickhouse) fn bind(&mut self, ty: &str, value: &str) -> String {
        let name = format!("p{}", self.pairs.len());
        self.named(&name, value);
        format!("{{{name}:{ty}}}")
    }

    /// 一组值按编码后长度装进尽量少的数组参数：ClickHouse HTTP 接口每个请求最多解析 1000 个参数，单个参数值按 URL 编码后的长度受 `http_max_field_value_size`（默认 128 KiB）限制。
    pub(in crate::analytics::clickhouse) fn arrays(
        &mut self,
        ty: &str,
        values: &[String],
    ) -> Vec<String> {
        let quoted = ty == "String" || ty.starts_with("DateTime");
        let mut placeholders = Vec::new();
        let mut items = Vec::new();
        let mut encoded = 0;
        for value in values {
            let item = if quoted {
                format!("'{}'", escape(value).replace('\'', "\\'"))
            } else {
                value.clone()
            };
            let size = encoded_len(&item) + ENCODED_SEPARATOR;
            if !items.is_empty() && encoded + size > ARRAY_PARAM_BYTES {
                placeholders.push(self.array(ty, std::mem::take(&mut items)));
                encoded = 0;
            }
            encoded += size;
            items.push(item);
        }
        if !items.is_empty() {
            placeholders.push(self.array(ty, items));
        }
        placeholders
    }

    fn array(&mut self, ty: &str, items: Vec<String>) -> String {
        let name = format!("p{}", self.pairs.len());
        let literal = format!("[{}]", items.join(","));
        self.pairs.push((format!("param_{name}"), literal));
        format!("{{{name}:Array({ty})}}")
    }

    pub(in crate::analytics::clickhouse) fn named(&mut self, name: &str, value: &str) {
        self.pairs.push((format!("param_{name}"), escape(value)));
    }

    pub(in crate::analytics::clickhouse) fn into_pairs(self) -> Vec<(String, String)> {
        self.pairs
    }
}

fn encoded_len(text: &str) -> usize {
    form_urlencoded::byte_serialize(text.as_bytes())
        .map(str::len)
        .sum()
}

/// 参数值按 escaped 文本格式解析，反斜杠与控制字符必须转义。
fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '\t' => escaped.push_str("\\t"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\0' => escaped.push_str("\\0"),
            other => escaped.push(other),
        }
    }
    escaped
}
