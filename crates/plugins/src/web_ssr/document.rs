use crate::web_ssr::context::{KxedSsrHydrateContext, KxedSsrResult};
use crate::web_ssr::escape::{escape_html, escape_script_json};
use crate::web_ssr::hook::SsrDocumentHookSlot;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DehydratedPayload<'a> {
    context: &'a KxedSsrHydrateContext,
    calls: &'a Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dehydrated: Option<&'a Map<String, Value>>,
}

/// 渲染最终文档所需全部槽位与元数据。
pub struct DocumentAssemblyInput<'a> {
    pub template_html: &'a str,
    pub result: &'a KxedSsrResult,
    pub response_head: Option<&'a str>,
    pub response_html_attrs: &'a BTreeMap<String, String>,
    pub hook_html: &'a BTreeMap<SsrDocumentHookSlot, String>,
    pub hook_html_attrs: &'a BTreeMap<String, String>,
    pub hydrate_ctx: &'a KxedSsrHydrateContext,
    pub dehydrated_calls: &'a Map<String, Value>,
    pub csp_nonce: Option<&'a str>,
    pub dev_vite_client: Option<&'a str>,
}

/// 将 SSR 结果、5 个 `SsrDocumentHook` 槽位、Dev Vite 客户端与脱水 `__KXED_DATA__` 拼装为完整 HTML。
pub fn assemble_document(input: &DocumentAssemblyInput<'_>) -> String {
    let mut merged_attrs = input.hook_html_attrs.clone();
    if let Some(attrs) = &input.result.html_attrs {
        for (k, v) in attrs {
            merged_attrs.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in input.response_html_attrs {
        merged_attrs.insert(k.clone(), v.clone());
    }

    let mut html = apply_html_attrs(input.template_html, &merged_attrs);

    if let Some(head_start) = input.hook_html.get(&SsrDocumentHookSlot::HeadStart) {
        if !head_start.is_empty() {
            html = insert_after_open_tag(&html, "<head", head_start);
        }
    }

    let mut head_end_buf = String::new();
    if let Some(head) = &input.result.head {
        head_end_buf.push_str(head);
    }
    if let Some(head) = input.response_head {
        head_end_buf.push_str(head);
    }
    if let Some(hook_head_end) = input.hook_html.get(&SsrDocumentHookSlot::HeadEnd) {
        head_end_buf.push_str(hook_head_end);
    }
    if let Some(vite_client) = input.dev_vite_client {
        head_end_buf.push_str(&format!(
            r#"<script type="module" src="{}"></script>"#,
            escape_html(vite_client)
        ));
    }

    let payload = DehydratedPayload {
        context: input.hydrate_ctx,
        calls: input.dehydrated_calls,
        dehydrated: input.result.dehydrated.as_ref(),
    };
    let escaped_json = escape_script_json(&payload).unwrap_or_else(|_| "{}".to_owned());
    let nonce_attr = input
        .csp_nonce
        .map(|nonce| format!(r#" nonce="{}""#, escape_html(nonce)))
        .unwrap_or_default();
    head_end_buf.push_str(&format!(
        r#"<script id="__KXED_DATA__" type="application/json"{nonce_attr}>{escaped_json}</script>"#
    ));
    html = insert_before_close_tag(&html, "</head>", &head_end_buf);

    if let Some(body_start) = input.hook_html.get(&SsrDocumentHookSlot::BodyStart) {
        if !body_start.is_empty() {
            html = insert_after_open_tag(&html, "<body", body_start);
        }
    }

    html = inject_app_markup(&html, &input.result.html);

    if let Some(body_end) = input.hook_html.get(&SsrDocumentHookSlot::BodyEnd) {
        if !body_end.is_empty() {
            html = insert_before_close_tag(&html, "</body>", body_end);
        }
    }

    html
}

/// 仅将 `SsrDocumentHook` 5 个槽位拼装进未渲染 `index.html` 壳页，不注入 SSR 标记与 `__KXED_DATA__`。
pub(crate) fn assemble_shell_document(
    template_html: &str,
    hook_html: &BTreeMap<SsrDocumentHookSlot, String>,
    hook_html_attrs: &BTreeMap<String, String>,
) -> String {
    let mut html = apply_html_attrs(template_html, hook_html_attrs);

    if let Some(head_start) = hook_html.get(&SsrDocumentHookSlot::HeadStart) {
        if !head_start.is_empty() {
            html = insert_after_open_tag(&html, "<head", head_start);
        }
    }
    if let Some(head_end) = hook_html.get(&SsrDocumentHookSlot::HeadEnd) {
        if !head_end.is_empty() {
            html = insert_before_close_tag(&html, "</head>", head_end);
        }
    }
    if let Some(body_start) = hook_html.get(&SsrDocumentHookSlot::BodyStart) {
        if !body_start.is_empty() {
            html = insert_after_open_tag(&html, "<body", body_start);
        }
    }
    if let Some(body_end) = hook_html.get(&SsrDocumentHookSlot::BodyEnd) {
        if !body_end.is_empty() {
            html = insert_before_close_tag(&html, "</body>", body_end);
        }
    }

    html
}

fn apply_html_attrs(template: &str, attrs: &BTreeMap<String, String>) -> String {
    if attrs.is_empty() {
        return template.to_owned();
    }
    let Some(start) = find_tag_start(template, "<html") else {
        return template.to_owned();
    };
    let Some(rel_end) = template[start..].find('>') else {
        return template.to_owned();
    };
    let tag_end = start + rel_end;
    let existing_tag = &template[start..=tag_end];
    let mut existing = parse_tag_attrs(&existing_tag[5..existing_tag.len() - 1]);
    for (k, v) in attrs {
        if is_valid_attr_name(k) {
            if let Some(slot) = existing.iter_mut().find(|(ek, _)| ek == k) {
                slot.1 = v.clone();
            } else {
                existing.push((k.clone(), v.clone()));
            }
        }
    }
    let mut rebuilt = String::from("<html");
    for (k, v) in existing {
        rebuilt.push(' ');
        rebuilt.push_str(&k);
        rebuilt.push_str("=\"");
        rebuilt.push_str(&escape_html(&v));
        rebuilt.push('"');
    }
    rebuilt.push('>');

    let mut out = String::with_capacity(template.len() + rebuilt.len());
    out.push_str(&template[..start]);
    out.push_str(&rebuilt);
    out.push_str(&template[tag_end + 1..]);
    out
}

fn parse_tag_attrs(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = raw.trim();
    while !rest.is_empty() {
        let name_end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let name = rest[..name_end].trim();
        rest = rest[name_end..].trim_start();
        if let Some(after_eq) = rest.strip_prefix('=') {
            rest = after_eq.trim_start();
            let (val, next) = if let Some(quoted) = rest.strip_prefix('"') {
                if let Some(end) = quoted.find('"') {
                    (&quoted[..end], &quoted[end + 1..])
                } else {
                    (quoted, "")
                }
            } else if let Some(quoted) = rest.strip_prefix('\'') {
                if let Some(end) = quoted.find('\'') {
                    (&quoted[..end], &quoted[end + 1..])
                } else {
                    (quoted, "")
                }
            } else {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                (&rest[..end], &rest[end..])
            };
            if is_valid_attr_name(name) {
                out.push((name.to_owned(), val.to_owned()));
            }
            rest = next.trim_start();
        } else {
            if is_valid_attr_name(name) {
                out.push((name.to_owned(), String::new()));
            }
        }
    }
    out
}

fn is_valid_attr_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

fn find_tag_start(html: &str, prefix: &str) -> Option<usize> {
    let lower = html.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(pos) = lower[offset..].find(prefix) {
        let idx = offset + pos;
        let next = lower.as_bytes().get(idx + prefix.len()).copied();
        if matches!(next, Some(b'>' | b' ' | b'\t' | b'\r' | b'\n')) {
            return Some(idx);
        }
        offset = idx + prefix.len();
    }
    None
}

fn insert_after_open_tag(html: &str, open_prefix: &str, fragment: &str) -> String {
    if let Some(start) = find_tag_start(html, open_prefix) {
        if let Some(rel_end) = html[start..].find('>') {
            let pos = start + rel_end + 1;
            let mut out = String::with_capacity(html.len() + fragment.len());
            out.push_str(&html[..pos]);
            out.push_str(fragment);
            out.push_str(&html[pos..]);
            return out;
        }
    }
    format!("{fragment}{html}")
}

fn insert_before_close_tag(html: &str, close_tag: &str, fragment: &str) -> String {
    let lower = html.to_ascii_lowercase();
    if let Some(pos) = lower.rfind(close_tag) {
        let mut out = String::with_capacity(html.len() + fragment.len());
        out.push_str(&html[..pos]);
        out.push_str(fragment);
        out.push_str(&html[pos..]);
        return out;
    }
    format!("{html}{fragment}")
}

fn inject_app_markup(html: &str, ssr_html: &str) -> String {
    for (marker, open, close) in [
        (r#"<div id="app"></div>"#, r#"<div id="app">"#, "</div>"),
        (r#"<div id="root"></div>"#, r#"<div id="root">"#, "</div>"),
        ("<!--app-html-->", "", ""),
        ("<!--ssr-outlet-->", "", ""),
    ] {
        if let Some((before, after)) = html.split_once(marker) {
            return format!("{before}{open}{ssr_html}{close}{after}");
        }
    }
    insert_before_close_tag(html, "</body>", ssr_html)
}
