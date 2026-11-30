use super::{SitemapError, SitemapUrl};
use std::fmt::Write as _;

pub(super) const HEADER_BASIC: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n";
pub(super) const HEADER_XHTML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n";
pub(super) const FOOTER_URLSET: &str = "</urlset>\n";
pub(super) const HEADER_INDEX: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n";
pub(super) const FOOTER_INDEX: &str = "</sitemapindex>\n";

pub(super) fn validate_url(url: &str) -> Result<(), SitemapError> {
    if url.is_empty() {
        return Err(SitemapError::EmptyLoc);
    }
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return Err(SitemapError::InvalidUrl(url.to_owned()));
    };
    if rest.is_empty() || rest.starts_with('/') || has_control_or_whitespace(url) {
        return Err(SitemapError::InvalidUrl(url.to_owned()));
    }
    Ok(())
}

pub(super) fn has_control_or_whitespace(text: &str) -> bool {
    text.bytes().any(|b| b <= 0x20 || b == 0x7f)
}

pub(super) fn format_url_entry(url: &SitemapUrl) -> String {
    if url.lastmod.is_none()
        && url.changefreq.is_none()
        && url.priority.is_none()
        && url.alternates.is_empty()
    {
        return format!("  <url><loc>{}</loc></url>\n", escape_xml(&url.loc));
    }
    let mut out = String::from("  <url>\n");
    let _ = writeln!(out, "    <loc>{}</loc>", escape_xml(&url.loc));
    if let Some(lastmod) = &url.lastmod {
        let _ = writeln!(out, "    <lastmod>{}</lastmod>", escape_xml(lastmod));
    }
    if let Some(freq) = url.changefreq {
        let _ = writeln!(out, "    <changefreq>{}</changefreq>", freq.as_str());
    }
    if let Some(priority) = url.priority {
        let _ = writeln!(out, "    <priority>{priority:.1}</priority>");
    }
    for alt in &url.alternates {
        let _ = writeln!(
            out,
            "    <xhtml:link rel=\"alternate\" hreflang=\"{}\" href=\"{}\"/>",
            escape_xml(&alt.hreflang),
            escape_xml(&alt.href)
        );
    }
    out.push_str("  </url>\n");
    out
}

pub(super) fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
