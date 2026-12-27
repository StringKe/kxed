use super::attribute;
use crate::sdui::Color;
use crate::sdui::feedback::{Progress, ProgressKind, ProgressStatus, RingProgress, RingSection};

#[test]
fn line_progress_is_a_labelled_progressbar_with_matching_aria_values() {
    let html = Progress::make(42.5).label("Upload").render_to_string();
    assert_eq!(attribute(&html, "role"), Some("progressbar"));
    assert_eq!(attribute(&html, "aria-label"), Some("Upload"));
    assert_eq!(attribute(&html, "aria-valuemin"), Some("0"));
    assert_eq!(attribute(&html, "aria-valuemax"), Some("100"));
    assert_eq!(attribute(&html, "aria-valuenow"), Some("42.5"));
    assert_eq!(attribute(&html, "aria-valuetext"), Some("42.5%"));
    assert_eq!(attribute(&html, "data-kind"), Some("line"));
    assert_eq!(attribute(&html, "data-status"), Some("normal"));
    assert!(html.contains("style=\"--kxed-progress:42.5%\""));
    assert!(html.contains(
        "<span class=\"kxed-progress-info\" aria-hidden=\"true\"><!--kx:t-->42.5%<!--/kx:t--></span>"
    ));
}

#[test]
fn out_of_range_and_non_finite_values_are_clamped_before_they_reach_style_or_aria() {
    for (input, expected) in [
        (-20.0, "0"),
        (180.0, "100"),
        (f64::NAN, "0"),
        (f64::INFINITY, "0"),
        (f64::NEG_INFINITY, "0"),
    ] {
        for kind in [
            ProgressKind::Line,
            ProgressKind::Circle,
            ProgressKind::Dashboard,
        ] {
            let html = Progress::make(input).kind(kind).render_to_string();
            assert_eq!(
                attribute(&html, "aria-valuenow"),
                Some(expected),
                "{input} {kind:?}: {html}"
            );
            assert!(
                !html.contains("NaN") && !html.contains("inf%") && !html.contains("=\"inf"),
                "{html}"
            );
            assert!(!html.contains("-20") && !html.contains("180"), "{html}");
        }
    }
    let full = Progress::make(180.0).render_to_string();
    assert!(full.contains("--kxed-progress:100%"));
    assert_eq!(attribute(&full, "data-status"), Some("success"));
}

#[test]
fn explicit_status_and_color_override_the_automatic_success_state() {
    let failed = Progress::make(100.0)
        .status(ProgressStatus::Exception)
        .render_to_string();
    assert_eq!(attribute(&failed, "data-status"), Some("exception"));
    assert!(failed.contains("kxed-color-danger"));
    let tinted = Progress::make(30.0)
        .status(ProgressStatus::Active)
        .color(Color::Warning)
        .render_to_string();
    assert_eq!(attribute(&tinted, "data-status"), Some("active"));
    assert!(tinted.contains("kxed-color-warning"));
    let custom = Progress::make(30.0)
        .format("3 of 10 files")
        .without_info()
        .render_to_string();
    assert_eq!(attribute(&custom, "aria-valuetext"), Some("3 of 10 files"));
    assert!(!custom.contains("kxed-progress-info"));
}

#[test]
fn steps_fill_the_rounded_share_of_blocks_and_clamp_the_step_count() {
    let html = Progress::make(50.0).steps(4).render_to_string();
    assert_eq!(html.matches("class=\"kxed-progress-step\"").count(), 4);
    assert_eq!(html.matches("data-filled").count(), 2);
    let many = Progress::make(10.0).steps(200).render_to_string();
    assert_eq!(many.matches("class=\"kxed-progress-step\"").count(), 50);
}

#[test]
fn sections_are_truncated_so_their_total_never_exceeds_one_hundred() {
    let html = Progress::make(0.0)
        .section(70.0, Color::Primary, "Docs")
        .section(50.0, Color::Warning, "Media")
        .section(10.0, Color::Danger, "Other")
        .render_to_string();
    assert!(html.contains("--kxed-progress:70%"));
    assert!(html.contains("--kxed-progress:30%"));
    assert!(html.contains("--kxed-progress:0%"));
    assert_eq!(attribute(&html, "aria-valuenow"), Some("100"));
    assert_eq!(
        attribute(&html, "aria-valuetext"),
        Some("Docs 70%, Media 30%, Other 0%")
    );
}

#[test]
fn circle_and_dashboard_render_hidden_svg_with_finite_geometry() {
    let circle = Progress::circle(25.0).render_to_string();
    assert_eq!(attribute(&circle, "data-kind"), Some("circle"));
    assert!(circle.contains("<svg"));
    assert!(circle.contains("aria-hidden=\"true\""));
    assert_eq!(circle.matches("<circle").count(), 2);
    assert!(circle.contains("rotate(-90 50 50)"));
    let dashboard = Progress::dashboard(25.0).render_to_string();
    assert!(dashboard.contains("rotate(127.5 50 50)"));
    let empty = Progress::circle(0.0).render_to_string();
    assert_eq!(empty.matches("<circle").count(), 1, "zero draws no arc");
}

#[test]
fn ring_progress_leaves_the_center_empty_unless_content_is_given() {
    let ring = || {
        RingProgress::make([
            RingSection::new(40.0, Color::Primary, "Used"),
            RingSection::new(20.0, Color::Warning, "Reserved"),
        ])
    };
    let html = ring().render_to_string();
    let center = html
        .split_once("<div class=\"kxed-ring-progress-center\" aria-hidden=\"true\">")
        .and_then(|(_, rest)| rest.split_once("</div>"))
        .map_or_else(|| panic!("center in {html}"), |(inner, _)| inner);
    // 只剩模板的注释锚点，没有可见内容。
    assert!(
        center
            .split_inclusive("-->")
            .all(|part| part.starts_with("<!--")),
        "{html}"
    );
    let custom = ring()
        .center(crate::sdui::PreEscaped("Full".to_owned()))
        .render_to_string();
    assert!(custom.contains("Full"), "{custom}");
}

#[test]
fn ring_progress_summarises_sections_for_screen_readers() {
    let html = RingProgress::make([
        RingSection::new(40.0, Color::Primary, "Used"),
        RingSection::new(90.0, Color::Warning, "Reserved"),
    ])
    .label("Storage")
    .center(crate::sdui::PreEscaped("100%".to_owned()))
    .thickness(200)
    .render_to_string();
    assert_eq!(attribute(&html, "role"), Some("img"));
    assert_eq!(
        attribute(&html, "aria-label"),
        Some("Storage: Used 40%, Reserved 60%")
    );
    assert_eq!(html.matches("<circle").count(), 3);
    assert!(html.contains("stroke-width=\"25\""));
    assert!(html.contains("kxed-ring-progress-center"));
}
