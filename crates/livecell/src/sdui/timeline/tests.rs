//! 时间线合同：有序列表语义、时间标签、左右与交替布局、pending 与倒序。

use super::{Timeline, TimelineItem, TimelineMode, TimelineSide};
use crate::sdui::schema::SchemaNode;
use crate::sdui::{Color, Size};

fn deploys() -> Timeline {
    Timeline::make().label("Deploys").items([
        TimelineItem::make("Build passed")
            .title("Build")
            .time("09:00")
            .datetime("2026-09-27T09:00:00Z")
            .color(Color::Success),
        TimelineItem::make("Rolled out to 10%").time("09:05"),
        TimelineItem::make("<b>alert</b>")
            .dot(SchemaNode::view("!"))
            .color(Color::Danger),
    ])
}

#[test]
fn viewer_time_zone_labels_carry_the_runtime_marker_only_with_a_machine_value() {
    let html = Timeline::make()
        .items([
            TimelineItem::make("Shipped")
                .time("2026-09-27 09:00 UTC")
                .datetime("2026-09-27T09:00:00Z")
                .viewer_time_zone(),
            TimelineItem::make("Planned")
                .time("Soon")
                .viewer_time_zone(),
        ])
        .render_to_string();
    assert_eq!(
        html.matches("data-livecell-local-time=\"datetime\"")
            .count(),
        1,
        "{html}"
    );
    assert!(
        html.contains("title=\"2026-09-27 09:00:00 UTC+00:00\""),
        "{html}"
    );
    assert!(
        html.contains("><!--kx:t-->2026-09-27 09:00:00<!--/kx:t--></time>"),
        "{html}"
    );
    assert!(
        html.contains("<time><!--kx:t-->Soon<!--/kx:t--></time>"),
        "{html}"
    );
}

#[test]
fn items_render_as_an_ordered_list_with_time_labels_and_colored_dots() {
    let html = deploys().render_to_string();

    let list_open = html.split_once('>').map(|(tag, _)| tag).unwrap_or_default();
    assert!(
        list_open
            .starts_with("<ol class=\"kxed-timeline kxed-timeline-left\" aria-label=\"Deploys\""),
        "{html}"
    );
    assert_eq!(html.matches("<li class=\"kxed-timeline-item").count(), 3);
    assert!(
        html.contains("<time datetime=\"2026-09-27T09:00:00Z\""),
        "{html}"
    );
    assert!(
        html.contains("><!--kx:t-->09:00<!--/kx:t--></time>"),
        "{html}"
    );
    assert!(html.contains("<time><!--kx:t-->09:05<!--/kx:t--></time>"));
    assert!(html.contains("class=\"kxed-timeline-dot kxed-color-success\""));
    assert!(
        html.contains("class=\"kxed-timeline-dot kxed-color-danger kxed-timeline-dot-custom\"")
    );
    assert!(
        html.contains("<span class=\"kxed-timeline-title\""),
        "{html}"
    );
    assert!(
        html.contains("><!--kx:t-->Build<!--/kx:t--></span>"),
        "{html}"
    );
    assert!(html.contains("class=\"kxed-timeline-rail\" aria-hidden=\"true\""));
    assert!(html.contains("&lt;b&gt;alert&lt;/b&gt;"));
    assert!(!html.contains("<b>alert"));
}

#[test]
fn modes_place_content_on_one_side_or_alternate() {
    let left = deploys().render_to_string();
    assert_eq!(left.matches("kxed-timeline-item-end").count(), 3);

    let right = deploys().mode(TimelineMode::Right).render_to_string();
    assert_eq!(right.matches("kxed-timeline-item-start").count(), 3);

    let alternate = deploys().mode(TimelineMode::Alternate).render_to_string();
    assert!(alternate.contains("kxed-timeline-alternate"));
    assert_eq!(alternate.matches("kxed-timeline-item-end").count(), 2);
    assert_eq!(alternate.matches("kxed-timeline-item-start").count(), 1);

    let pinned = Timeline::make()
        .mode(TimelineMode::Alternate)
        .items([
            TimelineItem::make("a").side(TimelineSide::Start),
            TimelineItem::make("b").side(TimelineSide::Start),
        ])
        .render_to_string();
    assert_eq!(pinned.matches("kxed-timeline-item-start").count(), 2);
}

#[test]
fn pending_is_a_busy_status_item_that_moves_first_when_reversed() {
    let html = deploys().pending("Waiting for canary").render_to_string();
    let pending = html.find("kxed-timeline-pending").expect("pending item");
    assert!(pending > html.find("Rolled out").expect("second item"));
    assert!(html.contains("aria-busy=\"true\""));
    assert!(html.contains("role=\"status\""));
    assert!(html.contains("><!--kx:t-->Waiting for canary<!--/kx:t--></div>"));
    assert!(html.contains("kxed-timeline-spinner"));

    let reversed = deploys().pending("Waiting").reverse().render_to_string();
    let pending = reversed
        .find("kxed-timeline-pending")
        .expect("pending item");
    assert!(pending < reversed.find("Build passed").expect("first item"));
}

/// 档位只写在 `<ol>` 上，条目、圆点与内容不带属性；sm 不写属性。
#[test]
fn size_marks_the_list_only() {
    let small = deploys().size(Size::Xs).render_to_string();
    let list = small
        .split_once('>')
        .map(|(tag, _)| tag)
        .unwrap_or_default();
    assert!(
        list.starts_with("<ol class=\"kxed-timeline kxed-timeline-left\""),
        "{small}"
    );
    assert!(list.contains("data-kxed-size=\"xs\""), "{small}");
    assert_eq!(small.matches("data-kxed-size").count(), 1, "{small}");
    let large = deploys().size(Size::Md).render_to_string();
    assert!(large.contains("data-kxed-size=\"md\""), "{large}");
    let md = deploys().size(Size::Sm).render_to_string();
    assert!(!md.contains("data-kxed-size"), "{md}");
}

#[test]
fn hidden_items_are_skipped_and_alternation_counts_only_visible_items() {
    let html = Timeline::make()
        .mode(TimelineMode::Alternate)
        .items([
            TimelineItem::make("a"),
            TimelineItem::make("gone").visible(false),
            TimelineItem::make("b"),
        ])
        .render_to_string();

    assert!(!html.contains("gone"));
    assert_eq!(html.matches("kxed-timeline-item-end").count(), 1);
    assert_eq!(html.matches("kxed-timeline-item-start").count(), 1);
}
