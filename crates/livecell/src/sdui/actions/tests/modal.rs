use crate::sdui::actions::{modal_field, modal_scope, Action, Modal, MODAL_FIELD_ROOT};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    Color, OverlaySize, RenderOperation, Schema, SchemaComponent, TextInput, Viewer,
};

fn reason_modal(heading: &str) -> Modal {
    Modal::make(heading).schema(Schema::new().component(TextInput::make("reason").live()))
}

#[test]
fn modal_form_state_lives_in_its_own_namespace() {
    let first = Action::make("deleteUser")
        .modal(reason_modal("Delete user"))
        .render()
        .into_string();
    assert!(first.contains("data-livecell-model=\"field:$modal:deleteUser.reason\""));
    assert!(!first.contains("data-livecell-model=\"field:reason\""));

    let second = Action::make("archiveUser")
        .key("archive-42")
        .modal(reason_modal("Archive user"))
        .render()
        .into_string();
    assert!(second.contains("data-livecell-model=\"field:$modal:archive-42.reason\""));

    assert_eq!(MODAL_FIELD_ROOT, "$modal");
    assert_eq!(modal_scope("deleteUser"), "$modal:deleteUser");
    assert_eq!(
        modal_field("deleteUser", "reason"),
        "$modal:deleteUser.reason"
    );
    let dotted = modal_field("a.b", "reason");
    assert_eq!(
        dotted.split('.').count(),
        2,
        "key must stay inside one path segment"
    );
    assert!(dotted.ends_with(".reason"));
}

#[test]
fn modal_is_a_keyboard_reachable_dialog() {
    let html = Action::make("deleteUser")
        .label("Delete")
        .modal(reason_modal("Delete user").description("This cannot be undone"))
        .render()
        .into_string();
    assert!(html.contains(
        "x-data=\"kxedDisclosure({trigger: &#39;kxedActionTrigger&#39;, panel: &#39;kxedModalPanel&#39;})\""
    ));
    assert!(html.contains("data-livecell-key=\"action:deleteUser\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("role=\"dialog\""));
    assert!(html.contains("aria-modal=\"true\""));
    assert!(html.contains("id=\"kxed-modal-deleteUser-heading\""));
    assert!(html.contains("aria-labelledby=\"kxed-modal-deleteUser-heading\""));
    assert!(html.contains("aria-describedby=\"kxed-modal-deleteUser-description\""));
    assert!(html.contains("id=\"kxed-modal-deleteUser-description\""));
    assert!(html.contains("tabindex=\"-1\""));
    assert!(html.contains("x-ref=\"kxedModalPanel\""));
    assert!(html.contains("x-on:keydown.tab=\"trap($event)\""));
    assert!(html.contains("class=\"kxed-modal-close kxed-close-button\""));
    assert!(html.contains("aria-label=\"Close\""));
    assert!(html.contains("x-on:keydown.escape.window=\"escape($event)\""));
    assert!(html.contains("x-on:click=\"show(&#39;panel&#39;)\""));
    assert!(html.contains("x-on:click=\"dismiss()\""));
    assert!(html.contains("x-ref=\"kxedActionTrigger\""));
    assert!(html.contains("data-livecell-click=\"deleteUser\""));
    assert!(html.contains(
        "x-on:kxed:message-completed.dot.window=\"completed($event, &quot;deleteUser&quot;)\""
    ));
    assert!(html.contains("kxed-modal-header"));
    assert!(html.contains("kxed-modal-footer"));
}

#[test]
fn modal_width_shares_the_overlay_ladder_and_animates_in_and_out() {
    let default = Action::make("purge")
        .modal(Modal::make("Purge"))
        .render()
        .into_string();
    assert!(
        !default.contains("data-kxed-overlay-size"),
        "md is the default width"
    );
    for (name, class) in [
        ("enter", "kxed-modal-enter"),
        ("enter-start", "kxed-modal-hidden"),
        ("leave", "kxed-modal-leave"),
        ("leave-end", "kxed-modal-hidden"),
    ] {
        assert!(
            default.contains(&format!("x-transition:{name}=\"{class}\"")),
            "{default}"
        );
    }
    crate::sdui::csp_subset::assert_csp_subset(&default);
    for (size, token) in [
        (OverlaySize::Sm, "sm"),
        (OverlaySize::Lg, "lg"),
        (OverlaySize::Xl, "xl"),
    ] {
        let html = Action::make("purge")
            .modal(Modal::make("Purge").size(size))
            .render()
            .into_string();
        let root = &html[html.find("class=\"kxed-modal\"").expect("modal root")..];
        let root = &root[..root.find('>').unwrap()];
        assert!(
            root.contains(&format!("data-kxed-overlay-size=\"{token}\"")),
            "{root}"
        );
        assert!(!root.contains("data-kxed-size"), "{root}");
    }
}

#[test]
fn close_button_and_escape_are_independently_switchable() {
    let bare = Action::make("purge")
        .modal(
            Modal::make("Purge")
                .without_close_button()
                .without_close_on_escape(),
        )
        .render()
        .into_string();
    assert!(!bare.contains("kxed-modal-close"));
    assert!(!bare.contains("x-on:keydown.escape.window="));
    assert!(bare.contains("kxed-modal-header"));
}

