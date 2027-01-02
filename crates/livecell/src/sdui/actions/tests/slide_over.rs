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
fn form_modal_closes_on_backdrop_by_default_and_leaves_dirty_protection_to_the_browser() {
    let form_html = Action::make("adjustFee")
        .label("调费")
        .modal_schema(Schema::new().component(
            MoneyInput::make("fee").currency(kxed_utils::money::Currency::from_static("CNY")),
        ))
        .render_to_string();
    let form_backdrop = backdrop_tag(&form_html, "class=\"kxed-modal-backdrop\"");
    assert!(
        form_backdrop.contains("data-kxed-backdrop-close=\"\""),
        "an undeclared setting stays empty so the dirty guard decides: {form_backdrop}"
    );
    assert!(
        form_backdrop.contains("x-on:click=\"dismiss()\""),
        "{form_backdrop}"
    );
    crate::sdui::csp_subset::assert_csp_subset(&form_html);

    let confirm_html = Action::make("deleteOrder")
        .label("删除")
        .requires_confirmation()
        .render_to_string();
    let confirm_backdrop = backdrop_tag(&confirm_html, "class=\"kxed-modal-backdrop\"");
    assert!(
        confirm_backdrop.contains("data-kxed-backdrop-close=\"\""),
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
        .render_to_string();
    let readonly_backdrop = backdrop_tag(&readonly_html, "class=\"kxed-modal-backdrop\"");
    assert!(
        readonly_backdrop.contains("data-kxed-backdrop-close=\"\""),
        "{readonly_backdrop}"
    );
    assert!(
        readonly_backdrop.contains("x-on:click=\"dismiss()\""),
        "{readonly_backdrop}"
    );

    let force_allow = Action::make("editNote")
        .modal_schema(Schema::new().component(TextInput::make("note")))
        .close_on_backdrop_click_if(true)
        .render_to_string();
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
        .render_to_string();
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
        .render_to_string();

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
        .render_to_string();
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

#[test]
fn slide_over_forwards_icon_footer_hooks_modal_path_and_pins_validation_error() {
    use crate::hooks::{
        HookAmbient, OverlayHook, RenderHookRegistration, RenderHookRegistry, RenderHookRuntime,
    };
    use crate::sdui::{
        ClosureCtx, PreEscaped, RenderCtx, RenderOperation, SchemaComponentExt, Viewer,
    };

    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::view(
        OverlayHook::ModalFooterBefore,
        |_| "[footer-before]",
    ));
    registry.add(RenderHookRegistration::view(
        OverlayHook::ModalFooterAfter,
        |_| "[footer-after]",
    ));

    let action = Action::make("editTier")
        .key("tier-9")
        .label("编辑阶梯")
        .modal(
            Modal::make("阶梯配置")
                .slide_over()
                .icon(PreEscaped("<svg data-icon=\"tier\"></svg>".to_string()))
                .description("调整阶梯费率")
                .schema(Schema::new().columns(1).component(TextInput::make("tier")))
                .footer(Schema::new().view("[custom-footer]")),
        );

    let mut errors = std::collections::BTreeMap::new();
    errors.insert(
        "$modal:tier-9".to_string(),
        vec!["阶梯配置冲突".to_string()],
    );
    let state = serde_json::json!({});
    let viewer = Viewer::anonymous();
    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let render_ctx = RenderCtx::new("tiers", 1).with_hook_runtime(runtime);
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false)
        .with_render_ctx(&render_ctx);
    let html = action.render_schema_to_string(&ctx);

    assert!(
        !html.contains("class=\"kxed-modal-body\""),
        "must not nest kxed-modal-body inside drawer body: {html}"
    );
    assert!(
        html.contains("class=\"kxed-drawer-body\" style=\"--kxed-form-cols:1\""),
        "drawer body must inherit modal schema columns: {html}"
    );
    assert!(
        html.contains("<svg data-icon=\"tier\"></svg>"),
        "modal icon must render in drawer header: {html}"
    );
    assert!(
        html.contains("data-kxed-modal-path=\"$ui:modal:tier-9\"")
            && html.contains("data-livecell-model=\"field:$ui:modal:tier-9\""),
        "submit button and live state input must share the modal open path: {html}"
    );

    let header_end = html.find("</header>").expect("header end");
    let error_at = html
        .find("class=\"kxed-modal-error\"")
        .expect("validation error");
    let body_at = html
        .find("class=\"kxed-drawer-body\"")
        .expect("drawer body");
    assert!(
        header_end < error_at && error_at < body_at,
        "validation error must be pinned above drawer body: {html}"
    );

    let footer_before = html.find("[footer-before]").expect("ModalFooterBefore");
    let custom_footer = html.find("[custom-footer]").expect("modal.footer");
    let submit_at = html
        .find("data-livecell-validate=\"true\"")
        .expect("submit button");
    let footer_after = html.find("[footer-after]").expect("ModalFooterAfter");
    assert!(
        footer_before < custom_footer && custom_footer < submit_at && submit_at < footer_after,
        "footer hooks and custom footer must wrap slide_over buttons: {html}"
    );
}
