use crate::sdui::media::{Avatar, AvatarGroup};
use crate::sdui::Size;

#[test]
fn avatar_group_folds_overflow_into_a_badge_with_tooltip() {
    let html = AvatarGroup::make()
        .avatar(Avatar::make("Alice"))
        .avatar(Avatar::make("Bob"))
        .avatar(Avatar::make("Carol"))
        .max(2)
        .render()
        .into_string();
    assert!(
        html.starts_with("<div class=\"kxed-avatar-group\">"),
        "{html}"
    );
    assert_eq!(html.matches("kxed-avatar-fallback").count(), 2, "{html}");
    assert!(html.contains("kxed-avatar-more"), "{html}");
    assert!(html.contains(">+1</span>"), "{html}");
    assert!(!html.contains(" title="), "{html}");
    assert!(html.contains("role=\"tooltip\""), "{html}");
    assert!(html.contains(">+1 more: Carol</span>"), "{html}");
    assert!(html.contains("tabindex=\"0\""), "{html}");
}

fn tooltip_ids(html: &str) -> Vec<String> {
    html.split(" id=\"kxed-tooltip-")
        .skip(1)
        .map(|chunk| chunk.split('"').next().unwrap_or_default().to_string())
        .collect()
}

fn folded(visible: &'static str) -> AvatarGroup {
    AvatarGroup::make()
        .avatars([Avatar::make(visible), Avatar::make("Carol")])
        .max(1)
}

#[test]
fn groups_folding_the_same_names_get_distinct_tooltip_ids_described_by_their_own_badge() {
    let mut page = folded("Alice").render().into_string();
    page.push_str(&folded("Bob").render().into_string());
    assert_eq!(page.matches(">+1 more: Carol</span>").count(), 2, "{page}");
    let ids = tooltip_ids(&page);
    assert_eq!(ids.len(), 2, "{page}");
    assert_ne!(ids[0], ids[1], "{page}");
    for id in &ids {
        let described = format!("aria-describedby=\"kxed-tooltip-{id}\"");
        assert_eq!(page.matches(&described).count(), 1, "{page}");
    }
}

#[test]
fn identical_groups_are_told_apart_by_an_explicit_key() {
    let same = tooltip_ids(&folded("Alice").render().into_string());
    assert_eq!(
        same,
        tooltip_ids(&folded("Alice").render().into_string()),
        "the default id is stable across renders"
    );
    let mut page = folded("Alice").key("row-1").render().into_string();
    page.push_str(&folded("Alice").key("row-2").render().into_string());
    let ids = tooltip_ids(&page);
    assert_eq!(ids.len(), 2, "{page}");
    assert_ne!(ids[0], ids[1], "{page}");
    for id in &ids {
        let described = format!("aria-describedby=\"kxed-tooltip-{id}\"");
        assert_eq!(page.matches(&described).count(), 1, "{page}");
    }
}

#[test]
fn avatar_group_without_max_shows_every_avatar() {
    let html = AvatarGroup::make()
        .avatars([Avatar::make("Alice"), Avatar::make("Bob")])
        .render()
        .into_string();
    assert!(!html.contains("kxed-avatar-more"), "{html}");
    assert_eq!(html.matches("kxed-avatar-fallback").count(), 2, "{html}");
}

#[test]
fn avatar_group_overflow_badge_inherits_first_avatar_size_and_shape() {
    let html = AvatarGroup::make()
        .avatar(Avatar::make("Alice").size(Size::Sm).square())
        .avatar(Avatar::make("Bob"))
        .max(1)
        .render()
        .into_string();
    let more_at = html.find("kxed-avatar-more").expect("badge present");
    let tail = &html[more_at..];
    assert!(tail.contains("data-kxed-size=\"sm\""), "{tail}");
    assert!(tail.contains("kxed-avatar-square"), "{tail}");
}
