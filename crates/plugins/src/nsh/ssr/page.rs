use super::engine::Output;
use kxed_core::http::StatusCode;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fmt::Write, io};
use url::Url;

/// 每个请求独有的首屏数据和页面默认值。应用中的 Head 可以覆盖默认值。
#[derive(Clone)]
pub struct NshPage {
    pub(super) title: String,
    pub(super) description: Option<String>,
    pub(super) lang: String,
    pub(super) params: Value,
    pub(super) viewport: (u16, u16),
    pub(super) status: StatusCode,
}

impl NshPage {
    /// 仅传入允许在浏览器查看的 JSON 对象，两端通过 host.params 读取。
    pub fn new(title: impl Into<String>, params: Value) -> Self {
        Self {
            title: title.into(),
            description: None,
            lang: "zh-CN".into(),
            params,
            viewport: (390, 844),
            status: StatusCode::OK,
        }
    }

    /// 页面本身的状态码，如商品下架渲染 410 页面让爬虫不收录。只接受 2xx、404、410，其他状态码 panic：
    /// 重定向和服务端错误要由 loader 直接返回 `Err(AppErr)`。
    #[must_use]
    pub fn status(mut self, status: StatusCode) -> Self {
        assert!(
            status.is_success() || status == StatusCode::NOT_FOUND || status == StatusCode::GONE,
            "NshPage::status only accepts 2xx, 404 or 410, got {status}"
        );
        self.status = status;
        self
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn lang(mut self, lang: impl Into<String>) -> Self {
        self.lang = lang.into();
        self
    }

    /// 仅作为初始布局的参考尺寸，浏览器会重新测量。
    #[must_use]
    pub fn viewport(mut self, width: u16, height: u16) -> Self {
        self.viewport = (width.clamp(1, 8192), height.clamp(1, 8192));
        self
    }
}

pub(super) struct Template {
    pub assets: Value,
    prefix: String,
    before_title: String,
    after_title: String,
    /// 构建器标为保留的应用 noscript；模板自带的那条（「需要 JavaScript」）放在已直出的正文后不对，照旧丢弃。
    noscript: String,
    suffix: String,
    build: String,
}

fn split<'a>(s: &'a str, token: &str) -> io::Result<(&'a str, &'a str)> {
    s.split_once(token)
        .ok_or_else(|| io::Error::other(format!("nsh Web 模板缺少 {token}")))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn script_json(value: &Value) -> String {
    value
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

impl Template {
    pub fn parse(html: String, id: &str, source: &str) -> io::Result<Self> {
        let stamp = format!("<meta name=\"kx-nsh-build\" content=\"{id}\">\n");
        let (before, after) = split(&html, &stamp)?;
        let hash = Sha256::new()
            .chain_update(source)
            .chain_update([0])
            .chain_update(before)
            .chain_update(after)
            .finalize();
        if const_hex::encode(hash) != id {
            return Err(io::Error::other("nsh 双端构建版本不一致"));
        }
        let (_, app) = split(&html, r#"<script type="application/json" id="nsh-app">"#)?;
        let manifest: Value =
            serde_json::from_str(split(app, "</script>")?.0).map_err(io::Error::other)?;
        if manifest["base"] != "/" || manifest["rust"] != false {
            return Err(io::Error::other("nsh 水合需要以 / 为根的 TSX Web 产物"));
        }
        let (prefix, rest) = split(&html, "<html lang=\"")?;
        let (_, rest) = split(rest, "\">")?;
        let (before_title, rest) = split(rest, "<title>")?;
        let (_, rest) = split(rest, "</title>")?;
        let (after_title, rest) = split(rest, r#"<div id="app"></div>"#)?;
        let (dropped, suffix) = split(rest, "</noscript>")?;
        let noscript = dropped
            .find("<noscript data-kx-nsh-keep>")
            .map(|at| format!("\n{}</noscript>", &dropped[at..]))
            .unwrap_or_default();
        Ok(Self {
            noscript,
            assets: manifest["assets"].clone(),
            prefix: prefix.into(),
            before_title: before_title.into(),
            after_title: after_title.into(),
            suffix: suffix.into(),
            build: id.into(),
        })
    }

    pub fn document(&self, page: &NshPage, output: Output, mut url: Url) -> Result<String, String> {
        let head = &output.head;
        let lang = escape(head["lang"].as_str().unwrap_or(&page.lang));
        let title = escape(head["title"].as_str().unwrap_or(&page.title));
        let desc = head["description"].as_str().or(page.description.as_deref());
        url.set_query(None);
        let defaults = script_json(&serde_json::json!({
            "title": page.title, "description": page.description,
            "canonical": url.as_str(), "lang": page.lang,
        }));
        if let Some(canonical) = head["canonical"].as_str() {
            url.set_path("/");
            url = url.join(canonical).map_err(|e| e.to_string())?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err("nsh canonical URL 必须使用 HTTP 或 HTTPS".into());
            }
        }
        let mut tags = format!(
            r#"<script type="application/json" id="kx-nsh-defaults">{defaults}</script><link data-nsh-head rel="canonical" href="{}">"#,
            escape(url.as_str())
        );
        let meta = head["meta"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut add = |ty: &str, name: &str, value: &str| {
            let _ = write!(
                tags,
                r#"<meta data-nsh-head {ty}="{}" content="{}">"#,
                escape(name),
                escape(value)
            );
        };
        if let Some(desc) = desc {
            if !meta.iter().any(|m| m["name"] == "description") {
                add("name", "description", desc);
            }
            if !meta.iter().any(|m| m["property"] == "og:description") {
                add("property", "og:description", desc);
            }
        }
        if !meta.iter().any(|m| m["property"] == "og:title") {
            add(
                "property",
                "og:title",
                head["title"].as_str().unwrap_or(&page.title),
            );
        }
        for m in meta {
            let ty = if m["property"].is_string() {
                "property"
            } else {
                "name"
            };
            if let (Some(name), Some(content)) = (m[ty].as_str(), m["content"].as_str()) {
                add(ty, name, content);
            }
        }
        if !head["jsonLd"].is_null() {
            let _ = write!(
                tags,
                r#"<script data-nsh-head type="application/ld+json">{}</script>"#,
                script_json(&head["jsonLd"])
            );
        }
        Ok(format!(
            r#"{}<html lang="{lang}">{}<title>{title}</title>{tags}<style>{}</style>{}
<div id="app"><div class="nsh-root" data-nsh-ssr data-nsh-build="{}">{}</div></div>{}
<div id="status" role="status" hidden></div>
<script type="application/json" id="nsh-params">{}</script>{}"#,
            self.prefix,
            self.before_title,
            include_str!("page.css"),
            self.after_title,
            self.build,
            output.body,
            self.noscript,
            script_json(&page.params),
            self.suffix
        ))
    }
}
