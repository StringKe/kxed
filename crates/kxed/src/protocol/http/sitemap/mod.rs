//! 标准 Sitemap 0.9 与 `xhtml:link` 多语言扩展的流式分片写入器及 `<sitemapindex>` 生成器。

mod xml;

#[cfg(test)]
mod tests;

use std::fmt;
use xml::{
    escape_xml, format_url_entry, has_control_or_whitespace, validate_url, FOOTER_INDEX,
    FOOTER_URLSET, HEADER_BASIC, HEADER_INDEX, HEADER_XHTML,
};

/// Google Sitemap 规范规定的单分片最大 URL 条目数。
pub const MAX_SITEMAP_URLS: usize = 50_000;

/// Google Sitemap 规范规定的单分片最大未压缩字节数（50 MiB）。
pub const MAX_SITEMAP_BYTES: usize = 50 * 1024 * 1024;

/// Sitemap 条目更新频率提示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeFreq {
    Always,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    Never,
}

impl ChangeFreq {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Yearly => "yearly",
            Self::Never => "never",
        }
    }
}

/// 单条 `xhtml:link rel="alternate" hreflang="..."` 多语言替代地址。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SitemapAlternate {
    pub hreflang: String,
    pub href: String,
}

impl SitemapAlternate {
    pub fn new(hreflang: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            hreflang: hreflang.into(),
            href: href.into(),
        }
    }
}

/// 单条 Sitemap `<url>` 条目。
#[derive(Clone, Debug, PartialEq)]
pub struct SitemapUrl {
    pub loc: String,
    pub lastmod: Option<String>,
    pub changefreq: Option<ChangeFreq>,
    pub priority: Option<f32>,
    pub alternates: Vec<SitemapAlternate>,
}

impl SitemapUrl {
    pub fn new(loc: impl Into<String>) -> Self {
        Self {
            loc: loc.into(),
            lastmod: None,
            changefreq: None,
            priority: None,
            alternates: Vec::new(),
        }
    }

    pub fn lastmod(mut self, lastmod: impl Into<String>) -> Self {
        self.lastmod = Some(lastmod.into());
        self
    }

    pub fn changefreq(mut self, freq: ChangeFreq) -> Self {
        self.changefreq = Some(freq);
        self
    }

    pub fn priority(mut self, priority: f32) -> Self {
        self.priority = Some(priority);
        self
    }

    pub fn alternate(mut self, hreflang: impl Into<String>, href: impl Into<String>) -> Self {
        self.alternates.push(SitemapAlternate::new(hreflang, href));
        self
    }
}

/// Sitemap 构建与分片校验失败类型。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SitemapError {
    EmptyLoc,
    InvalidUrl(String),
    InvalidPriority,
    ChunkLimitExceeded,
}

impl fmt::Display for SitemapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyLoc => formatter.write_str("sitemap url loc must not be empty"),
            Self::InvalidUrl(url) => write!(formatter, "invalid sitemap url: {url}"),
            Self::InvalidPriority => {
                formatter.write_str("sitemap priority must be within 0.0..=1.0")
            }
            Self::ChunkLimitExceeded => {
                formatter.write_str("sitemap entry exceeds configured chunk limits")
            }
        }
    }
}

impl std::error::Error for SitemapError {}

#[derive(Default)]
struct Chunk {
    body: String,
    urls: usize,
    has_xhtml: bool,
}

impl Chunk {
    fn header(has_xhtml: bool) -> &'static str {
        if has_xhtml {
            HEADER_XHTML
        } else {
            HEADER_BASIC
        }
    }

    fn projected_bytes(&self, entry_bytes: usize, entry_has_xhtml: bool) -> usize {
        Self::header(self.has_xhtml || entry_has_xhtml).len()
            + self.body.len()
            + entry_bytes
            + FOOTER_URLSET.len()
    }

    fn render(self) -> String {
        let header = Self::header(self.has_xhtml);
        let mut xml = String::with_capacity(header.len() + self.body.len() + FOOTER_URLSET.len());
        xml.push_str(header);
        xml.push_str(&self.body);
        xml.push_str(FOOTER_URLSET);
        xml
    }
}

/// 流式分片 Sitemap XML 构建器：自动执行 XML 转义、按需声明 `xmlns:xhtml` 并遵守条目数与字节数上限。
pub struct SitemapWriter {
    max_urls: usize,
    max_bytes: usize,
    completed: Vec<String>,
    current: Chunk,
    total_urls: usize,
}

