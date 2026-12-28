use super::*;
use std::borrow::Cow;

mod bench;
mod delivery;

#[test]
fn file_macro_bundles_content_and_preserves_logical_path() {
    let style = crate::style!(file: "assets/livecell.css");
    assert!(
        matches!(style.source, AssetSource::File { logical_path: "assets/livecell.css", content } if content == include_str!("../../../assets/livecell.css"))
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
    }
    for size in ["xs", "sm", "md", "lg", "xl"] {
        names.push(format!("--kxed-radius-{size}"));
        names.push(format!("--kxed-spacing-{size}"));
    }
    for size in [
        "xs", "sm", "md", "lg", "xl", "h1", "h2", "h3", "h4", "h5", "h6",
    ] {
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
    let plugin = crate::script!(remote: "https://example.test/plugin.js").before_alpine();
    let alpine = crate::script!(remote: "https://example.test/alpine.js").alpine_core();
    let app = crate::script!(remote: "https://example.test/app.js");
    let document = crate::Document {
        html_attributes: Default::default(),
        title: "assets".to_string(),
        head: render::render_assets(
            &render::HeadUrls::for_endpoint("/_livecell"),
            &[],
            &[app, plugin, alpine, app],
        ),
        body_attributes: Default::default(),
        body: vec![
            crate::Slot::new("main", "main", "")
                .attribute("data-livecell-page", "p")
                .attribute("data-livecell-connection", "c")
                .attribute("data-livecell-csrf", "x")
                .attribute("data-livecell-revision", "0")
                .attribute("data-livecell-endpoint", "/_livecell"),
        ],
        hooks: Default::default(),
    };
    let html = document.to_html().unwrap();
    let plugin_at = html.find("plugin.js").unwrap();
    let alpine_at = html.find("alpine.js").unwrap();
    let app_at = html.find("app.js").unwrap();
    assert!(plugin_at < alpine_at && alpine_at < app_at);
    assert_eq!(
        html.matches("src=\"https://example.test/app.js\"").count(),
        1
    );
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
            crate::style!(remote: "https://example.test/theme.css"),
        ])
        .scripts([crate::script!(remote: "https://example.test/plugin.js")
            .with_defer(false)
            .with_module(true)]);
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
    assert_eq!(descriptors[2]["kind"], "script");
    assert_eq!(descriptors[2]["source"]["kind"], "remote");
    assert_eq!(descriptors[2]["defer"], false);
    assert_eq!(descriptors[2]["module"], true);
    assert_eq!(descriptors[2]["order"], "application");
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
            serde_json::json!({"kind": "remote", "url": "https://example.test/x.css"}),
            AssetDescriptorSource::Remote {
                url: Cow::Owned("https://example.test/x.css".to_string()),
            },
        ),
    ] {
        let decoded: AssetDescriptorSource = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, expected);
    }
    let inline = serde_json::json!({"kind": "inline", "content": "body{}"});
    assert!(serde_json::from_value::<AssetDescriptorSource>(inline).is_err());
}

/// 只在一个从不调用的函数里出现的 file 资产也必须可解析：登记发生在链接期，不依赖渲染。
#[test]
fn compiled_table_resolves_file_macros_by_hash_and_public_path_only() {
    #[allow(dead_code)]
    fn never_rendered() -> Style {
        crate::style!(file: "tests/fixtures/plugin.css")
    }
    let content = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plugin.css"
    ));
    let hash = format!("{:016x}", content_hash(content));
    assert_eq!(
        resolve_compiled(&format!("{hash}/tests/fixtures/plugin.css")),
        Some(content)
    );
    let theme = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/theme.js"));
    assert_eq!(
        resolve_compiled(&format!("{:016x}/theme.js", content_hash(theme))),
        Some(theme)
    );
    assert_eq!(resolve_compiled("tests/fixtures/plugin.css"), None);
    assert_eq!(
        resolve_compiled(&format!("{:016x}/tests/fixtures/plugin.css", 1)),
        None
    );
    assert_eq!(resolve_compiled(&format!("{hash}/plugin.css")), None);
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
