use super::attribute;
use crate::overlay::{OverlayPlacement, Popconfirm};
use crate::Color;
use serde_json::json;

fn delete_row(id: u64) -> Popconfirm {
    Popconfirm::make("deleteOrder")
        .label("Delete")
        .key(format!("delete-{id}"))
        .arguments([json!(id)])
        .title("Delete this order?")
        .description("This cannot be undone")
        .confirm_label("Delete")
        .cancel_label("Keep")
}

/// 触发按钮不带任何 wire 属性，唯一的结构化 call 挂在面板里的确认按钮上：
/// 点开浮层不会执行动作，只有确认才会发出 `deleteOrder`。
#[test]
fn action_is_only_bound_to_the_confirm_button_inside_the_panel() {
    let html = delete_row(42).render().into_string();
    assert_eq!(html.matches("data-livecell-click=").count(), 1, "{html}");
    let panel = html
        .find("role=\"alertdialog\"")
        .expect("confirmation panel");
    let call = html
        .find("data-livecell-click=\"deleteOrder\"")
        .expect("confirm call");
    assert!(call > panel, "the call must live inside the panel");
    let trigger_start = html.find("<button").expect("trigger button");
    let trigger_end = html.find("</button>").expect("trigger button");
    assert!(trigger_end < panel);
    assert!(
        !html[trigger_start..trigger_end].contains("data-livecell"),
        "trigger carries no wire attribute: {html}"
    );
    assert_eq!(
        attribute(&html[panel..], "data-livecell-params"),
        Some("[42]")
    );
    let confirm = &html[call..];
    assert!(confirm.contains(">Delete</button>"));
    assert!(html.contains("kxed-color-danger"));
}

#[test]
fn panel_is_an_accessible_alertdialog_that_returns_focus_to_its_trigger() {
    let html = delete_row(7)
        .placement(OverlayPlacement::Bottom)
        .render()
        .into_string();
    assert!(html.contains("x-data=\"{open:false}\""));
    assert!(html.contains("data-livecell-key=\"popconfirm:delete-7\""));
    assert!(html.contains("aria-haspopup=\"dialog\""));
    assert!(html.contains("aria-controls=\"kxed-popconfirm-delete-7\""));
    assert!(html.contains("id=\"kxed-popconfirm-delete-7\""));
    assert!(html.contains("x-bind:aria-expanded="));
    assert_eq!(
        attribute(&html, "aria-labelledby"),
        Some("kxed-popconfirm-delete-7-title")
    );
    assert!(html.contains("<p id=\"kxed-popconfirm-delete-7-title\" class=\"kxed-popconfirm-title\">Delete this order?</p>"));
    assert_eq!(
        attribute(&html, "aria-describedby"),
        Some("kxed-popconfirm-delete-7-description")
    );
    assert!(html.contains("data-placement=\"bottom\""));
    assert!(html.contains("x-show=\"open\""));
    assert!(html.contains("x-on:keydown.tab="));
    assert!(html.contains("x-on:keydown.escape=\"if (open) { $event.stopPropagation(); open=false; $refs.kxedPopconfirmTrigger?.focus() }\""));
    assert!(html.contains("$refs.kxedPopconfirmCancel?.focus()"));
    assert!(html.contains("x-ref=\"kxedPopconfirmCancel\""));
    assert!(html.contains(">Keep</button>"));
    let cancel = html
        .find("x-ref=\"kxedPopconfirmCancel\"")
        .expect("cancel button");
    let tag_start = html[..cancel].rfind("<button").expect("cancel tag");
    let tag_end = tag_start + html[tag_start..].find('>').expect("cancel tag end");
    let cancel_tag = &html[tag_start..tag_end];
    assert!(
        cancel_tag.contains("kxed-color-default") && cancel_tag.contains("kxed-button-outlined"),
        "neutral cancel: {cancel_tag}"
    );
}

#[test]
fn clicking_outside_returns_focus_to_the_trigger_unless_another_control_took_it() {
    let html = delete_row(3).render().into_string();
    let outside = attribute(&html, "x-on:click.outside").expect("outside handler");
    assert!(outside.starts_with("if (open) { open=false;"), "{outside}");
    assert!(outside.contains("at===document.body"), "{outside}");
    assert!(
        outside.contains("$refs.kxedPopconfirmPanel?.contains(at)"),
        "{outside}"
    );
    assert!(
        outside.ends_with("$refs.kxedPopconfirmTrigger?.focus() }"),
        "{outside}"
    );
}

/// 面板在匹配动作的校验通过的完成事件上才收起，失败时保留，与 Modal 一致。
#[test]
fn panel_closes_only_after_the_matching_action_completes_successfully() {
    let html = delete_row(1).render().into_string();
    assert!(html.contains("x-on:kxed:message-completed.dot.window=\"if (open &amp;&amp; $event.detail.target === &quot;deleteOrder&quot; &amp;&amp; $event.detail.valid)"), "{html}");
}

#[test]
fn authorization_hides_the_whole_popconfirm_and_primary_confirmation_is_supported() {
    assert!(delete_row(1).authorize(false).render().as_str().is_empty());
    let html = Popconfirm::make("publish")
        .confirm_color(Color::Primary)
        .render()
        .into_string();
    assert!(
        html.contains(">publish</button>"),
        "trigger label defaults to the action name: {html}"
    );
    assert!(html.contains("data-livecell-key=\"popconfirm:publish\""));
    assert!(html.contains("kxed-color-primary"));
    assert!(!html.contains("aria-describedby"));
}
