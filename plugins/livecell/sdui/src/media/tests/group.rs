use crate::media::{Avatar, AvatarGroup};
use crate::Size;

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
