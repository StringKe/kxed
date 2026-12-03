use super::{SitemapError, SitemapUrl};
use std::fmt::Write as _;

pub(super) const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const URLSET_BASIC: &str = "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n";
const URLSET_XHTML: &str = "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n";
const URLSET_IMAGE: &str = "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:image=\"http://www.google.com/schemas/sitemap-image/1.1\">\n";
const URLSET_XHTML_IMAGE: &str = "<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\" xmlns:image=\"http://www.google.com/schemas/sitemap-image/1.1\">\n";
pub(super) const FOOTER_URLSET: &str = "</urlset>\n";
pub(super) const INDEX_OPEN: &str =
    "<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n";
pub(super) const FOOTER_INDEX: &str = "</sitemapindex>\n";

pub(super) fn urlset_open(has_xhtml: bool, has_image: bool) -> &'static str {
    match (has_xhtml, has_image) {
        (false, false) => URLSET_BASIC,
        (true, false) => URLSET_XHTML,
        (false, true) => URLSET_IMAGE,
        (true, true) => URLSET_XHTML_IMAGE,
    }
}

pub(super) fn format_stylesheet_pi(href: &str) -> Result<String, SitemapError> {
    if href.is_empty() || has_control_or_whitespace(href) || href.contains("?>") {
        return Err(SitemapError::InvalidUrl(href.to_owned()));
    }
    Ok(format!(
        "<?xml-stylesheet type=\"text/xsl\" href=\"{}\"?>\n",
        escape_xml(href)
    ))
}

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

pub(super) fn validate_hreflang(hreflang: &str) -> Result<(), SitemapError> {
    if hreflang.trim().is_empty() || has_control_or_whitespace(hreflang) {
        return Err(SitemapError::InvalidUrl(hreflang.to_owned()));
    }
    Ok(())
}

pub(super) fn has_control_or_whitespace(text: &str) -> bool {
    text.bytes().any(|b| b <= 0x20 || b == 0x7f)
}

pub(super) fn has_xml_control(text: &str) -> bool {
    text.bytes()
        .any(|b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r')) || b == 0x7f)
}

pub(super) fn validate_xml_text(text: &str) -> Result<(), SitemapError> {
    if has_xml_control(text) {
        return Err(SitemapError::InvalidUrl(text.to_owned()));
    }
    Ok(())
}

pub(super) fn format_url_entry(url: &SitemapUrl) -> String {
    if url.lastmod.is_none()
        && url.changefreq.is_none()
        && url.priority.is_none()
        && url.alternates.is_empty()
        && url.images.is_empty()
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
    for image in &url.images {
        out.push_str("    <image:image>\n");
        let _ = writeln!(
            out,
            "      <image:loc>{}</image:loc>",
            escape_xml(&image.loc)
        );
        if let Some(title) = &image.title {
            let _ = writeln!(
                out,
                "      <image:title>{}</image:title>",
                escape_xml(title)
            );
        }
        if let Some(caption) = &image.caption {
            let _ = writeln!(
                out,
                "      <image:caption>{}</image:caption>",
                escape_xml(caption)
            );
        }
        if let Some(geo) = &image.geo_location {
            let _ = writeln!(
                out,
                "      <image:geo_location>{}</image:geo_location>",
                escape_xml(geo)
            );
        }
        if let Some(license) = &image.license {
            let _ = writeln!(
                out,
                "      <image:license>{}</image:license>",
                escape_xml(license)
            );
        }
        out.push_str("    </image:image>\n");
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
