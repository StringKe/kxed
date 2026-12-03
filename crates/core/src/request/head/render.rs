use super::{escape_json_ld_raw, HeadPreload, OpenGraph, PageHead, TwitterCard};
use std::fmt::Write as _;

pub(super) fn render_head_html(head: &PageHead) -> String {
    let mut out = String::new();
    if let Some(title) = &head.title {
        let _ = write!(out, "<title>{}</title>", escape_html_text(title));
    }
    if let Some(desc) = &head.description {
        write_meta_name(&mut out, "description", desc);
    }
    if let Some(robots) = &head.robots {
        write_meta_name(&mut out, "robots", robots);
    }
    if let Some(canonical) = &head.canonical {
        let _ = write!(
            out,
            "<link rel=\"canonical\" href=\"{}\">",
            escape_html_attr(canonical)
        );
    }
    for alt in &head.alternates {
        let _ = write!(
            out,
            "<link rel=\"alternate\" hreflang=\"{}\" href=\"{}\">",
            escape_html_attr(&alt.hreflang),
            escape_html_attr(&alt.href)
        );
    }
    if let Some(md) = &head.markdown_alternate {
        let _ = write!(
            out,
            "<link rel=\"alternate\" type=\"text/markdown\" href=\"{}\">",
            escape_html_attr(md)
        );
    }
    for preload in &head.preloads {
        write_preload(&mut out, preload);
    }
    write_og(&mut out, &head.og);
    write_twitter(&mut out, &head.twitter);
    for (name, content) in &head.extra_meta {
        write_meta_name(&mut out, name, content);
    }
    for payload in &head.json_ld {
        let safe = escape_json_ld_raw(payload);
        let _ = write!(out, "<script type=\"application/ld+json\">{safe}</script>");
    }
    out
}

fn write_preload(out: &mut String, preload: &HeadPreload) {
    let _ = write!(
        out,
        "<link rel=\"preload\" href=\"{}\" as=\"{}\"",
        escape_html_attr(&preload.href),
        escape_html_attr(&preload.r#as)
    );
    if let Some(mime) = &preload.mime_type {
        let _ = write!(out, " type=\"{}\"", escape_html_attr(mime));
    }
    if let Some(crossorigin) = &preload.crossorigin {
        let _ = write!(out, " crossorigin=\"{}\"", escape_html_attr(crossorigin));
    }
    out.push('>');
}

fn write_og(out: &mut String, og: &OpenGraph) {
    let str_fields = [
        ("og:title", &og.title),
        ("og:description", &og.description),
        ("og:type", &og.kind),
        ("og:url", &og.url),
        ("og:image", &og.image),
        ("og:image:alt", &og.image_alt),
        ("og:site_name", &og.site_name),
        ("og:locale", &og.locale),
        ("article:published_time", &og.published_time),
        ("article:modified_time", &og.modified_time),
    ];
    for (prop, value) in str_fields {
        if let Some(v) = value {
            write_meta_property(out, prop, v);
        }
    }
    if let Some(w) = og.image_width {
        write_meta_property(out, "og:image:width", &w.to_string());
    }
    if let Some(h) = og.image_height {
        write_meta_property(out, "og:image:height", &h.to_string());
    }
}

fn write_twitter(out: &mut String, tw: &TwitterCard) {
    let fields = [
        ("twitter:card", &tw.card),
        ("twitter:title", &tw.title),
        ("twitter:description", &tw.description),
        ("twitter:image", &tw.image),
        ("twitter:site", &tw.site),
    ];
    for (name, value) in fields {
        if let Some(v) = value {
            write_meta_name(out, name, v);
        }
    }
}

fn write_meta_name(out: &mut String, name: &str, content: &str) {
    let _ = write!(
        out,
        "<meta name=\"{}\" content=\"{}\">",
        escape_html_attr(name),
        escape_html_attr(content)
    );
}

fn write_meta_property(out: &mut String, property: &str, content: &str) {
    let _ = write!(
        out,
        "<meta property=\"{}\" content=\"{}\">",
        escape_html_attr(property),
        escape_html_attr(content)
    );
}

fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_html_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
