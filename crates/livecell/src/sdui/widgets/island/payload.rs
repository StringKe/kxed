//! JsIsland 安全 JSON 载荷编码与摘要：把可能逃逸 `<script type="application/json">` 的字符写成标准 JSON `\uXXXX` 转义，`JSON.parse` 无损还原且阻断 XSS 注入。

use serde::Serialize;

pub(super) const EMPTY_PAYLOAD: &str = "{}";

/// 序列化为可安全嵌入 `<script type="application/json">` 的 JSON 文本。
pub(super) fn encode_payload<T: Serialize>(data: &T) -> Result<String, serde_json::Error> {
    let raw = serde_json::to_string(data)?;
    Ok(escape_json_for_script(&raw))
}

/// 将 `<`、`>`、`&` 与 JS 行/段分隔符改写成等价 JSON Unicode 转义，阻断 `</script>` 与 `<!--` 标签逃逸。
pub(super) fn escape_json_for_script(json: &str) -> String {
    let mut output = String::with_capacity(json.len());
    for character in json.chars() {
        match character {
            '<' => output.push_str("\\u003c"),
            '>' => output.push_str("\\u003e"),
            '&' => output.push_str("\\u0026"),
            '\u{2028}' => output.push_str("\\u2028"),
            '\u{2029}' => output.push_str("\\u2029"),
            _ => output.push(character),
        }
    }
    output
}

/// 按挂载器种类与载荷内容生成确定性 16 位十六进制 FNV-1a 摘要，供浏览器端 O(1) 判定是否触发 `update`。
pub(super) fn compute_hash(kind: &str, payload: &str) -> String {
    let mut combined = String::with_capacity(kind.len() + 1 + payload.len());
    combined.push_str(kind);
    combined.push('\0');
    combined.push_str(payload);
    format!("{:016x}", crate::content_hash(&combined))
}
