use super::*;
use std::borrow::Cow;

#[test]
fn file_macro_bundles_content_and_preserves_logical_path() {
    let style = crate::style!(file: "assets/livecell.css");
    assert!(
        matches!(style.source, AssetSource::File { logical_path: "assets/livecell.css", content } if content.contains(".kxed-input"))
    );
}

#[test]
fn default_assets_publish_the_theme_token_contract() {
    let assets = Assets::livecell();
    let tokens = assets
        .file("tokens.css")
        .expect("tokens.css is a default style");
    let descriptors = serde_json::to_value(assets.descriptors()).unwrap();
    let first_url = descriptors[0]["source"]["url"].as_str().unwrap_or_default();
    assert!(first_url.ends_with("/tokens.css"), "{first_url}");
    assert!(crate::STYLE_CSS.contains(tokens));

    let mut names = Vec::new();
    for color in [
        "blue", "gray", "dark", "red", "green", "yellow", "orange", "cyan", "teal", "violet",
        "grape", "pink", "indigo", "lime",
    ] {
        names.extend((0..10).map(|shade| format!("--kxed-{color}-{shade}")));
    }
    for role in ["primary", "danger", "success", "warning", "info"] {
        for suffix in [
            "",
            "-fg",
            "-hover",
            "-light",
            "-light-hover",
            "-light-color",
        ] {
            names.push(format!("--kxed-{role}{suffix}"));
        }
    }
    for size in ["xs", "sm", "md", "lg", "xl"] {
        names.push(format!("--kxed-shadow-{size}"));
        names.push(format!("--kxed-radius-{size}"));
    }
    for size in ["xs", "sm", "md", "lg", "xl", "h2", "h1"] {
        names.push(format!("--kxed-font-size-{size}"));
        names.push(format!("--kxed-line-height-{size}"));
    }
    names.extend((1..=8).map(|step| format!("--kxed-space-{step}")));
    for name in [
        "body",
        "surface",
        "subtle",
        "text",
        "muted",
        "border",
        "default-hover",
        "ring",
        "shadow",
        "radius",
        "font",
        "font-mono",
        "duration-fast",
        "duration-mid",
        "duration-slow",
        "ease-out",
        "ease-in",
        "ease-in-out",
    ] {
        names.push(format!("--kxed-{name}"));
    }
    for name in &names {
        assert!(tokens.contains(&format!("{name}:")), "missing {name}");
    }
    assert!(tokens.contains("@media (prefers-reduced-motion: reduce)"));
}

#[test]
fn assets_are_deduplicated_and_scripts_follow_alpine_order() {
    let plugin = crate::script!(inline: "plugin").before_alpine();
    let alpine = crate::script!(remote: "https://example.test/alpine.js").alpine_core();
    let app = crate::script!(inline: "app");
    let document = crate::Document {
        html: crate::HtmlHtml::new(),
        title: "assets".to_string(),
        head: render::render_assets(
            &render::HeadUrls::for_endpoint("/_livecell"),
            &[],
            &[app, plugin, alpine, app],
        ),
        body_attributes: Default::default(),
        body: vec![crate::Slot::new("main", "main", crate::Html::default())
            .attribute("data-livecell-page", "p")
            .attribute("data-livecell-connection", "c")
            .attribute("data-livecell-csrf", "x")
            .attribute("data-livecell-revision", "0")
            .attribute("data-livecell-endpoint", "/_livecell")],
    };
    let html = document.to_html().unwrap();
    let plugin_at = html.find("plugin").unwrap();
    let alpine_at = html.find("alpine.js").unwrap();
    let app_at = html.find("app").unwrap();
    assert!(plugin_at < alpine_at && alpine_at < app_at);
    assert_eq!(html.matches(">app</script>").count(), 1);
    assert_eq!(html.matches("data-kxed-asset=\"").count(), 3);
    assert!(html.contains("data-kxed-asset-order=\"before_alpine\""));
}

#[test]
fn same_logical_path_with_different_content_has_distinct_urls() {
    let first = Style {
        source: AssetSource::File {
            logical_path: "assets/plugin.css",
            content: "first",
        },
    };
    let second = Style {
        source: AssetSource::File {
            logical_path: "assets/plugin.css",
            content: "second",
        },
    };
    let assets = Assets::default().styles([first, first, second]);
    let tags = assets.head_tags("/_livecell");
    assert_eq!(tags.len(), 2);
    assert_eq!(
        assets.file(&format!("{:016x}/plugin.css", content_hash("first"))),
        Some("first")
    );
    assert_eq!(
        assets.file(&format!("{:016x}/plugin.css", content_hash("second"))),
        Some("second")
    );
}

