//! 接受 `Size` 的展示组件逐档写出 `data-kxed-size`：默认档是 sm 的组件在 sm 上不写属性，默认档是 md 的组件五档都写。组件 CSS 按这个属性选档，浏览器回归在 `/sizes` 上核对实际尺寸。

use kxed_livecell::sdui::{
    Avatar, Badge, Color, Infolist, Progress, ProgressKind, RingProgress, RingSection, Size, Spin,
    Tag, TextEntry,
};
use serde_json::json;

const LADDER: [(Size, Option<&str>); 5] = [
    (Size::Xs, Some("xs")),
    (Size::Sm, None),
    (Size::Md, Some("md")),
    (Size::Lg, Some("lg")),
    (Size::Xl, Some("xl")),
];

fn assert_ladder(component: &str, render: impl Fn(Size) -> String) {
    for (size, written) in LADDER {
        let html = render(size);
        let tiers: Vec<&str> = html
            .match_indices("data-kxed-size=\"")
            .map(|(start, marker)| {
                let rest = &html[start + marker.len()..];
                &rest[..rest.find('"').unwrap_or(rest.len())]
            })
            .collect();
        assert_eq!(
            tiers,
            written.into_iter().collect::<Vec<_>>(),
            "{component} {size:?}: {html}"
        );
    }
}

/// 默认档是 md 的组件没有「不写即 sm」，五档都写属性。
fn assert_every_tier(component: &str, render: impl Fn(Size) -> String) {
    for (size, written) in LADDER {
        let html = render(size);
        let tier = format!("data-kxed-size=\"{}\"", written.unwrap_or("sm"));
        assert_eq!(
            html.matches(&tier).count(),
            1,
            "{component} {size:?}: {html}"
        );
    }
}

#[test]
fn display_components_write_their_tier() {
    assert_every_tier("Badge", |size| {
        Badge::make("New").size(size).render_to_string()
    });
    assert_ladder("Tag", |size| Tag::make("New").size(size).render_to_string());
    assert_every_tier("Avatar", |size| {
        Avatar::make("Ada Lovelace").size(size).render_to_string()
    });
    assert_every_tier("Spin", |size| Spin::make().size(size).render_to_string());
}

#[test]
fn progress_kinds_ring_progress_and_descriptions_write_their_tier() {
    for kind in [
        ProgressKind::Line,
        ProgressKind::Circle,
        ProgressKind::Dashboard,
    ] {
        assert_every_tier(&format!("Progress {kind:?}"), |size| {
            Progress::make(40.0)
                .kind(kind)
                .size(size)
                .render_to_string()
        });
    }
    assert_every_tier("RingProgress", |size| {
        RingProgress::make([RingSection::new(40.0, Color::Primary, "Done")])
            .size(size)
            .render_to_string()
    });
    assert_ladder("Descriptions", |size| {
        Infolist::make(json!({"name": "kxed"}))
            .entry(TextEntry::make("name"))
            .size(size)
            .render_to_string()
    });
}
