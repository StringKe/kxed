use kxed_core::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode};
use std::fmt::Write as _;

const MARKDOWN_CONTENT_TYPE: &str = "text/markdown; charset=utf-8";
const DEFAULT_LLMS_CACHE_CONTROL: &str = "public, max-age=300";

/// `llms.txt` 单条文档链接。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmsLink {
    pub title: String,
    pub url: String,
    pub description: Option<String>,
}

impl LlmsLink {
    pub fn new(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            url: url.into(),
            description: None,
        }
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// `llms.txt` 分节（对应二级标题 `## <title>` 与条目列表）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmsSection {
    pub title: String,
    pub links: Vec<LlmsLink>,
}

impl LlmsSection {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            links: Vec::new(),
        }
    }

    pub fn link(
        mut self,
        title: impl Into<String>,
        url: impl Into<String>,
        description: Option<&str>,
    ) -> Self {
        let mut link = LlmsLink::new(title, url);
        if let Some(desc) = description {
            link = link.description(desc);
        }
        self.links.push(link);
        self
    }

    pub fn push_link(&mut self, link: LlmsLink) -> &mut Self {
        self.links.push(link);
        self
    }
}

/// 遵循 `llmstxt.org` 规范的 `llms.txt` 与 `llms-full.txt` 构建器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmsTxt {
    title: String,
    summary: Option<String>,
    metadata: Vec<(String, String)>,
    sections: Vec<LlmsSection>,
    documents: Vec<(String, String)>,
}

impl LlmsTxt {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            summary: None,
            metadata: Vec::new(),
            sections: Vec::new(),
            documents: Vec::new(),
        }
    }

    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    pub fn meta(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.push((key.into(), value.into()));
        self
    }

    pub fn section(mut self, title: impl Into<String>, links: Vec<LlmsLink>) -> Self {
        self.sections.push(LlmsSection {
            title: title.into(),
            links,
        });
        self
    }

    pub fn push_section(&mut self, section: LlmsSection) -> &mut Self {
        self.sections.push(section);
        self
    }

    /// 向指定分节追加链接（分节不存在时自动创建）。
    pub fn add_link(mut self, section_title: impl Into<String>, link: LlmsLink) -> Self {
        let section_title = section_title.into();
        if let Some(existing) = self.sections.iter_mut().find(|s| s.title == section_title) {
            existing.links.push(link);
        } else {
            self.sections.push(LlmsSection {
                title: section_title,
                links: vec![link],
            });
        }
        self
    }

    /// 追加一篇完整 Markdown 文档，供 [`Self::llms_full_txt`] 拼接语料。
    pub fn document(mut self, title: impl Into<String>, markdown: impl Into<String>) -> Self {
        self.documents.push((title.into(), markdown.into()));
        self
    }

    /// 渲染标准 `llms.txt` 索引文本。
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# {}\n", self.title.trim());
        if let Some(summary) = &self.summary {
            for line in summary.lines() {
                let _ = writeln!(out, "> {}", line.trim());
            }
            out.push('\n');
        }
        if !self.metadata.is_empty() {
            for (key, value) in &self.metadata {
                let _ = writeln!(out, "- {}: {}", key.trim(), value.trim());
            }
            out.push('\n');
        }
        for section in &self.sections {
            let _ = writeln!(out, "## {}\n", section.title.trim());
            for link in &section.links {
                match &link.description {
                    Some(desc) if !desc.trim().is_empty() => {
                        let _ = writeln!(
                            out,
                            "- [{}]({}): {}",
                            link.title.trim(),
                            link.url.trim(),
                            desc.trim()
                        );
                    }
                    _ => {
                        let _ = writeln!(out, "- [{}]({})", link.title.trim(), link.url.trim());
                    }
                }
            }
            out.push('\n');
        }
        out
    }

    /// 拼接全部文档语料为 `llms-full.txt`，自动剥离正文中的 HTML 注释。
    pub fn llms_full_txt(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "# {}\n", self.title.trim());
        if let Some(summary) = &self.summary {
            for line in summary.lines() {
                let _ = writeln!(out, "> {}", line.trim());
            }
            out.push('\n');
        }
        for (title, body) in &self.documents {
            let cleaned = strip_html_comments(body);
            let _ = writeln!(out, "---\n\n## {}\n\n{}\n", title.trim(), cleaned.trim());
        }
        out
    }
}

/// 剥离 Markdown 正文中的 HTML 注释（`<!-- ... -->`），避免内部标注泄露到 LLM 语料。
pub fn strip_html_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 4..];
        match after_open.find("-->") {
            Some(end) => rest = &after_open[end + 3..],
            None => {
                // 未闭合注释丢弃到末尾，避免截断或 panic。
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 带 blake3 弱 `ETag`、`Cache-Control` 与 `text/markdown; charset=utf-8` 的 Markdown 响应包装。
#[derive(Clone, Debug)]
pub struct EtaggedMarkdown {
    body: String,
    cache_control: HeaderValue,
}

impl EtaggedMarkdown {
    pub fn new(body: impl Into<String>) -> Self {
        Self {
            body: body.into(),
            cache_control: HeaderValue::from_static(DEFAULT_LLMS_CACHE_CONTROL),
        }
    }

    pub fn cache_control(mut self, value: HeaderValue) -> Self {
        self.cache_control = value;
        self
    }

    pub fn etag(&self) -> HeaderValue {
        weak_blake3_etag(self.body.as_bytes())
    }

    /// 结合请求头中的 `If-None-Match` 输出 `304 Not Modified` 或完整 `200 OK` Markdown 响应。
    pub fn into_response_for(self, request_headers: &HeaderMap) -> Response {
        let etag = self.etag();
        if matches_if_none_match(request_headers, &etag) {
            return (
                StatusCode::NOT_MODIFIED,
                [(ETAG, etag), (CACHE_CONTROL, self.cache_control)],
            )
                .into_response();
        }
        (
            StatusCode::OK,
            [
                (
                    CONTENT_TYPE,
                    HeaderValue::from_static(MARKDOWN_CONTENT_TYPE),
                ),
                (ETAG, etag),
                (CACHE_CONTROL, self.cache_control),
            ],
            self.body,
        )
            .into_response()
    }
}

impl IntoResponse for EtaggedMarkdown {
    fn into_response(self) -> Response {
        let etag = self.etag();
        (
            StatusCode::OK,
            [
                (
                    CONTENT_TYPE,
                    HeaderValue::from_static(MARKDOWN_CONTENT_TYPE),
                ),
                (ETAG, etag),
                (CACHE_CONTROL, self.cache_control),
            ],
            self.body,
        )
            .into_response()
    }
}

/// 便捷构造带 blake3 `ETag` 与 `If-None-Match` 304 重验证的 `llms.txt` / Markdown 响应。
pub fn llms_response(request_headers: &HeaderMap, markdown: impl Into<String>) -> Response {
    EtaggedMarkdown::new(markdown).into_response_for(request_headers)
}

pub fn weak_blake3_etag(bytes: &[u8]) -> HeaderValue {
    let hex = blake3::hash(bytes).to_hex();
    let tag = format!("W/\"{}\"", &hex.as_str()[..32]);
    HeaderValue::from_str(&tag).expect("hex etag is a valid header value")
}

pub(crate) fn matches_if_none_match(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let Ok(tag) = etag.to_str() else {
        return false;
    };
    let ours = tag.strip_prefix("W/").unwrap_or(tag);
    headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|candidate| {
            candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == ours
        })
}
