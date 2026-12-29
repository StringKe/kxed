use crate::sdui::actions::modal_testing::render_open;
use crate::sdui::actions::{Action, MODAL_FIELD_ROOT, Modal, modal_field, modal_scope};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    Color, OverlaySize, RenderOperation, Schema, SchemaComponentExt, TextInput, Viewer,
};

fn reason_modal(heading: &str) -> Modal {
    Modal::make(heading).schema(Schema::new().component(TextInput::make("reason").live()))
}

#[test]
fn modal_form_state_lives_in_its_own_namespace() {
    let first = render_open(
        &Action::make("deleteUser").modal(reason_modal("Delete user")),
        &["deleteUser"],
    );
    assert!(first.contains("data-livecell-model=\"field:$modal:deleteUser.reason\""));
    assert!(!first.contains("data-livecell-model=\"field:reason\""));

    let second = render_open(
        &Action::make("archiveUser")
            .key("archive-42")
            .modal(reason_modal("Archive user")),
        &["archive-42"],
    );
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
    let html = render_open(
        &Action::make("deleteUser")
            .label("Delete")
            .modal(reason_modal("Delete user").description("This cannot be undone")),
        &["deleteUser"],
    );
    // 键顺序随 serde_json 的 preserve_order feature 变化，逐项断言。
    assert!(html.contains("x-data=\"kxedDisclosure({"), "{html}");
    for entry in [
        "&quot;open&quot;:true",
        "&quot;path&quot;:&quot;$ui:modal:deleteUser&quot;",
        "data-kxed-modal-path=\"$ui:modal:deleteUser\"",
        "&quot;trigger&quot;:&quot;kxedActionTrigger&quot;",
    ] {
        assert!(html.contains(entry), "{entry}: {html}");
    }
    assert!(html.contains("data-livecell-key=\"action:deleteUser\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("role=\"dialog\""));
    assert!(html.contains("aria-modal=\"true\""));
    assert!(html.contains("id=\"kxed-modal-deleteUser-heading\""));
    assert!(html.contains("aria-labelledby=\"kxed-modal-deleteUser-heading\""));
    assert!(html.contains("aria-describedby=\"kxed-modal-deleteUser-description\""));
    assert!(html.contains("id=\"kxed-modal-deleteUser-description\""));
    assert!(html.contains("tabindex=\"-1\""));
    assert!(html.contains("x-init=\"panelReady()\""));
    assert!(html.contains("x-on:keydown.tab=\"trap($event)\""));
    assert!(html.contains("class=\"kxed-close-button kxed-modal-close\""));
    assert!(html.contains("aria-label=\"Close\""));
    assert!(html.contains("x-on:keydown.escape.window=\"escape($event)\""));
    assert!(html.contains("x-on:click=\"show(&#39;entry&#39;)\""));
    assert!(html.contains("aria-haspopup=\"dialog\""));
    assert!(html.contains("x-bind:aria-expanded=\"open ? &#39;true&#39; : &#39;false&#39;\""));
    assert!(html.contains("x-on:click=\"dismiss()\""));
    assert!(html.contains("x-ref=\"kxedActionTrigger\""));
    assert!(html.contains("data-livecell-click=\"deleteUser\""));
    assert!(html.contains(
        "x-on:kxed:message-completed.dot.window=\"completed($event, &quot;deleteUser&quot;)\""
    ));
    assert!(html.contains("kxed-modal-header") && html.contains("kxed-modal-footer"));
}

/// 关着的弹窗只有开合 input 与遮罩外壳，面板与表单要等 store 记为打开后的那次重绘才出现。
#[test]
fn a_closed_modal_mounts_no_panel_until_the_store_opens_it() {
    let action = Action::make("deleteUser")
        .key("delete:7")
        .modal(reason_modal("Delete user"));
    let closed = action.render_to_string();
    assert!(closed.contains("class=\"kxed-modal\""), "{closed}");
    assert!(
        closed.contains("x-bind:data-kxed-open=\"open\""),
        "{closed}"
    );
    assert!(closed.contains("class=\"kxed-modal-backdrop\""), "{closed}");
    assert!(
        closed.contains("data-livecell-model=\"field:$ui:modal:delete%3A7\""),
        "{closed}"
    );
    assert!(closed.contains("value=\"false\""), "{closed}");
    for absent in [
        "kxed-modal-panel",
        "role=\"dialog\"",
        "$modal:delete",
        "data-livecell-click",
    ] {
        assert!(!closed.contains(absent), "{absent}: {closed}");
    }
    let open = render_open(&action, &["delete:7"]);
    assert!(open.contains("value=\"true\""), "{open}");
    assert_eq!(open.matches("class=\"kxed-modal-panel\"").count(), 1);
    assert!(open.contains("data-livecell-model=\"field:$modal:delete%3A7.reason\""));
    assert!(open.contains("data-livecell-click=\"deleteUser\""));
    assert!(
        render_open(&action, &["delete:8"])
            .find("kxed-modal-panel")
            .is_none()
    );
}

#[test]
fn modal_width_shares_the_overlay_ladder_and_animates_in_and_out() {
    let default = Action::make("purge")
        .modal(Modal::make("Purge"))
        .render_to_string();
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
            .render_to_string();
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
    let bare = render_open(
        &Action::make("purge").modal(
            Modal::make("Purge")
                .without_close_button()
                .without_close_on_escape(),
        ),
        &["purge"],
    );
    assert!(!bare.contains("kxed-modal-close"));
    assert!(!bare.contains("x-on:keydown.escape.window="));
    assert!(bare.contains("data-kxed-escape-close=\"false\""));
    assert!(bare.contains("kxed-modal-header"));
}

