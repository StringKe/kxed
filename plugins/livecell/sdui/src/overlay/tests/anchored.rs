use super::attribute;
use crate::overlay::{Affix, AffixPosition, HoverCard, OverlayPlacement, Popover, Tooltip};
use crate::{Button, Html, Link, Schema, TextInput};
use std::time::Duration;

#[test]
fn popover_renders_prerendered_content_in_a_non_modal_dialog() {
    let html = Popover::make("Filters")
        .heading("Filter orders")
        .placement(OverlayPlacement::End)
        .schema(Schema::new().component(TextInput::make("status")))
        .render()
        .into_string();
    assert!(html.contains("data-livecell-key=\"popover:Filters\""));
    assert!(html.contains("aria-haspopup=\"dialog\""));
    assert!(html.contains("aria-controls=\"kxed-popover-Filters\""));
    assert!(html.contains("id=\"kxed-popover-Filters\""));
    assert!(html.contains("role=\"dialog\""));
    assert!(!html.contains("aria-modal"));
    assert_eq!(
        attribute(&html, "aria-labelledby"),
        Some("kxed-popover-Filters-heading")
    );
    assert!(html.contains("data-placement=\"end\""));
    assert!(
        html.contains("name=\"status\""),
        "content is rendered on the server: {html}"
    );
    assert!(html.contains(
        "x-data=\"kxedDisclosure({trigger: &#39;kxedPopoverTrigger&#39;, panel: &#39;kxedPopoverPanel&#39;})\""
    ));
    assert!(html.contains("x-on:click.outside=\"close()\""));
    assert!(html.contains("x-on:focusout=\"focusOut($event)\""));
    assert!(html.contains("x-on:keydown.escape=\"escape($event)\""));
    assert!(html.contains("x-on:click=\"toggle(&#39;first&#39;)\""));
    for (name, class) in [
        ("enter", "kxed-motion-zoom-enter"),
        ("enter-start", "kxed-motion-zoom-enter-start"),
        ("leave", "kxed-motion-zoom-leave"),
        ("leave-end", "kxed-motion-zoom-leave-end"),
    ] {
        assert!(
            html.contains(&format!("x-transition:{name}=\"{class}\"")),
            "{html}"
        );
    }
    crate::csp_subset::assert_csp_subset(&html);
    let unnamed = Popover::make("More").render().into_string();
    assert_eq!(
        attribute(
            &unnamed[unnamed.find("role=\"dialog\"").unwrap()..],
            "aria-label"
        ),
        Some("More")
    );
}

#[test]
fn hover_card_opens_on_hover_with_delays_and_on_keyboard_focus() {
    let html = HoverCard::make("author-7", Link::make("Ada", "/users/7").render())
        .label("Ada Lovelace")
        .open_delay(Duration::from_millis(400))
        .close_delay(Duration::from_millis(100))
        .schema(Schema::new().html(Html::text("Mathematician")))
        .render()
        .into_string();
    assert!(html.contains("data-livecell-key=\"hover-card:author-7\""));
    assert!(html.contains("x-data=\"kxedHover({openDelay: 400, closeDelay: 100})\""));
    assert!(html.contains("x-on:mouseenter=\"enter()\""));
    assert!(html.contains("x-on:mouseleave=\"leave()\""));
    assert!(html.contains("x-on:focusin=\"focusIn()\""));
    assert!(html.contains("x-on:keydown.escape=\"escape($event)\""));
    crate::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("id=\"kxed-hover-card-author-7\""));
    assert!(html.contains("aria-label=\"Ada Lovelace\""));
    assert!(html.contains("Mathematician"));
    assert!(html.contains("href=\"/users/7\""));
    assert!(html.contains("x-transition:leave=\"kxed-motion-zoom-leave\""));
    let default = HoverCard::make("author-8", Html::text("Grace"))
        .render()
        .into_string();
    assert!(
        default.contains("x-data=\"kxedHover()\""),
        "unset delays come from the hover tokens: {default}"
    );
}

