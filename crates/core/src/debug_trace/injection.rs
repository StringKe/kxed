//! 页面注入载荷与严格 CSP 安全的 HTML 渲染。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 首屏 HTML 注入节点携带的紧凑摘要（收起态零额外请求）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DebugBarSummary {
    pub status: u16,
    pub method: String,
    pub route: String,
    pub duration_ms: f64,
    pub warnings: usize,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub badges: BTreeMap<String, String>,
}

/// 供 Livecell `DocumentHook::BodyEnd`、`WebSsr` `SsrDocumentHook` 与 HTML 中间件共享的注入描述。
#[derive(Clone, Debug)]
pub struct DebugBarInjection {
    pub trace_id: String,
    pub endpoint: String,
    pub locale: String,
    pub summary: DebugBarSummary,
}

impl DebugBarInjection {
    /// 生成严格遵守 CSP（零内联脚本）的挂载节点与同源模块脚本标签。
    pub fn to_html(&self, csp_nonce: Option<&str>) -> String {
        let summary_json = serde_json::to_string(&self.summary).unwrap_or_else(|_| "{}".to_owned());
        let trace_id = escape_attr(&self.trace_id);
        let endpoint = escape_attr(&self.endpoint);
        let locale = escape_attr(&self.locale);
        let summary = escape_single_quoted_attr(&summary_json);
        let nonce_attr = match csp_nonce.filter(|n| !n.is_empty()) {
            Some(nonce) => format!(" nonce=\"{}\"", escape_attr(nonce)),
            None => String::new(),
        };
        format!(
            "<div id=\"kxed-debug-root\" data-trace-id=\"{trace_id}\" data-endpoint=\"{endpoint}\" data-locale=\"{locale}\" data-summary='{summary}'></div><script type=\"module\" src=\"{endpoint}/assets/kxed-debug.js\"{nonce_attr}></script>"
        )
    }
}

fn escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_single_quoted_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('\'', "&#39;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
