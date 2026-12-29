use super::{DEFAULT_NOTIFICATION_LIMIT, Notification, NotificationDuration, NotificationTheme};
use crate::NotificationRecord;
use crate::sdui::actions::{Action, Button};
use crate::sdui::{Color, Language, PreEscaped, ViewAsset, render_to_string, render_with_assets};
use std::time::Duration;

const ID: &str = "a1b2c3d4";
/// 空 live region 的收尾片段：区域自身还在，只是没有子节点。
const EMPTY_ALERT: &str = "aria-live=\"assertive\" data-livecell-key=\"notifications:alert\"><!--kx:t--><!--/kx:t--></section>";
const EMPTY_STATUS: &str = "aria-live=\"polite\" data-livecell-key=\"notifications:status\"><!--kx:t--><!--/kx:t--></section>";

fn delivered(notification: &Notification) -> NotificationRecord {
    NotificationRecord {
        id: ID.to_string(),
        level: notification.level_name().to_string(),
        message: notification.message(),
        read: false,
    }
}

fn strip_kx_s(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn render(records: &[NotificationRecord]) -> String {
    let html = NotificationTheme::new().render_to_string(records);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    strip_kx_s(&html)
}

fn render_one(notification: &Notification) -> String {
    render(&[delivered(notification)])
}

#[test]
fn empty_regions_still_render_so_the_screen_reader_has_something_to_watch() {
    let html = render(&[]);
    assert!(html.contains("role=\"alert\" aria-live=\"assertive\""));
    assert!(html.contains("role=\"status\" aria-live=\"polite\""));
    assert!(html.contains(EMPTY_ALERT));
    assert!(html.contains(EMPTY_STATUS));
}

#[test]
fn a_success_notification_carries_title_body_level_and_semantic_color() {
    let html = render_one(
        &Notification::success("Saved")
            .body("The profile is up to date.")
            .icon(PreEscaped("<svg></svg>")),
    );
    assert!(html.contains("data-level=\"success\""));
    assert!(html.contains("kxed-color-success"));
    assert!(html.contains("<p class=\"kxed-notification-title\"><!--kx:t-->Saved<!--/kx:t--></p>"));
    assert!(html.contains(
        "<p class=\"kxed-notification-body\"><!--kx:t-->The profile is up to date.<!--/kx:t--></p>"
    ));
    assert!(html.contains(
        "<span class=\"kxed-notification-icon\" aria-hidden=\"true\"><!--kx:t--><svg></svg><!--/kx:t--></span>"
    ));
}

#[test]
fn a_custom_color_overrides_the_preset_without_touching_the_level() {
    let html = render_one(&Notification::success("Saved").color(Color::custom("kxed-color-brand")));
    assert!(html.contains("data-level=\"success\""));
    assert!(html.contains("kxed-color-brand"));
    assert!(!html.contains("kxed-color-success"));
}

#[test]
fn title_and_body_are_escaped_on_the_way_out() {
    let html = render_one(&Notification::make("<script>x</script>").body("a & b"));
    assert!(html.contains("&lt;script&gt;x&lt;/script&gt;"));
    assert!(html.contains("a &amp; b"));
    assert!(!html.contains("<script>"));
}

#[test]
fn urgency_can_be_declared_against_the_level() {
    let loud = render_one(&Notification::info("Maintenance window").alert());
    assert!(!loud.contains(EMPTY_ALERT));
    assert!(loud.contains(EMPTY_STATUS));

    let quiet = render_one(&Notification::danger("Deploy failed").status());
    assert!(!quiet.contains(EMPTY_STATUS));
    assert!(quiet.contains(EMPTY_ALERT));
}

#[test]
fn an_auto_dismissing_notification_starts_a_timer() {
    let html = render_one(&Notification::success("Saved").duration(Duration::from_secs(8)));
    assert!(html.contains("x-data=\"kxedNotification({ms: 8000})\""));
    assert!(!html.contains("x-init"), "{html}");
    assert!(html.contains("data-kxed-notification-dismiss"));
}

#[test]
fn an_auto_dismissing_notification_stays_at_least_five_seconds() {
    let html = render_one(&Notification::success("Saved").duration(Duration::from_secs(2)));
    assert!(
        html.contains("x-data=\"kxedNotification({ms: 5000})\""),
        "{html}"
    );
}

#[test]
fn a_notification_with_actions_never_starts_a_timer() {
    let html = render_one(
        &Notification::success("Archived")
            .action_html(Button::make("Undo").render_to_string())
            .duration(Duration::from_secs(8)),
    );
    assert!(html.contains("kxed-notification-actions"));
    assert!(!html.contains("kxedNotification("), "{html}");
}

/// `alert` 与 `status` 隐含 `aria-atomic="true"`，不关掉的话每来一条读屏都把区域里的旧通知重念一遍。
#[test]
fn live_regions_announce_only_what_was_added() {
    let html = render(&[]);
    assert!(
        html.contains("aria-atomic=\"false\" role=\"alert\""),
        "{html}"
    );
    assert!(
        html.contains("aria-atomic=\"false\" role=\"status\""),
        "{html}"
    );
}

#[test]
fn a_notification_is_a_focusable_group_named_by_its_title() {
    let html = render_one(&Notification::success("Saved").body("The profile is up to date."));
    assert!(
        html.contains("role=\"group\" aria-label=\"Saved\" tabindex=\"-1\""),
        "{html}"
    );
}

#[test]
fn a_persistent_notification_never_starts_a_timer() {
    let html = render_one(&Notification::warning("Deploy delayed").persistent());
    assert!(!html.contains("x-data="));
    assert!(html.contains("aria-label=\"Close notification\""));
}

/// 失败通知默认常驻，显式给出时长后才自动消失。
#[test]
fn danger_stays_until_closed_unless_a_duration_is_given() {
    let html = render_one(&Notification::danger("Deploy failed"));
    assert!(!html.contains("x-data="), "{html}");
    assert!(html.contains("aria-label=\"Close notification\""));
    let timed = render_one(&Notification::danger("Deploy failed").duration(Duration::from_secs(8)));
    assert!(
        timed.contains("x-data=\"kxedNotification({ms: 8000})\""),
        "{timed}"
    );
}

#[test]
fn a_zero_duration_folds_into_persistent() {
    assert_eq!(
        NotificationDuration::after(Duration::ZERO),
        NotificationDuration::Persistent
    );
    assert_eq!(NotificationDuration::Persistent.wire(), 0);
    assert_eq!(NotificationDuration::from_wire(0).auto_dismiss(), None);
    let two_seconds = NotificationDuration::from(Duration::from_secs(2));
    assert_eq!(two_seconds.auto_dismiss(), Some(Duration::from_secs(2)));
    assert_eq!(two_seconds.wire(), 2_000);
    assert!(!render_one(&Notification::make("Quiet").duration(Duration::ZERO)).contains("x-data="));
}

#[test]
fn the_close_button_names_itself_and_targets_the_runtime_command() {
    let html = render_one(&Notification::make("Saved"));
    assert!(html.contains("aria-label=\"Close notification\""));
    assert!(html.contains(
        "data-livecell-click=\"$notifications.close\" data-livecell-params=\"[{&quot;id&quot;:&quot;a1b2c3d4&quot;}]\""
    ), "{html}");
    assert!(html.contains("data-notification-id=\"a1b2c3d4\""));

    let localized = NotificationTheme::new()
        .close_label("关闭通知")
        .render_to_string(&[delivered(&Notification::make("Saved"))]);
    assert!(localized.contains("aria-label=\"关闭通知\""));
}

#[test]
fn the_default_close_label_follows_the_render_locale_and_an_explicit_label_wins() {
    let records = [delivered(&Notification::make("Saved"))];
    let label = |theme: NotificationTheme, locale: &str| {
        let language = Language::parse(locale).unwrap();
        render_to_string(|sink| theme.render_localized(&records, &language, sink))
    };
    assert!(label(NotificationTheme::new(), "zh-CN").contains("aria-label=\"关闭通知\""));
    assert!(label(NotificationTheme::new(), "en").contains("aria-label=\"Close notification\""));
    assert!(
        label(NotificationTheme::new(), "fr").contains("aria-label=\"Close notification\""),
        "a locale without a built-in catalog falls back to English"
    );
    let fixed = NotificationTheme::new().close_label("Dismiss");
    assert!(label(fixed, "zh-CN").contains("aria-label=\"Dismiss\""));
    let registered = NotificationTheme::new().renderer();
    assert!(
        registered
            .render_to_string(&records, &Language::parse("zh-CN").unwrap())
            .contains("aria-label=\"关闭通知\"")
    );
}

#[test]
fn actions_render_into_the_notification_with_their_wire_target() {
    let html = render_one(
        &Notification::warning("Record archived")
            .actions(&[Action::make("undo").label("Undo")])
            .action_html(Button::make("Dismiss").render_to_string()),
    );
    assert!(html.contains("<div class=\"kxed-notification-actions\">"));
    assert!(html.contains("data-livecell-click=\"undo\""));
    assert!(html.contains("<!--kx:t-->Undo<!--/kx:t--></button>"));
    assert!(html.contains("<!--kx:t-->Dismiss<!--/kx:t--></button>"));
}

#[test]
fn an_unauthorized_action_leaves_no_trace_in_the_notification() {
    let html = render_one(
        &Notification::warning("Record archived")
            .actions(&[Action::make("undo").label("Undo").visible(false)]),
    );
    assert!(!html.contains("kxed-notification-actions"));
    assert!(!html.contains("undo"));
}

#[test]
fn a_plain_text_message_still_renders_as_a_title() {
    let html = render(&[NotificationRecord {
        id: ID.to_string(),
        level: "info".to_string(),
        message: "Deploy queued".to_string(),
        read: false,
    }]);
    assert!(
        html.contains(
            "<p class=\"kxed-notification-title\"><!--kx:t-->Deploy queued<!--/kx:t--></p>"
        )
    );
    assert!(html.contains("data-level=\"info\""));
    assert!(html.contains("x-data=\"kxedNotification({ms: 5000})\""));
}

#[test]
fn notifications_beyond_the_limit_wait_in_delivery_order() {
    let records: Vec<NotificationRecord> = (0..8)
        .map(|index| NotificationRecord {
            id: format!("n{index}"),
            level: "info".to_string(),
            message: format!("Message {index}"),
            read: false,
        })
        .collect();
    let html = render(&records);
    assert_eq!(
        html.matches("data-notification-id=").count(),
        DEFAULT_NOTIFICATION_LIMIT
    );
    assert!(html.contains("data-notification-id=\"n4\""));
    assert!(!html.contains("data-notification-id=\"n5\""));

    let two = NotificationTheme::new()
        .limit(2)
        .render_to_string(&records[3..]);
    assert!(
        two.contains("data-notification-id=\"n3\"") && two.contains("data-notification-id=\"n4\"")
    );
    assert!(!two.contains("data-notification-id=\"n5\""));
    let zero = NotificationTheme::new().limit(0).render_to_string(&records);
    assert!(
        zero.contains("data-notification-id=\"n0\"")
            && !zero.contains("data-notification-id=\"n1\"")
    );
}

#[test]
fn the_layout_styles_ride_along_with_the_rendered_list() {
    let (_, assets) = render_with_assets(|sink| NotificationTheme::new().render(&[], sink));
    let css = include_str!("../../../assets/notification-theme.css");
    assert!(css.contains(".kxed-notification-region"));
    let expected = format!(
        "/_livecell/assets/{:016x}/notification-theme.css",
        crate::content_hash(css)
    );
    assert!(assets.iter().any(|asset| {
        matches!(
            asset,
            ViewAsset::StyleSheet { href, .. } if *href == expected
        )
    }));
}

/// 四个预制构造各自定死 level、语义色与紧急度。落在哪个区域看的是另一个区域还空着，因为空区域是唯一在两种情况下形状都稳定的证据。
#[test]
fn the_four_presets_fix_their_level_colour_and_live_region() {
    for (notification, level, color, assertive) in [
        (
            Notification::success("Saved"),
            "success",
            "kxed-color-success",
            false,
        ),
        (
            Notification::warning("Archived"),
            "warning",
            "kxed-color-warning",
            false,
        ),
        (
            Notification::info("Queued"),
            "info",
            "kxed-color-info",
            false,
        ),
        (
            Notification::danger("Failed"),
            "danger",
            "kxed-color-danger",
            true,
        ),
    ] {
        let html = render_one(&notification);
        assert_eq!(notification.level_name(), level);
        assert!(html.contains(&format!("data-level=\"{level}\"")), "{html}");
        assert!(html.contains(color), "{html}");
        assert_eq!(html.contains(EMPTY_ALERT), !assertive, "{level}: {html}");
        assert_eq!(html.contains(EMPTY_STATUS), assertive, "{level}: {html}");
    }
}

/// 通知里的动作仍然是完整的 action：图标、语义色与 tooltip 都由同一份 `ActionChrome` 渲染，通知不为动作另写一套外观。
#[test]
fn an_action_keeps_its_chrome_inside_the_notification() {
    let html = render_one(
        &Notification::warning("Record archived").action(
            &Action::make("undo")
                .label("Undo")
                .icon(PreEscaped("<svg></svg>".to_owned()))
                .color(Color::Danger)
                .tooltip("撤销归档"),
        ),
    );

    assert!(html.contains("data-livecell-click=\"undo\""), "{html}");
    assert!(html.contains("kxed-color-danger"), "{html}");
    assert!(!html.contains(" title="), "{html}");
    assert!(html.contains("role=\"tooltip\""), "{html}");
    assert!(html.contains("<!--kx:t-->撤销归档<!--/kx:t-->"), "{html}");
    assert!(
        html.contains(
            "<span class=\"kxed-button-section\" data-position=\"start\" aria-hidden=\"true\"><!--kx:t--><svg></svg><!--/kx:t--></span>"
        ),
        "{html}"
    );
}

/// 载荷里的 class 只放行 ASCII 字母、数字、`-` 与 `_`。拼不出空格就拼不出第二个 class，主题作者因此能按名字预测最终的 class 列表。
#[test]
fn a_class_that_is_not_a_single_token_never_reaches_the_notification() {
    let html = render_one(
        &Notification::make("Saved")
            .extra_class("kxed-notification-pinned")
            .extra_class("evil\" onclick=alert(1)")
            .color(Color::custom("with space")),
    );

    assert!(html.contains("kxed-notification-pinned"), "{html}");
    assert!(!html.contains("onclick"), "{html}");
    assert!(!html.contains("with space"), "{html}");
}

#[test]
fn a_notification_outside_events_carries_the_same_level_and_payload() {
    let notification = Notification::warning("Export failed").body("Retry later");
    let notice = crate::LiveNotice::from(&notification);
    assert_eq!(notice.level(), notification.level_name());
    assert_eq!(notice.message(), notification.message());
}
