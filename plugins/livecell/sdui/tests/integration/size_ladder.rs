//! 接受 `Size` 的展示组件逐档写出 `data-kxed-size`：xs、sm、lg 各写自己的档，md 不写属性。
//! 组件 CSS 按这个属性选档，xs 与 sm 同档，浏览器回归在 `/sizes` 上核对实际尺寸。

use kxed_livecell_sdui::{
    Avatar, Badge, Color, Infolist, Progress, ProgressKind, RingProgress, RingSection, Size, Spin,
    Tag, TextEntry,
};
use serde_json::json;

const LADDER: [(Size, Option<&str>); 4] = [
    (Size::Xs, Some("xs")),
    (Size::Sm, Some("sm")),
    (Size::Md, None),
    (Size::Lg, Some("lg")),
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

#[test]
fn display_components_write_every_tier_and_leave_md_unwritten() {
    assert_ladder("Badge", |size| {
        Badge::make("New").size(size).render().into_string()
    });
    assert_ladder("Tag", |size| {
        Tag::make("New").size(size).render().into_string()
    });
    assert_ladder("Avatar", |size| {
        Avatar::make("Ada Lovelace")
            .size(size)
            .render()
            .into_string()
    });
    assert_ladder("Spin", |size| {
        Spin::make().size(size).render().into_string()
    });
}

#[test]
fn progress_kinds_ring_progress_and_descriptions_write_every_tier() {
    for kind in [
        ProgressKind::Line,
        ProgressKind::Circle,
        ProgressKind::Dashboard,
    ] {
        assert_ladder(&format!("Progress {kind:?}"), |size| {
            Progress::make(40.0)
                .kind(kind)
                .size(size)
                .render()
                .into_string()
        });
    }
    assert_ladder("RingProgress", |size| {
        RingProgress::make([RingSection::new(40.0, Color::Primary, "Done")])
            .size(size)
            .render()
            .into_string()
    });
    assert_ladder("Descriptions", |size| {
        Infolist::make(json!({"name": "kxed"}))
            .entry(TextEntry::make("name"))
            .size(size)
            .render()
            .into_string()
    });
}
