use kxed_core::{escape_json_ld_raw, OpenGraph, PageHead, TwitterCard};
use kxed_livecell::HeadTag;

/// 将跨框架共享的 [`PageHead`] 无损转换为 Livecell [`HeadTag`] 列表（`<title>` 由 `PageChrome::title` 控制，不含在此列表中）。
pub fn page_head_tags(head: &PageHead) -> Vec<HeadTag> {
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
    if let Some(v) = &og.title {
        tags.push(HeadTag::meta_property("og:title", v));
    }
    if let Some(v) = &og.description {
        tags.push(HeadTag::meta_property("og:description", v));
    }
    if let Some(v) = &og.kind {
        tags.push(HeadTag::meta_property("og:type", v));
    }
    if let Some(v) = &og.url {
        tags.push(HeadTag::meta_property("og:url", v));
    }
    if let Some(v) = &og.image {
        tags.push(HeadTag::meta_property("og:image", v));
    }
    if let Some(v) = &og.site_name {
        tags.push(HeadTag::meta_property("og:site_name", v));
    }
    if let Some(v) = &og.locale {
        tags.push(HeadTag::meta_property("og:locale", v));
    }
}

fn push_twitter_card(tags: &mut Vec<HeadTag>, twitter: &TwitterCard) {
    if let Some(v) = &twitter.card {
        tags.push(HeadTag::meta_name("twitter:card", v));
    }
    if let Some(v) = &twitter.title {
        tags.push(HeadTag::meta_name("twitter:title", v));
    }
    if let Some(v) = &twitter.description {
        tags.push(HeadTag::meta_name("twitter:description", v));
    }
    if let Some(v) = &twitter.image {
        tags.push(HeadTag::meta_name("twitter:image", v));
    }
    if let Some(v) = &twitter.site {
        tags.push(HeadTag::meta_name("twitter:site", v));
    }
}

#[cfg(test)]
mod tests {
    use super::page_head_tags;
    use kxed_core::{OpenGraph, PageHead, TwitterCard};
    use serde_json::json;

    #[test]
    fn empty_page_head_converts_to_empty_tag_list() {
        assert!(page_head_tags(&PageHead::new()).is_empty());
    }

    #[test]
    fn page_head_converts_all_seo_fields_into_escaped_head_tags() {
        let head = PageHead::new()
            .title("Ignored by HeadTag")
            .description("Live \"odds\" & scores")
            .robots("index,follow")
            .canonical("https://example.test/en/news")
            .alternate("en", "https://example.test/en/news")
            .alternate("zh-CN", "https://example.test/zh/news")
            .og(OpenGraph {
                title: Some("OG Title".into()),
                description: Some("OG Desc".into()),
                kind: Some("article".into()),
                url: Some("https://example.test/en/news".into()),
                image: Some("https://example.test/cover.png".into()),
                site_name: Some("Example".into()),
                locale: Some("en_US".into()),
                ..OpenGraph::default()
            })
            .twitter(TwitterCard {
                card: Some("summary_large_image".into()),
                title: Some("TW Title".into()),
                description: Some("TW Desc".into()),
                image: Some("https://example.test/tw.png".into()),
                site: Some("@example".into()),
            })
            .meta("theme-color", "#0a0a0a")
            .json_ld(&json!({
                "@context": "https://schema.org",
                "headline": "</script><script>alert(1)</script>"
            }))
            .expect("json_ld");

        let tags = page_head_tags(&head);
        // description + robots + canonical + 2 alternates + 7 og + 5 twitter + 1 extra_meta + 1 json_ld
        assert_eq!(tags.len(), 19);

        let rendered: String = tags
            .iter()
            .map(|tag| tag.to_html().expect("valid tag"))
            .collect();
        assert!(rendered.contains("name=\"description\""));
        assert!(rendered.contains("name=\"robots\""));
        assert!(rendered.contains("rel=\"canonical\""));
        assert!(rendered.contains("hreflang=\"zh-CN\""));
        assert!(rendered.contains("property=\"og:type\""));
        assert!(rendered.contains("property=\"og:locale\""));
        assert!(rendered.contains("name=\"twitter:card\""));
        assert!(rendered.contains("name=\"twitter:site\""));
        assert!(rendered.contains("name=\"theme-color\""));
        assert!(rendered.contains("type=\"application/ld+json\""));
        assert!(!rendered.contains("</script><script>"), "{rendered}");
        assert!(rendered.contains("\\u003c/script\\u003e"), "{rendered}");
    }
}