#[test]
fn tooltip_describes_the_target_root_element_on_the_server() {
    let html = Tooltip::make(
        "Delete permanently",
        Button::make("Delete").action("delete"),
    )
    .render()
    .into_string();
    let id = attribute(&html, "aria-describedby")
        .expect("described target")
        .to_string();
    assert!(id.starts_with("kxed-tooltip-"));
    assert!(
        html.contains(&format!(
            "<span id=\"{id}\" class=\"kxed-tooltip-panel\" role=\"tooltip\""
        )),
        "{html}"
    );
    let button = html.find("<button").unwrap();
    assert!(
        html[button..].starts_with("<button aria-describedby="),
        "{html}"
    );
    assert!(html.contains("data-livecell-click=\"delete\""));
    assert!(html.contains("x-data=\"kxedHover()\""), "{html}");
    assert!(html.contains("x-transition:enter=\"kxed-motion-zoom-enter\""));
    assert!(html.contains("x-transition:leave=\"kxed-motion-fade-leave\""));
    assert!(html.contains("x-transition:leave-end=\"kxed-motion-fade-leave-end\""));
    let slow = Tooltip::make("Slow", Button::make("Slow"))
        .open_delay(Duration::from_millis(400))
        .close_delay(Duration::from_millis(50))
        .render()
        .into_string();
    assert!(slow.contains("kxedHover({openDelay: 400, closeDelay: 50})"));
    let lingering = Tooltip::make("Lingering", Button::make("Lingering"))
        .close_delay(Duration::from_millis(300))
        .render()
        .into_string();
    assert!(
        lingering.contains("x-data=\"kxedHover({closeDelay: 300})\""),
        "{lingering}"
    );
    crate::csp_subset::assert_csp_subset(&lingering);
    assert!(html.contains("x-on:focusin=\"focusIn()\""));
    assert!(html.contains("x-on:mouseenter=\"enter()\""));
    assert!(html.contains("x-on:keydown.escape=\"escape($event)\""));
    crate::csp_subset::assert_csp_subset(&html);
    assert!(html.contains(">Delete permanently</span>"));

    let same = Tooltip::make("Delete permanently", Button::make("Other"))
        .render()
        .into_string();
    assert_eq!(attribute(&same, "aria-describedby"), Some(id.as_str()));
    let other = Tooltip::make("Archive", Button::make("Other"))
        .render()
        .into_string();
    assert_ne!(attribute(&other, "aria-describedby"), Some(id.as_str()));
}

#[test]
fn tooltip_makes_plain_targets_focusable_only_on_request_and_escapes_text() {
    let icon = Tooltip::html(
        "<b>Help</b>",
        Html::dangerously_from_raw("<span class=\"icon\">?</span>"),
    )
    .key("help")
    .focusable()
    .render()
    .into_string();
    assert!(
        icon.contains(
            "<span aria-describedby=\"kxed-tooltip-help\" tabindex=\"0\" class=\"icon\">?</span>"
        ),
        "{icon}"
    );
    assert!(icon.contains("&lt;b&gt;Help&lt;/b&gt;"));
    let text = Tooltip::html("Hint", Html::text("plain"))
        .key("hint")
        .render()
        .into_string();
    assert!(text.contains("<span class=\"kxed-tooltip-target\" aria-describedby=\"kxed-tooltip-hint\">plain</span>"), "{text}");
    let button = Tooltip::make("Save", Button::make("Save"))
        .focusable()
        .render()
        .into_string();
    assert!(
        !button.contains("tabindex=\"0\""),
        "native controls are already focusable"
    );
    let silent = Tooltip::make("", Button::make("Save"))
        .render()
        .into_string();
    assert!(!silent.contains("kxed-tooltip"));
}

#[test]
fn affix_writes_only_a_numeric_offset() {
    let sticky = Affix::make(Schema::new().html(Html::text("toolbar")))
        .render()
        .into_string();
    assert!(
        sticky.contains("class=\"kxed-affix-container\""),
        "{sticky}"
    );
    assert!(
        !sticky.contains("class=\"kxed-affix\""),
        "the input prefix class stays with fields"
    );
    assert!(sticky.contains("data-affix=\"sticky-top\""));
    assert!(sticky.contains("style=\"--kxed-affix-offset:0px\""));
    let fixed = Affix::make(Schema::new().html(Html::text("help")))
        .position(AffixPosition::FixedEnd(24))
        .render()
        .into_string();
    assert!(fixed.contains("data-affix=\"fixed-end\""));
    assert!(fixed.contains("--kxed-affix-offset:24px"));
}
