//! 标准 Sitemap 0.9、`xhtml:link` 多语言与 Google Image 扩展的流式分片写入器及 `<sitemapindex>` 生成器。

mod types;
mod xml;

#[cfg(test)]
mod tests;

pub use types::{ChangeFreq, SitemapAlternate, SitemapError, SitemapImage, SitemapUrl};

use xml::{
    escape_xml, format_stylesheet_pi, format_url_entry, urlset_open, validate_hreflang,
    validate_url, validate_xml_text, FOOTER_INDEX, FOOTER_URLSET, INDEX_OPEN, XML_DECL,
};

/// Google Sitemap 规范规定的单分片最大 URL 条目数。
pub const MAX_SITEMAP_URLS: usize = 50_000;

/// Google Sitemap 规范规定的单分片最大未压缩字节数（50 MiB）。
pub const MAX_SITEMAP_BYTES: usize = 50 * 1024 * 1024;

#[derive(Default)]
struct Chunk {
    body: String,
    urls: usize,
    has_xhtml: bool,
    has_image: bool,
}

impl Chunk {
    fn projected_bytes(
        &self,
        entry_bytes: usize,
        entry_has_xhtml: bool,
        entry_has_image: bool,
        stylesheet_bytes: usize,
    ) -> usize {
        XML_DECL.len()
            + stylesheet_bytes
            + urlset_open(
                self.has_xhtml || entry_has_xhtml,
                self.has_image || entry_has_image,
            )
            .len()
            + self.body.len()
            + entry_bytes
            + FOOTER_URLSET.len()
    }

    fn render(self, stylesheet: Option<&str>) -> String {
        let open = urlset_open(self.has_xhtml, self.has_image);
        let style = stylesheet.unwrap_or_default();
        let mut xml = String::with_capacity(
            XML_DECL.len() + style.len() + open.len() + self.body.len() + FOOTER_URLSET.len(),
        );
        xml.push_str(XML_DECL);
        xml.push_str(style);
        xml.push_str(open);
        xml.push_str(&self.body);
        xml.push_str(FOOTER_URLSET);
        xml
    }
}

/// 流式分片 Sitemap XML 构建器：自动执行 XML 转义、按需声明 `xmlns:xhtml` / `xmlns:image` 并遵守条目数与字节数上限。
pub struct SitemapWriter {
    max_urls: usize,
    max_bytes: usize,
    stylesheet: Option<String>,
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
            stylesheet: None,
            completed: Vec::new(),
            current: Chunk::default(),
            total_urls: 0,
        }
    }

    /// 在 `<?xml ...?>` 声明后注入 `<?xml-stylesheet type="text/xsl" href="..."?>`，用于浏览器直观预览 Sitemap。
    pub fn with_stylesheet(mut self, href: impl Into<String>) -> Result<Self, SitemapError> {
        let href = href.into();
        self.stylesheet = Some(format_stylesheet_pi(&href)?);
        Ok(self)
    }

    pub fn push_loc(&mut self, loc: impl Into<String>) -> Result<(), SitemapError> {
        self.push(&SitemapUrl::new(loc))
    }

    pub fn push(&mut self, url: &SitemapUrl) -> Result<(), SitemapError> {
        if self.max_urls == 0 {
            return Err(SitemapError::ChunkLimitExceeded);
        }
        validate_url_entry(url)?;
        let entry = format_url_entry(url);
        let has_xhtml = !url.alternates.is_empty();
        let has_image = !url.images.is_empty();
        let stylesheet_bytes = self.stylesheet.as_deref().map_or(0, str::len);
        let fits_current = self.current.urls < self.max_urls
            && self
                .current
                .projected_bytes(entry.len(), has_xhtml, has_image, stylesheet_bytes)
                <= self.max_bytes;
        if !fits_current {
            if self.current.urls > 0 {
                let finished = std::mem::take(&mut self.current);
                self.completed
                    .push(finished.render(self.stylesheet.as_deref()));
            }
            if self
                .current
                .projected_bytes(entry.len(), has_xhtml, has_image, stylesheet_bytes)
                > self.max_bytes
            {
                return Err(SitemapError::ChunkLimitExceeded);
            }
        }
        self.current.body.push_str(&entry);
        self.current.urls += 1;
        self.current.has_xhtml |= has_xhtml;
        self.current.has_image |= has_image;
        self.total_urls += 1;
        Ok(())
    }

    /// 一键写入整组多语言互链 `<url>`，每条自动携带完整 `xhtml:link`（可选附加 `x-default`）。
    pub fn push_localized_cluster(
        &mut self,
        entries: &[(&str, &str)],
        default_href: Option<&str>,
    ) -> Result<(), SitemapError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut alternates =
            Vec::with_capacity(entries.len() + usize::from(default_href.is_some()));
        let mut has_x_default = false;
        for &(hreflang, href) in entries {
            validate_hreflang(hreflang)?;
            validate_url(href)?;
            if hreflang.eq_ignore_ascii_case("x-default") {
                has_x_default = true;
            }
            alternates.push(SitemapAlternate::new(hreflang, href));
        }
        if let Some(href) = default_href {
            validate_url(href)?;
            if !has_x_default {
                alternates.push(SitemapAlternate::new("x-default", href));
            }
        }
        for &(hreflang, href) in entries {
            if hreflang.eq_ignore_ascii_case("x-default") {
                continue;
            }
            self.push(&SitemapUrl::new(href).alternates(alternates.clone()))?;
        }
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
            let current = std::mem::take(&mut self.current);
            self.completed
                .push(current.render(self.stylesheet.as_deref()));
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

fn validate_url_entry(url: &SitemapUrl) -> Result<(), SitemapError> {
    validate_url(&url.loc)?;
    if let Some(priority) = url.priority {
        if !priority.is_finite() || !(0.0..=1.0).contains(&priority) {
            return Err(SitemapError::InvalidPriority);
        }
    }
    for alt in &url.alternates {
        validate_hreflang(&alt.hreflang)?;
        validate_url(&alt.href)?;
    }
    for image in &url.images {
        validate_url(&image.loc)?;
        if let Some(title) = &image.title {
            validate_xml_text(title)?;
        }
        if let Some(caption) = &image.caption {
            validate_xml_text(caption)?;
        }
        if let Some(geo) = &image.geo_location {
            validate_xml_text(geo)?;
        }
        if let Some(license) = &image.license {
            validate_url(license)?;
        }
    }
    Ok(())
}

/// 标准 `<sitemapindex>` XML 生成器，用于多分片站点索引。
#[derive(Default)]
pub struct SitemapIndexWriter {
    stylesheet: Option<String>,
    body: String,
}

impl SitemapIndexWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 在 `<?xml ...?>` 声明后注入 `<?xml-stylesheet type="text/xsl" href="..."?>`。
    pub fn with_stylesheet(mut self, href: impl Into<String>) -> Result<Self, SitemapError> {
        let href = href.into();
        self.stylesheet = Some(format_stylesheet_pi(&href)?);
        Ok(self)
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
        let style = self.stylesheet.as_deref().unwrap_or_default();
        let mut xml = String::with_capacity(
            XML_DECL.len() + style.len() + INDEX_OPEN.len() + self.body.len() + FOOTER_INDEX.len(),
        );
        xml.push_str(XML_DECL);
        xml.push_str(style);
        xml.push_str(INDEX_OPEN);
        xml.push_str(&self.body);
        xml.push_str(FOOTER_INDEX);
        xml
    }
}
