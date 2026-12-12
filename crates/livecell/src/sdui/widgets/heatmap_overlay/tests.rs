//! HeatmapOverlay 单元测试：点击/触达载荷、底图安全 URL 白名单、点数上限与按需资产。

use super::types::is_safe_backdrop_url;
use super::{
    HeatmapBackdrop, HeatmapOverlay, HeatmapOverlayMode, HeatmapPalette, HeatmapPoint,
    ReachSegment, HEATMAP_OVERLAY_ISLAND_KIND,
};
use crate::sdui::{render_with_assets, ViewAsset};
use serde_json::Value;

fn has_asset(assets: &crate::sdui::kxed_view::Assets, suffix: &str) -> bool {
    assets.items().iter().any(|asset| match asset {
        ViewAsset::StyleSheet { href, .. } => href.ends_with(suffix),
        ViewAsset::Script { src, .. } => src.ends_with(suffix),
        _ => false,
    })
}

fn payload_of(overlay: &HeatmapOverlay) -> Value {
    let html = overlay.render_to_string();
    let tag_pos = html
        .find("data-livecell-island-payload=\"\"")
        .expect("payload tag");
    let start = html[tag_pos..].find('>').expect("opening tag close") + tag_pos + 1;
    let end = html[start..].find("</script>").expect("closing tag");
    serde_json::from_str(&html[start..start + end]).expect("valid json payload")
}

#[test]
fn click_overlay_attaches_only_canvas_driver_assets_without_echarts() {
    let overlay = HeatmapOverlay::make("landing-clicks")
        .heading("Landing Clicks")
        .viewport(1440, 900)
        .palette(HeatmapPalette::CoolWarm)
        .radius(24.0)
        .opacity(0.75)
        .fold_y(760)
        .on_point_click("inspect_hotspot")
        .points([
            HeatmapPoint::new(420.0, 180.0, 95.0).label("Hero CTA"),
            HeatmapPoint::new(f64::NAN, 10.0, 5.0),
            HeatmapPoint::new(100.0, 200.0, 0.0),
        ]);
    let (markup, assets) = render_with_assets(|sink| overlay.render(sink));
    assert!(has_asset(&assets, "heatmap-overlay.js"));
    assert!(has_asset(&assets, "heatmap-overlay.css"));
    assert!(!has_asset(&assets, "vendor/echarts.min.js"));
    assert!(markup.contains(&format!(
        "data-livecell-island-kind=\"{HEATMAP_OVERLAY_ISLAND_KIND}\""
    )));
    assert!(markup.contains("data-livecell-island-events=\"[&quot;inspect_hotspot&quot;]\""));

    let payload = payload_of(&overlay);
    assert_eq!(payload["mode"], "click");
    assert_eq!(payload["viewportWidth"], 1440);
    assert_eq!(payload["viewportHeight"], 900);
    assert_eq!(payload["palette"], "cool_warm");
    assert_eq!(payload["foldY"], 760);
    assert_eq!(payload["onPointClick"], "inspect_hotspot");
    let pts = payload["points"].as_array().expect("points");
    assert_eq!(pts.len(), 1);
    assert_eq!(pts[0]["label"], "Hero CTA");
}

#[test]
fn reach_overlay_and_max_points_cap_work_as_expected() {
    let overlay = HeatmapOverlay::make("reach-map")
        .mode(HeatmapOverlayMode::Reach)
        .without_controls()
        .max_points(2)
        .points([
            HeatmapPoint::new(10.0, 10.0, 1.0),
            HeatmapPoint::new(20.0, 20.0, 2.0),
            HeatmapPoint::new(30.0, 30.0, 3.0),
        ])
        .segments([
            ReachSegment::new(0.0, 720.0, 100.0).label("首屏"),
            ReachSegment::new(720.0, 1440.0, 62.5),
            ReachSegment::new(f64::NAN, 100.0, 50.0),
        ]);
    let payload = payload_of(&overlay);
    assert_eq!(payload["mode"], "reach");
    assert_eq!(payload["showControls"], false);
    assert_eq!(payload["points"].as_array().unwrap().len(), 2);
    let segs = payload["segments"].as_array().unwrap();
    assert_eq!(segs.len(), 2);
    assert_eq!(segs[0]["fromY"], 0.0);
    assert_eq!(segs[0]["toY"], 720.0);
    assert_eq!(segs[0]["label"], "首屏");
}

#[test]
fn backdrop_url_validator_blocks_unsafe_schemes_and_allows_same_origin_or_https() {
    assert!(is_safe_backdrop_url("/preview/landing"));
    assert!(is_safe_backdrop_url("https://kxed.dev/snapshot.png"));
    for unsafe_url in [
        "",
        "   ",
        "//evil.test/x",
        "http://insecure.test/page",
        "javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "/ok\nSet-Cookie:a=1",
    ] {
        assert!(
            !is_safe_backdrop_url(unsafe_url),
            "should reject {unsafe_url}"
        );
    }

    let safe_iframe = HeatmapOverlay::make("safe").backdrop(HeatmapBackdrop::iframe("/preview"));
    assert_eq!(payload_of(&safe_iframe)["backdrop"]["kind"], "iframe");
    assert_eq!(
        payload_of(&safe_iframe)["backdrop"]["sandbox"],
        "allow-same-origin"
    );

    let unsafe_iframe =
        HeatmapOverlay::make("unsafe").backdrop(HeatmapBackdrop::iframe("javascript:alert(1)"));
    assert_eq!(payload_of(&unsafe_iframe)["backdrop"]["kind"], "blank");

    let safe_img = HeatmapOverlay::make("img").backdrop(HeatmapBackdrop::image(
        "https://kxed.dev/shot.webp",
        "Landing",
    ));
    assert_eq!(payload_of(&safe_img)["backdrop"]["kind"], "image");
}
