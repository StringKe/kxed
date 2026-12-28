use super::JsIsland;
use crate::RenderSsrExt;
use crate::sdui::{ClosureCtx, SchemaComponentExt, ViewAsset, Widgets, script, style};
use serde::Serialize;

fn has_asset(assets: &crate::sdui::kxed_view::Assets, suffix: &str) -> bool {
    assets.items().iter().any(|asset| match asset {
        ViewAsset::StyleSheet { href, .. } => href.ends_with(suffix),
        ViewAsset::Script { src, .. } => src.ends_with(suffix),
        _ => false,
    })
}

#[derive(Serialize)]
struct ChartPayload {
    title: String,
    series: Vec<i32>,
}

#[test]
fn island_renders_stable_keys_metadata_payload_and_morph_ignore_slot() {
    let payload = ChartPayload {
        title: "Daily Active".to_string(),
        series: vec![12, 24, 36],
    };
    let island = JsIsland::make("sales-echart", "echarts")
        .payload(&payload)
        .height("320px")
        .min_height("16rem")
        .on_event("point_click")
        .on_event("brush_select")
        .on_event("point_click");

    let (markup, assets) = island.render_with_assets();
    let markup = crate::sdui::widgets::tests::strip_kx_anchors(&markup);

    assert_eq!(island.id(), "sales-echart");
    assert_eq!(island.kind(), "echarts");
    assert_eq!(island.events(), &["point_click", "brush_select"]);
    assert_eq!(island.payload_hash().len(), 16);
    assert!(markup.contains("data-livecell-key=\"island:sales-echart\""));
    assert!(markup.contains("data-livecell-island-id=\"sales-echart\""));
    assert!(markup.contains("data-livecell-island-kind=\"echarts\""));
    assert!(markup.contains(&format!(
        "data-livecell-island-hash=\"{}\"",
        island.payload_hash()
    )));
    assert!(markup.contains(
        "data-livecell-island-events=\"[&quot;point_click&quot;,&quot;brush_select&quot;]\""
    ));
    assert!(
        markup.contains("data-livecell-island-error=\"This content could not be loaded.\""),
        "{markup}"
    );
    assert!(markup.contains("style=\"--kxed-island-height:320px;--kxed-island-min-height:16rem\""));
    assert!(markup.contains("<script data-livecell-island-payload=\"\" type=\"application/json\">{\"title\":\"Daily Active\",\"series\":[12,24,36]}</script>"));
    assert!(markup.contains("<div class=\"kxed-island-mount\" data-livecell-ignore=\"\" data-livecell-key=\"island-mount:sales-echart\"></div>"));
    assert!(has_asset(&assets, "island.css"));
}

#[test]
fn island_escapes_script_closing_tags_and_xss_sequences_in_payload() {
    let hostile = serde_json::json!({
        "html": "</script><img src=x onerror=alert(1)>",
        "comment": "<!-- --> & \u{2028}\u{2029}"
    });
    let markup = crate::sdui::widgets::tests::strip_kx_anchors(
        &JsIsland::make("xss-guard", "echarts")
            .try_payload(&hostile)
            .expect("serializable JSON payload")
            .render_to_string(),
    );

    assert!(!markup.contains("</script><img"));
    assert!(!markup.contains("<!--"));
    assert!(markup.contains("\\u003c/script\\u003e\\u003cimg"));
    assert!(markup.contains("\\u0026"));
    assert!(markup.contains("\\u2028\\u2029"));

    let start = markup
        .find("type=\"application/json\">")
        .expect("json script tag")
        + "type=\"application/json\">".len();
    let end = markup[start..].find("</script>").expect("closing tag") + start;
    let decoded: serde_json::Value = serde_json::from_str(&markup[start..end]).expect("valid JSON");
    assert_eq!(decoded, hostile);
}

#[test]
fn island_hash_changes_when_payload_or_kind_changes_and_stays_stable_otherwise() {
    let first = JsIsland::make("map", "echarts").payload(&serde_json::json!({"v": 1}));
    let same = JsIsland::make("map", "echarts").payload(&serde_json::json!({"v": 1}));
    let updated = JsIsland::make("map", "echarts").payload(&serde_json::json!({"v": 2}));
    let other_kind = JsIsland::make("map", "heatmap-overlay").payload(&serde_json::json!({"v": 1}));

    assert_eq!(first.payload_hash(), same.payload_hash());
    assert_ne!(first.payload_hash(), updated.payload_hash());
    assert_ne!(first.payload_hash(), other_kind.payload_hash());
}

#[test]
fn island_rejects_unsafe_css_lengths_and_deduplicates_attached_assets() {
    let remote_js = script!(remote: "https://cdn.example.test/echarts.min.js");
    let remote_css = style!(remote: "https://cdn.example.test/echarts.css");
    let first = JsIsland::make("a", "echarts")
        .height("320px;position:fixed")
        .min_height("calc(100vh)")
        .script(remote_js)
        .style(remote_css);
    let second = JsIsland::make("b", "echarts")
        .height("400px")
        .script(remote_js)
        .style(remote_css);

    let (markup, assets) = Widgets::make()
        .widget(first)
        .widget(second)
        .render_schema_with_assets(&ClosureCtx::empty());

    assert!(!markup.contains("position:fixed"));
    assert!(!markup.contains("calc("));
    assert!(markup.contains("style=\"--kxed-island-height:400px\""));
    let script_count = assets
        .items()
        .iter()
        .filter(|item| {
            matches!(
                item,
                ViewAsset::Script { src, .. } if src == "https://cdn.example.test/echarts.min.js"
            )
        })
        .count();
    let style_count = assets
        .items()
        .iter()
        .filter(|item| {
            matches!(
                item,
                ViewAsset::StyleSheet { href, .. } if href == "https://cdn.example.test/echarts.css"
            )
        })
        .count();
    assert_eq!(script_count, 1);
    assert_eq!(style_count, 1);
}

#[test]
fn island_works_as_a_widget_card_with_visibility_and_events_batch() {
    let markup = crate::sdui::widgets::tests::strip_kx_anchors(
        &Widgets::make()
            .widget(
                JsIsland::make("visible-chart", "echarts")
                    .heading("Traffic")
                    .on_events(["hover", "click"]),
            )
            .widget(
                JsIsland::make("hidden-chart", "echarts")
                    .heading("Hidden")
                    .hidden(),
            )
            .render_to_string(),
    );

    assert!(markup.contains("<h2 class=\"kxed-widget-heading\">Traffic</h2>"));
    assert!(markup.contains("data-livecell-island-id=\"visible-chart\""));
    assert!(
        markup.contains("data-livecell-island-events=\"[&quot;hover&quot;,&quot;click&quot;]\"")
    );
    assert!(!markup.contains("hidden-chart"));
}
