//! `VersionTimeline`、`VersionItem`、`VersionBanner`、`VersionCompareBar` 渲染、无障碍、XSS 转义与三语覆盖测试。

use super::super::{
    DiffSummary, VersionBanner, VersionCompareBar, VersionItem, VersionOption, VersionStatus,
    VersionTimeline,
};
use crate::sdui::{Button, Locale, RenderCtx, RenderSsrExt, SchemaRender, icons};
use serde_json::json;

#[test]
fn timeline_renders_items_statuses_tags_pagination_and_escapes_html() {
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("ver", 0).with_locale(&zh, None);
    let html = page
        .render(
            VersionTimeline::make()
                .item(
                    VersionItem::make("v12", "v12", VersionStatus::Current)
                        .summary("发布 <script>alert(1)</script> 新规则")
                        .author("alice")
                        .created_at("2026-12-21T08:30:00Z")
                        .relative_hint("3 分钟前")
                        .tag("prod")
                        .tag("approved")
                        .with_active(true)
                        .with_compare_target(true)
                        .preview_action("$ver.preview")
                        .compare_select_action("$ver.select")
                        .action(Button::make("自定义动作")),
                )
                .item(
                    VersionItem::make("v11", "v11", VersionStatus::RolledBack)
                        .summary("紧急回滚")
                        .with_compare_base(true),
                )
                .has_more(true)
                .load_more_action("$ver.more"),
        )
        .render_to_string();

    assert!(html.contains("class=\"kxed-version-timeline\""));
    assert!(html.contains("data-version-id=\"v12\""));
    assert!(html.contains("data-version-status=\"current\""));
    assert!(html.contains("data-kxed-active=\"true\""));
    assert!(html.contains("data-compare-role=\"target\""));
    assert!(html.contains("data-compare-role=\"base\""));
    assert!(html.contains("3 分钟前"));
    assert!(html.contains("prod"));
    assert!(html.contains("加载更多版本"));
    assert!(html.contains("data-livecell-click=\"$ver.more\""));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!html.contains("<script>alert(1)</script>"));
}

#[test]
fn empty_timeline_renders_localized_empty_state() {
    for (tag, expected) in [
        ("zh-CN", "还没有历史版本"),
        ("en", "No versions yet"),
        ("hi", "अभी तक कोई संस्करण नहीं"),
    ] {
        let locale = Locale::parse(tag).unwrap();
        let page = RenderCtx::new("ver", 0).with_locale(&locale, None);
        let html = page.render(VersionTimeline::make()).render_to_string();
        assert!(html.contains(expected), "{tag}: {html}");
    }
}

#[test]
fn version_banner_renders_readonly_notice_metadata_and_actions() {
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("banner", 0).with_locale(&zh, None);
    let html = page
        .render(
            VersionBanner::make("v10")
                .status(VersionStatus::Published)
                .author("bob")
                .created_at("2026-12-20T12:00:00Z")
                .return_action("$ver.return")
                .compare_action("$ver.compare")
                .compare_arguments(vec![json!("v10")])
                .rollback_action("$ver.rollback")
                .rollback_arguments(vec![json!("v10")]),
        )
        .render_to_string();

    assert!(html.contains("role=\"region\""));
    assert!(html.contains("data-version-banner=\"v10\""));
    assert!(html.contains("v10"));
    assert!(html.contains("bob"));
    assert!(html.contains("返回当前版本"));
    assert!(html.contains("与当前对比"));
    assert!(html.contains("回滚到此版本"));
    assert!(html.contains("data-livecell-click=\"$ver.rollback\""));
}

#[test]
fn version_compare_bar_renders_selectors_swap_and_stats() {
    let en = Locale::en();
    let page = RenderCtx::new("cmp", 0).with_locale(&en, None);
    let html = page
        .render(
            VersionCompareBar::make([
                VersionOption::new("v1", "v1").status(VersionStatus::Archived),
                VersionOption::new("v2", "v2").status(VersionStatus::Current),
            ])
            .base("v1")
            .target("v2")
            .swap_action("$ver.swap")
            .toggle_changes_action("$ver.toggle")
            .only_changes()
            .stats(DiffSummary {
                added: 3,
                changed: 2,
                removed: 1,
                unchanged: 4,
                redacted: 1,
            }),
        )
        .render_to_string();

    assert!(html.contains("data-version-select=\"base\""));
    assert!(html.contains("data-version-select=\"target\""));
    assert!(html.contains("data-livecell-click=\"$ver.swap\""));
    assert!(html.contains(icons::arrow_left_right().as_str()));
    assert!(html.contains("Show all"));
    assert!(html.contains("+3"));
    assert!(html.contains("~2"));
    assert!(html.contains("-1"));
    assert!(html.contains("Redacted 1"));
}

#[test]
fn all_six_version_statuses_translate_in_zh_en_and_hi() {
    let statuses = [
        VersionStatus::Current,
        VersionStatus::Published,
        VersionStatus::Draft,
        VersionStatus::Scheduled,
        VersionStatus::RolledBack,
        VersionStatus::Archived,
    ];
    for tag in ["zh-CN", "en", "hi"] {
        let locale = Locale::parse(tag).unwrap();
        let page = RenderCtx::new("st", 0).with_locale(&locale, None);
        for status in statuses {
            let text = status.localized_label(&page);
            assert!(
                !text.is_empty() && !text.starts_with("sdui-"),
                "{tag} {status:?}: {text}"
            );
        }
    }
}
