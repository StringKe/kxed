use super::{
    escape_json_ld_raw, write_json_ld_escaped, HeadPreload, HeadTag, OpenGraph, PageHead,
    TwitterCard,
};
use kxed_view_core::HtmlBuffer;
use std::collections::BTreeMap;

pub(super) fn write_head_html(head: &PageHead, buf: &mut HtmlBuffer) {
    if let Some(title) = &head.title {
        buf.push_static("<title>");
        buf.push_escaped(title);
        buf.push_static("</title>");
    }
    if let Some(desc) = &head.description {
        write_meta_name(buf, "description", desc);
    }
    if let Some(robots) = &head.robots {
        write_meta_name(buf, "robots", robots);
    }
    if let Some(canonical) = &head.canonical {
        buf.push_static("<link rel=\"canonical\" href=\"");
        buf.push_attr_escaped(canonical);
        buf.push_static("\">");
    }
    for alt in &head.alternates {
        buf.push_static("<link rel=\"alternate\" hreflang=\"");
        buf.push_attr_escaped(&alt.hreflang);
        buf.push_static("\" href=\"");
        buf.push_attr_escaped(&alt.href);
        buf.push_static("\">");
    }
    if let Some(md) = &head.markdown_alternate {
        buf.push_static("<link rel=\"alternate\" type=\"text/markdown\" href=\"");
        buf.push_attr_escaped(md);
        buf.push_static("\">");
    }
    for preload in &head.preloads {
        write_preload(buf, preload);
    }
    write_og(buf, &head.og);
    write_twitter(buf, &head.twitter);
    for (name, content) in &head.extra_meta {
        write_meta_name(buf, name, content);
    }
    for payload in &head.json_ld {
        buf.push_static("<script type=\"application/ld+json\">");
        write_json_ld_escaped(buf, payload);
        buf.push_static("</script>");
    }
}

pub(super) fn to_head_tags(head: &PageHead) -> Vec<HeadTag> {
    let mut tags = Vec::new();
    if let Some(description) = &head.description {
        tags.push(HeadTag::meta_name("description", description));
    }
    if let Some(robots) = &head.robots {
        tags.push(HeadTag::meta_name("robots", robots));
    }
    if let Some(canonical) = &head.canonical {
        tags.push(HeadTag::canonical(canonical));
    }
    for alternate in &head.alternates {
        tags.push(HeadTag::alternate_hreflang(
            &alternate.hreflang,
            &alternate.href,
        ));
    }
    if let Some(md) = &head.markdown_alternate {
        tags.push(HeadTag::Link(BTreeMap::from([
            ("href".to_owned(), md.clone()),
            ("rel".to_owned(), "alternate".to_owned()),
            ("type".to_owned(), "text/markdown".to_owned()),
        ])));
    }
    for preload in &head.preloads {
        let mut attrs = BTreeMap::from([
            ("as".to_owned(), preload.r#as.clone()),
            ("href".to_owned(), preload.href.clone()),
            ("rel".to_owned(), "preload".to_owned()),
        ]);
        if let Some(mime) = &preload.mime_type {
            attrs.insert("type".to_owned(), mime.clone());
        }
        if let Some(crossorigin) = &preload.crossorigin {
            attrs.insert("crossorigin".to_owned(), crossorigin.clone());
        }
        tags.push(HeadTag::Link(attrs));
    }
    push_open_graph(&mut tags, &head.og);
    push_twitter_card(&mut tags, &head.twitter);
    for (name, content) in &head.extra_meta {
        tags.push(HeadTag::meta_name(name, content));
    }
    for payload in &head.json_ld {
        tags.push(HeadTag::json_ld_raw(escape_json_ld_raw(payload)));
    }
    tags
}

fn push_open_graph(tags: &mut Vec<HeadTag>, og: &OpenGraph) {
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
            tags.push(HeadTag::meta_property(prop, v));
        }
    }
    if let Some(w) = og.image_width {
        tags.push(HeadTag::meta_property("og:image:width", w.to_string()));
    }
    if let Some(h) = og.image_height {
        tags.push(HeadTag::meta_property("og:image:height", h.to_string()));
    }
}

fn push_twitter_card(tags: &mut Vec<HeadTag>, twitter: &TwitterCard) {
    let fields = [
        ("twitter:card", &twitter.card),
        ("twitter:title", &twitter.title),
        ("twitter:description", &twitter.description),
        ("twitter:image", &twitter.image),
        ("twitter:site", &twitter.site),
    ];
    for (name, value) in fields {
        if let Some(v) = value {
            tags.push(HeadTag::meta_name(name, v));
        }
    }
}

fn write_preload(buf: &mut HtmlBuffer, preload: &HeadPreload) {
    buf.push_static("<link rel=\"preload\" href=\"");
    buf.push_attr_escaped(&preload.href);
    buf.push_static("\" as=\"");
    buf.push_attr_escaped(&preload.r#as);
    buf.push_static("\"");
    if let Some(mime) = &preload.mime_type {
        buf.push_static(" type=\"");
        buf.push_attr_escaped(mime);
        buf.push_static("\"");
    }
    if let Some(crossorigin) = &preload.crossorigin {
        buf.push_static(" crossorigin=\"");
        buf.push_attr_escaped(crossorigin);
        buf.push_static("\"");
    }
    buf.push_static(">");
}

fn write_og(buf: &mut HtmlBuffer, og: &OpenGraph) {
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
            write_meta_property(buf, prop, v);
        }
    }
    if let Some(w) = og.image_width {
        buf.push_static("<meta property=\"og:image:width\" content=\"");
        buf.push_u64(u64::from(w));
        buf.push_static("\">");
    }
    if let Some(h) = og.image_height {
        buf.push_static("<meta property=\"og:image:height\" content=\"");
        buf.push_u64(u64::from(h));
        buf.push_static("\">");
    }
}

fn write_twitter(buf: &mut HtmlBuffer, tw: &TwitterCard) {
    let fields = [
        ("twitter:card", &tw.card),
        ("twitter:title", &tw.title),
        ("twitter:description", &tw.description),
        ("twitter:image", &tw.image),
        ("twitter:site", &tw.site),
    ];
    for (name, value) in fields {
        if let Some(v) = value {
            write_meta_name(buf, name, v);
        }
    }
}

fn write_meta_name(buf: &mut HtmlBuffer, name: &str, content: &str) {
    buf.push_static("<meta name=\"");
    buf.push_attr_escaped(name);
    buf.push_static("\" content=\"");
    buf.push_attr_escaped(content);
    buf.push_static("\">");
}

fn write_meta_property(buf: &mut HtmlBuffer, property: &str, content: &str) {
    buf.push_static("<meta property=\"");
    buf.push_attr_escaped(property);
    buf.push_static("\" content=\"");
    buf.push_attr_escaped(content);
    buf.push_static("\">");
}
