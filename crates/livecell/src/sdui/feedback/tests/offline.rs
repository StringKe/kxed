use super::attribute;
use crate::sdui::feedback::OfflineNotice;
use crate::sdui::schema::OFFLINE_ATTRIBUTE;

/// 断线提示条首屏隐藏、由 runtime 按 `data-livecell-offline` 显示，内容是打断播报的 warning Alert，样式随组件交付。
#[test]
fn the_offline_notice_starts_hidden_under_the_runtime_offline_state() {
    let (html, assets) = crate::RenderSsrExt::render_with_assets(&OfflineNotice::make());
    let wrapper = &html[..html.find('>').unwrap()];
    assert!(
        wrapper.contains("class=\"kxed-offline-notice\""),
        "{wrapper}"
    );
    assert!(wrapper.contains(OFFLINE_ATTRIBUTE), "{wrapper}");
    assert!(wrapper.contains(" hidden"), "{wrapper}");
    assert_eq!(attribute(wrapper, "aria-hidden"), Some("true"));
    assert_eq!(attribute(&html, "data-kind"), Some("warning"));
    assert!(html.contains("role=\"alert\""), "{html}");
    assert!(html.contains("kxed-alert-banner"), "{html}");
    assert!(html.contains("Connection to the server lost"), "{html}");
    assert!(assets.iter().any(|asset| matches!(
        asset,
        crate::sdui::ViewAsset::StyleSheet { href, .. } if href.ends_with("offline-notice.css")
    )));
}

/// 应用 ftl 里同名的 `sdui-offline` 条目替换内置文案，没写的 detail 仍取内置。
#[test]
fn the_offline_notice_default_copy_can_be_overridden_by_the_application_catalog() {
    use crate::sdui::i18n::catalog_builder;
    use crate::sdui::{ClosureCtx, Locale, RenderCtx, SchemaComponentExt};
    let app = catalog_builder()
        .unwrap()
        .override_sources(&[("en", "sdui-offline = Network lost")])
        .unwrap()
        .build();
    let en = Locale::en();
    let ctx =
        ClosureCtx::empty().with_page_language(RenderCtx::new("p", 0).with_locale(&en, Some(&app)));
    let html = OfflineNotice::make().render_schema_to_string(&ctx);
    assert!(html.contains(">Network lost<"), "{html}");
    assert!(!html.contains("Connection to the server lost"), "{html}");
    assert!(html.contains("Reconnecting automatically"), "{html}");
}

#[test]
fn the_offline_notice_copy_can_be_replaced() {
    let html = OfflineNotice::make()
        .title("Offline")
        .description("Changes will be sent when the connection returns.")
        .render_to_string();
    assert!(html.contains(">Offline<"), "{html}");
    assert!(html.contains("Changes will be sent when the connection returns."));
    assert!(!html.contains("Connection to the server lost"), "{html}");
}
