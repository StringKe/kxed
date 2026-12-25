use super::attribute;
use crate::sdui::Color;
use crate::sdui::overlay::{OverlayPlacement, Popconfirm};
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

#[test]
fn width_lands_on_the_panel_and_rejects_unsafe_lengths() {
    let html = delete_row(1).width("20rem").render_to_string();
    assert!(html.contains("style=\"width:20rem;min-width:0\""), "{html}");
    let bad = delete_row(1).width("1px;color:red").render_to_string();
    assert!(!bad.contains("width:1px"), "{bad}");
    assert!(!delete_row(1).render_to_string().contains("min-width:0"));
}

/// 触发按钮不带任何 wire 属性，唯一的结构化 call 挂在面板里的确认按钮上：点开浮层不会执行动作，只有确认才会发出 `deleteOrder`。
#[test]
fn action_is_only_bound_to_the_confirm_button_inside_the_panel() {
    let html = delete_row(42).render_to_string();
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
    assert!(confirm.contains("<!--kx:t-->Delete<!--/kx:t--></button>"));
    assert!(html.contains("kxed-color-danger"));
}

#[test]
fn panel_is_an_accessible_alertdialog_that_returns_focus_to_its_trigger() {
    let html = delete_row(7)
        .placement(OverlayPlacement::Bottom)
        .render_to_string();
    assert!(html.contains(
        "x-data=\"kxedDisclosure({trigger: &#39;kxedPopconfirmTrigger&#39;, panel: &#39;kxedPopconfirmPanel&#39;})\""
    ));
    assert!(html.contains("data-livecell-key=\"popconfirm:delete-7\""));
    assert!(html.contains("aria-haspopup=\"dialog\""));
    assert!(html.contains("aria-controls=\"kxed-popconfirm-delete-7\""));
    assert!(html.contains("id=\"kxed-popconfirm-delete-7\""));
    assert!(html.contains("x-bind:aria-expanded="));
    assert_eq!(
        attribute(&html, "aria-labelledby"),
        Some("kxed-popconfirm-delete-7-title")
    );
    assert!(
        html.contains("<p id=\"kxed-popconfirm-delete-7-title\" class=\"kxed-popconfirm-title\"")
    );
    assert!(html.contains("><!--kx:t-->Delete this order?<!--/kx:t--></p>"));
    assert_eq!(
        attribute(&html, "aria-describedby"),
        Some("kxed-popconfirm-delete-7-description")
    );
    assert!(html.contains("data-placement=\"bottom\""));
    assert!(html.contains("x-show=\"open\""));
    assert!(html.contains("x-on:keydown.tab=\"trap($event)\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("x-on:keydown.escape=\"escape($event)\""));
    assert!(html.contains("x-on:click=\"toggle(&#39;kxedPopconfirmCancel&#39;)\""));
    assert!(html.contains("x-ref=\"kxedPopconfirmCancel\""));
    assert!(html.contains("<!--kx:t-->Keep<!--/kx:t--></button>"));
    let cancel = html
        .find("x-ref=\"kxedPopconfirmCancel\"")
        .expect("cancel button");
    let tag_start = html[..cancel].rfind("<button").expect("cancel tag");
    let tag_end = tag_start + html[tag_start..].find('>').expect("cancel tag end");
    let cancel_tag = &html[tag_start..tag_end];
    assert!(
        cancel_tag.contains("kxed-button-default"),
        "neutral cancel: {cancel_tag}"
    );
}

#[test]
fn clicking_outside_returns_focus_to_the_trigger_unless_another_control_took_it() {
    let html = delete_row(3).render_to_string();
    assert_eq!(attribute(&html, "x-on:click.outside"), Some("release()"));
}

/// 面板在匹配动作的校验通过的完成事件上才收起，失败时保留，与 Modal 一致。
#[test]
fn panel_closes_only_after_the_matching_action_completes_successfully() {
    let html = delete_row(1).render_to_string();
    assert!(
        html.contains(
            "x-on:kxed:message-completed.dot.window=\"completed($event, &quot;deleteOrder&quot;)\""
        ),
        "{html}"
    );
}

#[test]
fn authorization_hides_the_whole_popconfirm_and_primary_confirmation_is_supported() {
    assert!(delete_row(1).authorize(false).render_to_string().is_empty());
    let html = Popconfirm::make("publish")
        .confirm_color(Color::Primary)
        .render_to_string();
    assert!(
        html.contains("<!--kx:t-->publish<!--/kx:t--></button>"),
        "trigger label defaults to the action name: {html}"
    );
    assert!(html.contains("data-livecell-key=\"popconfirm:publish\""));
    assert!(html.contains("kxed-color-primary"));
    assert!(!html.contains("aria-describedby"));
}