#[test]
fn descriptors_keep_source_kind_hash_and_script_contract() {
    let assets = Assets::default()
        .styles([
            crate::style!(file: "tests/fixtures/plugin.css"),
            crate::style!(inline: ".inline{}"),
            crate::style!(remote: "https://example.test/theme.css"),
        ])
        .scripts([crate::script!(inline: "window.plugin = true")
            .defer(false)
            .module(true)]);
    let descriptors = serde_json::to_value(assets.descriptors()).unwrap();
    let file_hash = format!(
        "{:016x}",
        content_hash(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/plugin.css"
        )))
    );

    assert_eq!(descriptors[0]["kind"], "style");
    assert_eq!(descriptors[0]["source"]["kind"], "file");
    assert_eq!(
        descriptors[0]["source"]["url"],
        format!("assets/{file_hash}/tests/fixtures/plugin.css")
    );
    assert_eq!(
        descriptors[1]["source"]["url"],
        "https://example.test/theme.css"
    );
    assert_eq!(descriptors[2]["source"]["content"], ".inline{}");
    assert_eq!(descriptors[3]["kind"], "script");
    assert_eq!(descriptors[3]["defer"], false);
    assert_eq!(descriptors[3]["module"], true);
    assert_eq!(descriptors[3]["order"], "application");
}

#[test]
fn descriptor_sources_round_trip_through_json_with_owned_cow() {
    for (wire, expected) in [
        (
            serde_json::json!({"kind": "file", "url": "assets/abc/x.css"}),
            AssetDescriptorSource::File {
                url: "assets/abc/x.css".to_string(),
            },
        ),
        (
            serde_json::json!({"kind": "inline", "content": "body{}"}),
            AssetDescriptorSource::Inline {
                content: Cow::Owned("body{}".to_string()),
            },
        ),
        (
            serde_json::json!({"kind": "remote", "url": "https://example.test/x.css"}),
            AssetDescriptorSource::Remote {
                url: Cow::Owned("https://example.test/x.css".to_string()),
            },
        ),
    ] {
        let decoded: AssetDescriptorSource = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, expected);
    }
}

#[test]
fn borrowed_cow_content_serializes_like_plain_strings() {
    let source = AssetDescriptorSource::Inline {
        content: Cow::Borrowed(".x{}"),
    };
    assert_eq!(
        serde_json::to_value(&source).unwrap(),
        serde_json::json!({"kind": "inline", "content": ".x{}"})
    );
    assert_eq!(
        AssetDescriptorSource::Inline {
            content: ".x{}".into()
        },
        source
    );
}

#[test]
fn downgrade_rewrites_only_unprewarmed_file_sources() {
    let mut assets = Assets::default()
        .styles([
            crate::style!(file: "tests/fixtures/plugin.css"),
            crate::style!(inline: ".inline{}"),
        ])
        .scripts([crate::script!(file: "assets/livecell.css")]);
    let livecell = crate::script!(file: "assets/livecell.css").source;
    let fixture = crate::style!(file: "tests/fixtures/plugin.css").source;
    let AssetSource::File {
        content: fixture_content,
        ..
    } = fixture
    else {
        unreachable!("style macro builds file sources");
    };
    let prewarmed: HashSet<String> = [livecell.key()].into();
    assets.downgrade_unprewarmed(&prewarmed);
    let keys: Vec<String> = assets.source_keys().into_iter().collect();
    assert!(keys.iter().any(|key| key.starts_with("inline:")));
    assert!(keys.contains(&livecell.key()));
    assert!(matches!(
        &assets.styles[0].source,
        AssetSource::Inline(inlined) if *inlined == fixture_content
    ));
}

/// asset URL 与 chunk 标识都编码这个摘要，换实现不得改动任何一位取值。
#[test]
fn content_hash_stays_on_the_published_fnv_1a_64_digests() {
    for (content, expected) in [
        ("", 0xcbf2_9ce4_8422_2325_u64),
        ("a", 0xaf63_dc4c_8601_ec8c),
        ("kxed", 0x7187_edd7_6afd_2237),
        ("héllo", 0xa35f_f71f_9602_40e0),
        (".inline{}", 0x9880_356a_b3c7_ae74),
    ] {
        assert_eq!(content_hash(content), expected, "{content:?}");
    }
}
