use kxed_utils::head::PageHead;
use kxed_livecell::HeadTag;

/// 将跨框架共享的 [`PageHead`] 无损转换为 Livecell [`HeadTag`] 列表（`<title>` 由 `PageChrome::title` 控制，不含在此列表中）。
pub fn page_head_tags(head: &PageHead) -> Vec<HeadTag> {
    head.to_head_tags()
}

#[cfg(test)]
mod tests {
    use super::page_head_tags;
    use kxed_web_site::{OpenGraph, PageHead, TwitterCard};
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