#[test]
fn confirmation_shorthands_configure_a_single_modal() {
    let html = Action::make("purge")
        .label("Purge")
        .requires_confirmation()
        .modal_heading("Purge everything")
        .modal_description("All records are removed.")
        .modal_submit_label("Purge now")
        .modal_cancel_label("Keep")
        .modal_color(Color::Danger)
        .render()
        .into_string();
    assert_eq!(html.matches("role=\"dialog\"").count(), 1);
    assert!(html.contains("Purge everything"));
    assert!(html.contains("All records are removed."));
    assert!(html.contains(">Purge now<"));
    assert!(html.contains(">Keep<"));
    assert!(html.contains("kxed-color-danger"));
    let cancel = html
        .split("<button")
        .find(|button| button.contains(">Keep<"))
        .expect("cancel button");
    assert!(cancel.contains("kxed-color-default") && cancel.contains("kxed-button-outlined"));
    let submit = html
        .split("<button")
        .find(|button| button.contains(">Purge now<"))
        .expect("submit button");
    assert!(submit.contains("kxed-color-danger") && !submit.contains("kxed-button-outlined"));
}

#[test]
fn two_modals_with_the_same_field_name_read_two_different_store_entries() {
    let errors = std::collections::BTreeMap::new();
    let state = serde_json::json!({
        "reason": "page level",
        "$modal:deleteUser": {"reason": "spam"},
        "$modal:archiveUser": {"reason": "stale"},
    });
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);

    let delete = Action::make("deleteUser")
        .modal(reason_modal("Delete user"))
        .render_schema(&ctx)
        .into_string();
    let archive = Action::make("archiveUser")
        .modal(reason_modal("Archive user"))
        .render_schema(&ctx)
        .into_string();

    assert!(delete.contains("value=\"spam\""), "{delete}");
    assert!(!delete.contains("stale"), "{delete}");
    assert!(!delete.contains("page level"), "{delete}");
    assert!(archive.contains("value=\"stale\""), "{archive}");
    assert!(!archive.contains("spam"), "{archive}");

    // 页面级同名字段读自己的顶层键，不被任何 modal 的输入污染。
    let page = TextInput::make("reason")
        .live()
        .render_schema(&ctx)
        .into_string();
    assert!(page.contains("value=\"page level\""), "{page}");
    assert!(
        page.contains("data-livecell-model=\"field:reason\""),
        "{page}"
    );
}

#[test]
fn row_modal_reads_page_store_and_does_not_fall_back_to_record_fields() {
    let errors = std::collections::BTreeMap::new();
    let state = serde_json::json!({"reason": "page secret", "$modal:archive-1": {"reason": "typed reason"}});
    let record = serde_json::json!({"id": 1, "reason": "record secret"});
    let viewer = Viewer::anonymous();
    let context = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false);
    let row = context.for_record(&record);
    let action = Action::make("archive")
        .key("archive-1")
        .modal(reason_modal("Archive"));
    let html = action.render_schema(&row).into_string();
    assert!(html.contains("value=\"typed reason\""));
    assert!(!html.contains("secret"));
    let empty = action.key("archive-2").render_schema(&row).into_string();
    assert!(!empty.contains("secret"));
    assert!(!empty.contains("typed reason"));
}

#[test]
fn modal_heading_ids_do_not_collapse_distinct_record_keys() {
    let html = ["rename:a.b", "rename:a-b", "rename:a/b", "rename:a%2Fb"].map(|key| {
        Action::make("rename")
            .key(key)
            .modal(reason_modal("Rename"))
            .render()
            .into_string()
    });
    let ids: std::collections::BTreeSet<_> = html
        .iter()
        .map(|html| {
            let id = html
                .split("aria-labelledby=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            assert!(html.contains(&format!("id=\"{id}\"")));
            id
        })
        .collect();
    assert_eq!(ids.len(), html.len());
}

/// 只写 `modal_schema` 的表单对话框以按钮文字作标题，纯确认框才用「执行这个操作？」，写了标题时总按写的。
#[test]
fn a_form_modal_without_a_heading_is_titled_by_the_action_label() {
    let form = || Schema::new().component(TextInput::make("format"));
    let heading = |action: Action, locale: &str| {
        let locale = crate::sdui::i18n::Locale::parse(locale).unwrap();
        let page = crate::sdui::RenderCtx::new("p", 0).with_locale(&locale, None);
        let html = action
            .render_with_context(&ClosureCtx::empty().with_page_language(page))
            .into_string();
        let title = html
            .split("class=\"kxed-modal-heading\"")
            .nth(1)
            .unwrap_or_default();
        title[title.find('>').map_or(0, |at| at + 1)..]
            .split("</h2>")
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let export = || Action::make("export").label("导出");
    assert_eq!(heading(export().modal_schema(form()), "zh-CN"), "导出");
    assert_eq!(
        heading(
            export().modal_description("CSV").modal_schema(form()),
            "zh-CN"
        ),
        "导出"
    );
    assert_eq!(
        heading(export().requires_confirmation(), "zh-CN"),
        "执行这个操作？"
    );
    assert_eq!(
        heading(export().requires_confirmation(), "en"),
        "Proceed with this action?"
    );
    assert_eq!(
        heading(
            export().modal_schema(form()).modal_heading("导出订单"),
            "zh-CN"
        ),
        "导出订单"
    );
    assert_eq!(
        heading(
            export().modal(Modal::make("导出订单").schema(form())),
            "zh-CN"
        ),
        "导出订单"
    );
}
