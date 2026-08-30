use super::*;

#[test]
fn file_macro_bundles_content_and_preserves_logical_path() {
    let style = crate::style!(file: "assets/livewire.css");
    assert!(
        matches!(style.source, AssetSource::File { logical_path: "assets/livewire.css", content } if content.contains(".kxed-input"))
    );
}

#[test]
fn assets_are_deduplicated_and_scripts_follow_alpine_order() {
    let plugin = crate::script!(inline: "plugin").before_alpine();
    let alpine = crate::script!(remote: "https://example.test/alpine.js").alpine_core();
    let app = crate::script!(inline: "app");
    let document = crate::Document {
        html: crate::HtmlHtml::new(),
        title: "assets".to_string(),
        head: render::render_assets("/_livewire", &[], &[app, plugin, alpine, app]),
        body: vec![crate::Slot::new("main", "main", crate::Html::default())
            .attribute("data-livewire-page", "p")
            .attribute("data-livewire-connection", "c")
            .attribute("data-livewire-csrf", "x")
            .attribute("data-livewire-revision", "0")
            .attribute("data-livewire-endpoint", "/_livewire")],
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
    let tags = assets.head_tags("/_livewire");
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