#[test]
fn confirmation_shorthands_configure_a_single_modal() {
    let html = render_open(
        &Action::make("purge")
            .label("Purge")
            .requires_confirmation()
            .modal_heading("Purge everything")
            .modal_description("All records are removed.")
            .modal_submit_label("Purge now")
            .modal_cancel_label("Keep")
            .modal_color(Color::Danger),
        &["purge"],
    );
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
    assert!(cancel.contains("kxed-button-default"));
    let submit = html
        .split("<button")
        .find(|button| button.contains(">Purge now<"))
        .expect("submit button");
    assert!(submit.contains("kxed-color-danger kxed-button-filled"));
}

#[test]
fn two_modals_with_the_same_field_name_read_two_different_store_entries() {
    let errors = std::collections::BTreeMap::new();
    let state = serde_json::json!({
        "reason": "page level",
        "$modal:deleteUser": {"reason": "spam"},
        "$modal:archiveUser": {"reason": "stale"},
        "$ui:modal:deleteUser": true,
        "$ui:modal:archiveUser": true,
    });
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);

    let delete = Action::make("deleteUser")
        .modal(reason_modal("Delete user"))
        .render_schema_to_string(&ctx);
    let archive = Action::make("archiveUser")
        .modal(reason_modal("Archive user"))
        .render_schema_to_string(&ctx);

    assert!(delete.contains("value=\"spam\""), "{delete}");
    assert!(!delete.contains("stale"), "{delete}");
    assert!(!delete.contains("page level"), "{delete}");
    assert!(archive.contains("value=\"stale\""), "{archive}");
    assert!(!archive.contains("spam"), "{archive}");

    // 页面级同名字段读自己的顶层键，不被任何 modal 的输入污染。
    let page = TextInput::make("reason")
        .live()
        .render_schema_to_string(&ctx);
    assert!(page.contains("value=\"page level\""), "{page}");
    assert!(
        page.contains("data-livecell-model=\"field:reason\""),
        "{page}"
    );
}

#[test]
fn row_modal_reads_page_store_and_does_not_fall_back_to_record_fields() {
    let errors = std::collections::BTreeMap::new();
    let state = serde_json::json!({
        "reason": "page secret",
        "$modal:archive-1": {"reason": "typed reason"},
        "$ui:modal:archive-1": true,
        "$ui:modal:archive-2": true,
    });
    let record = serde_json::json!({"id": 1, "reason": "record secret"});
    let viewer = Viewer::anonymous();
    let context = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Event, false);
    let row = context.for_record(&record);
    let action = Action::make("archive")
        .key("archive-1")
        .modal(reason_modal("Archive"));
    let html = action.render_schema_to_string(&row);
    assert!(html.contains("value=\"typed reason\""));
    assert!(!html.contains("secret"));
    let empty = action.key("archive-2").render_schema_to_string(&row);
    assert!(empty.contains("kxed-modal-panel"), "{empty}");
    assert!(!empty.contains("secret"));
    assert!(!empty.contains("typed reason"));
}

#[test]
fn modal_heading_ids_do_not_collapse_distinct_record_keys() {
    let keys = ["rename:a.b", "rename:a-b", "rename:a/b", "rename:a%2Fb"];
    let html = keys.map(|key| {
        render_open(
            &Action::make("rename")
                .key(key)
                .modal(reason_modal("Rename")),
            &keys,
        )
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
        let errors = std::collections::BTreeMap::new();
        let state = crate::sdui::actions::modal_testing::open_state(&["export"]);
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
        let html = action.render_schema_to_string(&ctx.with_page_language(page));
        let title = html
            .split("class=\"kxed-modal-heading\"")
            .nth(1)
            .unwrap_or_default();
        let inner = title[title.find('>').map_or(0, |at| at + 1)..]
            .split("</h2>")
            .next()
            .unwrap_or_default();
        inner
            .strip_prefix("<!--kx:t-->")
            .and_then(|s| s.strip_suffix("<!--/kx:t-->"))
            .unwrap_or(inner)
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

#[test]
fn modal_fill_from_record_falls_back_until_store_overrides() {
    let errors = std::collections::BTreeMap::new();
    let record = serde_json::json!({"id": 1, "reason": "from record"});
    let empty_store = crate::sdui::actions::modal_testing::open_state(&["edit-1"]);
    let viewer = Viewer::anonymous();
    let modal = Modal::make("Edit")
        .fill_from_record()
        .schema(Schema::new().component(TextInput::make("reason").live()));
    let action = Action::make("edit").key("edit-1").modal(modal.clone());

    let base_empty = ClosureCtx::for_render(
        &errors,
        &empty_store,
        &viewer,
        RenderOperation::Direct,
        false,
    );
    let ctx_empty = base_empty.for_record(&record);
    let html_prefilled = action.render_schema_to_string(&ctx_empty);
    assert!(
        html_prefilled.contains("value=\"from record\""),
        "{html_prefilled}"
    );

    let slide_html = Action::make("edit")
        .key("edit-1")
        .modal(modal.slide_over())
        .render_schema_to_string(&ctx_empty);
    assert!(slide_html.contains("value=\"from record\""), "{slide_html}");

    let edited_store =
        serde_json::json!({"$modal:edit-1": {"reason": "from store"}, "$ui:modal:edit-1": true});
    let base_edited = ClosureCtx::for_render(
        &errors,
        &edited_store,
        &viewer,
        RenderOperation::Event,
        false,
    );
    let ctx_edited = base_edited.for_record(&record);
    let html_edited = action.render_schema_to_string(&ctx_edited);
    assert!(
        html_edited.contains("value=\"from store\""),
        "{html_edited}"
    );
    assert!(!html_edited.contains("from record"), "{html_edited}");
}
