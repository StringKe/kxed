use crate::Html;

/// 把 field_store 序列化成浏览器可 JSON.parse 的 raw-text script 节点。
/// 返回 None 表示快照超出预算：渲染 fail-open（省略该块），由调用方标记
/// truncated 让恢复 fail-loud，绝不渲染半份快照。
pub(crate) fn json_script(store: &serde_json::Value, max_bytes: usize) -> Option<Html> {
    let json = serde_json::to_string(store).expect("field store always serializes");
    if json.len() > max_bytes {
        return None;
    }
    let body = escape_raw_text(&json);
    Some(Html::dangerously_from_raw(format!(
        "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">{body}</script>"
    )))
}

/// script raw-text 里 `</` 会提前闭合元素、`<!--` 会切换解析状态；JSON 字符串内
/// 换成 \u003c 转义后 JSON.parse 结果不变。`<` 只可能出现在 JSON 字符串内部，
/// 因此该转义对 store 数据是无损的。
fn escape_raw_text(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut output = String::with_capacity(content.len());
    let mut cursor = 0;
    while let Some(relative) = content[cursor..].find('<') {
        let index = cursor + relative;
        let next = bytes.get(index + 1).copied();
        let hazardous = next == Some(b'/')
            || (next == Some(b'!')
                && bytes.get(index + 2) == Some(&b'-')
                && bytes.get(index + 3) == Some(&b'-'));
        output.push_str(&content[cursor..index]);
        if hazardous {
            output.push_str("\\u003c");
        } else {
            output.push('<');
        }
        cursor = index + 1;
    }
    output.push_str(&content[cursor..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders_store_script_with_stable_morph_key() {
        let html = json_script(&json!({"name": "alice"}), 1024).unwrap();
        assert_eq!(
            html.rendered(),
            "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">{\"name\":\"alice\"}</script>"
        );
    }

    #[test]
    fn escapes_end_tag_and_comment_openers_inside_strings() {
        let html = json_script(
            &json!({"evil": "</script>alert(1)", "html": "<!-- injected"}),
            4096,
        )
        .unwrap();
        let body = html.rendered();
        assert!(body.contains("\\u003c/script>alert(1)"));
        assert!(body.contains("\\u003c!-- injected"));
        assert!(!body.contains("</script>alert"));
        let payload = body
            .split_once('>')
            .map(|(_, rest)| rest)
            .and_then(|rest| rest.rsplit_once("</script>"))
            .map(|(json, _)| json)
            .expect("store script body");
        let parsed: serde_json::Value =
            serde_json::from_str(payload).expect("escaped body is still valid JSON");
        assert_eq!(parsed["evil"], json!("</script>alert(1)"));
        assert_eq!(parsed["html"], json!("<!-- injected"));
    }

    #[test]
    fn skips_snapshot_over_the_byte_budget() {
        let store = json!({"name": "a".repeat(64)});
        assert!(json_script(&store, 16).is_none());
        assert!(json_script(&store, 256).is_some());
    }
}