impl Default for SitemapWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl SitemapWriter {
    pub fn new() -> Self {
        Self::with_limits(MAX_SITEMAP_URLS, MAX_SITEMAP_BYTES)
    }

    pub fn with_limits(max_urls: usize, max_bytes: usize) -> Self {
        Self {
            max_urls,
            max_bytes,
            completed: Vec::new(),
            current: Chunk::default(),
            total_urls: 0,
        }
    }

    pub fn push_loc(&mut self, loc: impl Into<String>) -> Result<(), SitemapError> {
        self.push(&SitemapUrl::new(loc))
    }

    pub fn push(&mut self, url: &SitemapUrl) -> Result<(), SitemapError> {
        if self.max_urls == 0 {
            return Err(SitemapError::ChunkLimitExceeded);
        }
        validate_url(&url.loc)?;
        if let Some(priority) = url.priority {
            if !priority.is_finite() || !(0.0..=1.0).contains(&priority) {
                return Err(SitemapError::InvalidPriority);
            }
        }
        for alt in &url.alternates {
            if alt.hreflang.trim().is_empty() || has_control_or_whitespace(&alt.hreflang) {
                return Err(SitemapError::InvalidUrl(alt.hreflang.clone()));
            }
            validate_url(&alt.href)?;
        }
        let entry = format_url_entry(url);
        let has_xhtml = !url.alternates.is_empty();
        let fits_current = self.current.urls < self.max_urls
            && self.current.projected_bytes(entry.len(), has_xhtml) <= self.max_bytes;
        if !fits_current {
            if self.current.urls > 0 {
                let finished = std::mem::take(&mut self.current);
                self.completed.push(finished.render());
            }
            if self.current.projected_bytes(entry.len(), has_xhtml) > self.max_bytes {
                return Err(SitemapError::ChunkLimitExceeded);
            }
        }
        self.current.body.push_str(&entry);
        self.current.urls += 1;
        self.current.has_xhtml |= has_xhtml;
        self.total_urls += 1;
        Ok(())
    }

    pub fn url_count(&self) -> usize {
        self.total_urls
    }

    pub fn chunk_count(&self) -> usize {
        self.completed.len() + usize::from(self.current.urls > 0 || self.completed.is_empty())
    }

    /// 结束写入并返回所有分片 XML（无条目时返回单个空 `<urlset>` 分片）。
    pub fn finish(mut self) -> Vec<String> {
        if self.current.urls > 0 || self.completed.is_empty() {
            self.completed.push(self.current.render());
        }
        self.completed
    }

    /// 确认全部条目落入单一分片并返回该 XML，若已自动切分多片则返回 [`SitemapError::ChunkLimitExceeded`]。
    pub fn finish_single(self) -> Result<String, SitemapError> {
        let mut chunks = self.finish();
        if chunks.len() != 1 {
            return Err(SitemapError::ChunkLimitExceeded);
        }
        Ok(chunks.pop().expect("single chunk exists"))
    }
}

/// 标准 `<sitemapindex>` XML 生成器，用于多分片站点索引。
#[derive(Default)]
pub struct SitemapIndexWriter {
    body: String,
}

impl SitemapIndexWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &mut self,
        loc: impl Into<String>,
        lastmod: Option<&str>,
    ) -> Result<(), SitemapError> {
        use std::fmt::Write as _;
        let loc = loc.into();
        validate_url(&loc)?;
        let _ = write!(self.body, "  <sitemap><loc>{}</loc>", escape_xml(&loc));
        if let Some(lastmod) = lastmod.filter(|value| !value.is_empty()) {
            let _ = write!(self.body, "<lastmod>{}</lastmod>", escape_xml(lastmod));
        }
        self.body.push_str("</sitemap>\n");
        Ok(())
    }

    /// 按分片总数与地址生成函数（传入 0 起分片下标）一次性生成 `<sitemapindex>` XML。
    pub fn from_chunks(
        chunk_count: usize,
        mut url_for_chunk: impl FnMut(usize) -> String,
        lastmod: Option<&str>,
    ) -> Result<String, SitemapError> {
        let mut writer = Self::new();
        for index in 0..chunk_count {
            writer.push(url_for_chunk(index), lastmod)?;
        }
        Ok(writer.finish())
    }

    pub fn finish(self) -> String {
        let mut xml =
            String::with_capacity(HEADER_INDEX.len() + self.body.len() + FOOTER_INDEX.len());
        xml.push_str(HEADER_INDEX);
        xml.push_str(&self.body);
        xml.push_str(FOOTER_INDEX);
        xml
    }
}
