//! SemiCircleProgress 的合同：弧线端点、朝向、夹紧、aria、颜色与标签转义。

use super::{SemiCircleLabelPosition, SemiCircleOrientation, SemiCircleProgress};
use crate::sdui::Color;

const FULL_UP: &str = "M 4 50 A 46 46 0 0 1 96 50";

fn render(progress: SemiCircleProgress) -> String {
    progress.render_to_string()
}

fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
}

#[test]
fn half_way_ends_the_arc_at_the_top_of_the_semicircle() {
    let html = render(SemiCircleProgress::make(50.0).label("Quota"));

    assert_eq!(attribute(&html, "role"), Some("progressbar"));
    assert_eq!(attribute(&html, "aria-label"), Some("Quota"));
    assert_eq!(attribute(&html, "aria-valuemin"), Some("0"));
    assert_eq!(attribute(&html, "aria-valuemax"), Some("100"));
    assert_eq!(attribute(&html, "aria-valuenow"), Some("50"));
    assert_eq!(attribute(&html, "aria-valuetext"), Some("50%"));
    assert_eq!(attribute(&html, "data-orientation"), Some("up"));
    assert!(html.contains("viewBox=\"0 0 100 50\""));
    assert!(html.contains("stroke-width=\"8\""));
    assert!(html.contains(&format!("d=\"{FULL_UP}\"")));
    assert!(html.contains("d=\"M 4 50 A 46 46 0 0 1 50 4\""));
    assert!(html.contains("width:200px"));
    assert!(
        html.contains("<!--kx:t-->50%<!--/kx:t--></text>"),
        "the arc shows its percentage unless another text is given: {html}"
    );
}

#[test]
fn out_of_range_and_non_finite_values_are_clamped_before_they_reach_the_path() {
    for (input, expected) in [
        (-20.0, "0"),
        (0.0, "0"),
        (180.0, "100"),
        (f64::NAN, "0"),
        (f64::INFINITY, "0"),
        (f64::NEG_INFINITY, "0"),
    ] {
        let html = render(SemiCircleProgress::make(input));
        assert_eq!(attribute(&html, "aria-valuenow"), Some(expected), "{input}");
        assert!(!html.contains("NaN") && !html.contains("inf"), "{html}");
        if expected == "0" {
            assert_eq!(
                html.matches("<path").count(),
                1,
                "zero draws no arc: {html}"
            );
        }
    }
    let full = render(SemiCircleProgress::make(180.0));
    assert_eq!(full.matches(&format!("d=\"{FULL_UP}\"")).count(), 2);
}

#[test]
fn orientation_and_fill_direction_move_the_endpoints_and_flip_the_sweep() {
    let down = render(SemiCircleProgress::make(50.0).orientation(SemiCircleOrientation::Down));
    let mirrored = render(SemiCircleProgress::make(50.0).right_to_left());
    let both = render(
        SemiCircleProgress::make(100.0)
            .orientation(SemiCircleOrientation::Down)
            .right_to_left(),
    );

    assert_eq!(attribute(&down, "data-orientation"), Some("down"));
    assert!(down.contains("d=\"M 4 0 A 46 46 0 0 0 96 0\""));
    assert!(down.contains("d=\"M 4 0 A 46 46 0 0 0 50 46\""));
    assert!(mirrored.contains("d=\"M 96 50 A 46 46 0 0 0 4 50\""));
    assert!(mirrored.contains("d=\"M 96 50 A 46 46 0 0 0 50 4\""));
    assert_eq!(both.matches("d=\"M 96 0 A 46 46 0 0 1 4 0\"").count(), 2);
}

#[test]
fn thickness_and_width_are_clamped_and_shrink_the_radius() {
    let thick = render(SemiCircleProgress::make(100.0).thickness(200).width(5000));
    let thin = render(SemiCircleProgress::make(100.0).thickness(0).width(1));

    assert!(thick.contains("stroke-width=\"25\""));
    assert!(thick.contains("d=\"M 12.5 50 A 37.5 37.5 0 0 1 87.5 50\""));
    assert!(thick.contains("width:800px"));
    assert!(thin.contains("stroke-width=\"1\""));
    assert!(thin.contains("width:40px"));
}

#[test]
fn fill_and_empty_colors_come_from_semantic_tokens() {
    let tinted = render(
        SemiCircleProgress::make(30.0)
            .fill_color(Color::Danger)
            .empty_color(Color::Gray),
    );
    let plain = render(SemiCircleProgress::make(30.0));

    assert!(tinted.contains("class=\"kxed-progress-arc kxed-color-danger\""));
    assert!(tinted.contains("class=\"kxed-progress-rail kxed-color-gray\""));
    assert!(tinted.contains("style=\"stroke:var(--kxed-muted)\""));
    assert!(plain.contains("class=\"kxed-progress-arc kxed-color-primary\""));
    assert!(plain.contains("<path class=\"kxed-progress-rail\" d="));
    assert!(!plain.contains("style=\"stroke:"));
}

#[test]
fn the_shipped_stylesheet_exposes_semi_circle_theme_variables() {
    let (_, assets) =
        crate::sdui::render_with_assets(|sink| SemiCircleProgress::make(40.0).render(sink));
    assert!(assets.iter().any(|asset| matches!(
        asset,
        crate::sdui::ViewAsset::StyleSheet { href, .. } if href.ends_with("progress.css")
    )));
    let crate::sdui::AssetSource::File { content: css, .. } =
        crate::sdui::feedback::progress_style().source
    else {
        panic!("progress stylesheet should be a file asset");
    };
    for variable in [
        "--kxed-semi-circle-rail",
        "--kxed-semi-circle-label",
        "--kxed-semi-circle-linecap",
    ] {
        assert!(css.contains(&format!("var({variable},")), "{variable}");
    }
}

#[test]
fn the_visible_label_is_escaped_positioned_and_reused_as_value_text() {
    let bottom = render(SemiCircleProgress::make(60.0).text("<b>60%</b>"));
    let center = render(
        SemiCircleProgress::make(60.0)
            .text("60%")
            .label_position(SemiCircleLabelPosition::Center),
    );
    let bowl = render(
        SemiCircleProgress::make(60.0)
            .text("60%")
            .orientation(SemiCircleOrientation::Down),
    );

    assert!(bottom.contains("<!--kx:t-->&lt;b&gt;60%&lt;/b&gt;<!--/kx:t--></text>"));
    assert!(!bottom.contains("<b>"));
    assert_eq!(
        attribute(&bottom, "aria-valuetext"),
        Some("&lt;b&gt;60%&lt;/b&gt;")
    );
    assert!(bottom.contains("y=\"48\""));
    assert!(center.contains("y=\"31.67\""));
    assert!(bowl.contains("y=\"12.5\""));
}
