//! Action::slide_over() 侧滑抽屉渲染与含表单弹窗防误触关闭的单元测试。

use crate::sdui::actions::{Action, Modal};
use crate::sdui::fields::MoneyInput;
use crate::sdui::infolist::{Infolist, TextEntry};
use crate::sdui::{DrawerPlacement, OverlaySize, Schema, TextInput};

fn backdrop_tag(html: &str, class_marker: &str) -> String {
    let at = html
        .find(class_marker)
        .unwrap_or_else(|| panic!("missing {class_marker} in {html}"));
    let start = html[..at].rfind('<').unwrap();
    let end = at + html[at..].find('>').unwrap();
    html[start..=end].to_string()
}

#[test]
fn form_modal_disables_backdrop_close_by_default_while_confirmation_allows_it() {
    let form_html = Action::make("adjustFee")
        .label("调费")
        .modal_schema(Schema::new().component(
            MoneyInput::make("fee").currency(kxed_utils::money::Currency::from_static("CNY")),
        ))
        .render()
        .into_string();
    let form_backdrop = backdrop_tag(&form_html, "class=\"kxed-modal-backdrop\"");
    assert!(
        form_backdrop.contains("data-kxed-backdrop-close=\"false\""),
        "{form_backdrop}"
    );
    assert!(
        !form_backdrop.contains("x-on:click"),
        "form modal backdrop must not dismiss on click: {form_backdrop}"
    );
    assert!(
        form_html.contains("data-kxed-backdrop-close=\"false\""),
        "{form_html}"
    );
    crate::sdui::csp_subset::assert_csp_subset(&form_html);

    let confirm_html = Action::make("deleteOrder")
        .label("删除")
        .requires_confirmation()
        .render()
        .into_string();
    let confirm_backdrop = backdrop_tag(&confirm_html, "class=\"kxed-modal-backdrop\"");
    assert!(
        confirm_backdrop.contains("data-kxed-backdrop-close=\"true\""),
        "{confirm_backdrop}"
    );
    assert!(
        confirm_backdrop.contains("x-on:click=\"dismiss()\""),
        "{confirm_backdrop}"
    );
}

#[test]
fn readonly_modal_allows_backdrop_close_and_explicit_override_always_wins() {
    let readonly_html = Action::make("preview")
        .label("预览")
        .modal_schema(
            Schema::new().component(
                Infolist::make(serde_json::json!({"code": "ORD-001"}))
                    .entry(TextEntry::make("code").label("编号")),
            ),
        )
        .render()
        .into_string();
    let readonly_backdrop = backdrop_tag(&readonly_html, "class=\"kxed-modal-backdrop\"");
    assert!(
        readonly_backdrop.contains("data-kxed-backdrop-close=\"true\""),
        "{readonly_backdrop}"
    );
    assert!(
        readonly_backdrop.contains("x-on:click=\"dismiss()\""),
        "{readonly_backdrop}"
    );

    let force_allow = Action::make("editNote")
        .modal_schema(Schema::new().component(TextInput::make("note")))
        .close_on_backdrop_click_if(true)
        .render()
        .into_string();
    let allow_backdrop = backdrop_tag(&force_allow, "class=\"kxed-modal-backdrop\"");
    assert!(
        allow_backdrop.contains("data-kxed-backdrop-close=\"true\""),
        "{allow_backdrop}"
    );
    assert!(
        allow_backdrop.contains("x-on:click=\"dismiss()\""),
        "{allow_backdrop}"
    );

    let force_block = Action::make("confirmTransfer")
        .requires_confirmation()
        .close_on_backdrop_click_if(false)
        .render()
        .into_string();
    let block_backdrop = backdrop_tag(&force_block, "class=\"kxed-modal-backdrop\"");
    assert!(
        block_backdrop.contains("data-kxed-backdrop-close=\"false\""),
        "{block_backdrop}"
    );
    assert!(!block_backdrop.contains("x-on:click"), "{block_backdrop}");
}

#[test]
fn action_slide_over_reuses_drawer_supports_sizes_and_protects_form_backdrop() {
    let html = Action::make("editTier")
        .label("编辑阶梯")
        .slide_over()
        .modal_size(OverlaySize::Xl)
        .modal_heading("阶梯奖励配置")
        .modal_schema(Schema::new().component(TextInput::make("tier").live()))
        .render()
        .into_string();

    assert!(html.contains("data-kxed-slide-over=\"true\""), "{html}");
    assert!(html.contains("class=\"kxed-drawer\""), "{html}");
    assert!(html.contains("data-placement=\"end\""), "{html}");
    assert!(html.contains("data-kxed-overlay-size=\"xl\""), "{html}");
    assert!(
        html.contains("data-livecell-model=\"field:$modal:editTier.tier\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-backdrop-close=\"false\""),
        "{html}"
    );
    let drawer_backdrop = backdrop_tag(&html, "class=\"kxed-drawer-backdrop\"");
    assert!(
        !drawer_backdrop.contains("x-on:click"),
        "form slide_over backdrop must not close on click: {drawer_backdrop}"
    );
    crate::sdui::csp_subset::assert_csp_subset(&html);

    let narrow = Action::make("quickView")
        .modal(
            Modal::make("详情")
                .slide_over()
                .slide_over_placement(DrawerPlacement::Start)
                .size(OverlaySize::Sm),
        )
        .render()
        .into_string();
    assert!(narrow.contains("data-placement=\"start\""), "{narrow}");
    assert!(narrow.contains("data-kxed-overlay-size=\"sm\""), "{narrow}");
    assert!(
        narrow.contains("data-kxed-backdrop-close=\"true\""),
        "{narrow}"
    );
    let narrow_backdrop = backdrop_tag(&narrow, "class=\"kxed-drawer-backdrop\"");
    assert!(
        narrow_backdrop.contains("x-on:click=\"kxedSet(false)\""),
        "{narrow_backdrop}"
    );
}
