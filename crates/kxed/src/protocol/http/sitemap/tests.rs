use super::{
    ChangeFreq, SitemapError, SitemapIndexWriter, SitemapUrl, SitemapWriter, MAX_SITEMAP_BYTES,
};

#[test]
fn escapes_xml_entities_and_validates_urls_and_priority() {
    let mut writer = SitemapWriter::new();
    assert_eq!(writer.push_loc(""), Err(SitemapError::EmptyLoc));
    assert!(matches!(
        writer.push_loc("/relative"),
        Err(SitemapError::InvalidUrl(_))
    ));
    assert_eq!(
        writer.push(&SitemapUrl::new("https://example.test/a").priority(1.5)),
        Err(SitemapError::InvalidPriority)
    );
    assert_eq!(
        writer.push(&SitemapUrl::new("https://example.test/a").priority(f32::NAN)),
        Err(SitemapError::InvalidPriority)
    );
    assert!(matches!(
        writer.push(
            &SitemapUrl::new("https://example.test/a").alternate("", "https://example.test/a")
        ),
        Err(SitemapError::InvalidUrl(_))
    ));
    writer
        .push(
            &SitemapUrl::new("https://example.test/a?x=1&y=2'\"<>")
                .lastmod("2026-11-30")
                .changefreq(ChangeFreq::Daily)
                .priority(0.8),
        )
        .expect("valid entry");
    let xml = writer.finish_single().expect("single chunk");
    assert!(!xml.contains("xmlns:xhtml"), "{xml}");
    assert!(
        xml.contains("<loc>https://example.test/a?x=1&amp;y=2&apos;&quot;&lt;&gt;</loc>"),
        "{xml}"
    );
    assert!(xml.contains("<lastmod>2026-11-30</lastmod>"), "{xml}");
    assert!(xml.contains("<changefreq>daily</changefreq>"), "{xml}");
    assert!(xml.contains("<priority>0.8</priority>"), "{xml}");
}

#[test]
fn emits_xhtml_namespace_and_alternates_when_multilingual_links_present() {
    let mut writer = SitemapWriter::new();
    writer
        .push(
            &SitemapUrl::new("https://example.test/en/news")
                .alternate("en", "https://example.test/en/news")
                .alternate("zh-CN", "https://example.test/zh/news"),
        )
        .expect("push multilingual");
    let xml = writer.finish_single().expect("single chunk");
    assert!(
        xml.contains("xmlns:xhtml=\"http://www.w3.org/1999/xhtml\""),
        "{xml}"
    );
    assert!(
        xml.contains(
            r#"<xhtml:link rel="alternate" hreflang="en" href="https://example.test/en/news"/>"#
        ),
        "{xml}"
    );
    assert!(
        xml.contains(
            r#"<xhtml:link rel="alternate" hreflang="zh-CN" href="https://example.test/zh/news"/>"#
        ),
        "{xml}"
    );
}

#[test]
fn splits_chunks_by_url_or_byte_limit_and_renders_sitemap_index() {
    let mut by_count = SitemapWriter::with_limits(2, MAX_SITEMAP_BYTES);
    for i in 1..=5 {
        by_count
            .push_loc(format!("https://example.test/p/{i}"))
            .expect("push");
    }
    assert_eq!((by_count.url_count(), by_count.chunk_count()), (5, 3));
    let chunks = by_count.finish();
    assert_eq!(chunks.len(), 3);
    assert!(
        chunks[0].contains("/p/1") && chunks[0].contains("/p/2") && !chunks[0].contains("/p/3")
    );
    assert!(chunks[2].contains("/p/5"));

    let index = SitemapIndexWriter::from_chunks(
        chunks.len(),
        |i| format!("https://example.test/sitemap-{}.xml", i + 1),
        Some("2026-11-30"),
    )
    .expect("index");
    assert!(
        index.contains("<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">"),
        "{index}"
    );
    assert!(
        index.contains(
            "<sitemap><loc>https://example.test/sitemap-1.xml</loc><lastmod>2026-11-30</lastmod></sitemap>"
        ),
        "{index}"
    );
    assert!(index.contains("sitemap-3.xml"), "{index}");

    let byte_limit = 220;
    let mut by_bytes = SitemapWriter::with_limits(100, byte_limit);
    for i in 1..=4 {
        by_bytes
            .push_loc(format!("https://example.test/item/{i}"))
            .expect("push");
    }
    let sized = by_bytes.finish();
    assert!(sized.len() >= 2);
    assert!(sized.iter().all(|chunk| chunk.len() <= byte_limit));

    let mut tiny = SitemapWriter::with_limits(10, 64);
    assert_eq!(
        tiny.push_loc("https://example.test/a"),
        Err(SitemapError::ChunkLimitExceeded)
    );
}

#[test]
fn empty_writer_emits_a_single_valid_empty_urlset() {
    let xml = SitemapWriter::new().finish_single().expect("empty urlset");
    assert!(xml.contains("<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">"));
    assert!(xml.ends_with("</urlset>\n"));
}
