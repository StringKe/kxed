use crate::sdui::actions::CopyButton;
use crate::sdui::{render_to_string, ClosureCtx, RenderSink, Size};

fn render(size: Option<Size>, tooltip: bool) -> String {
    render_to_string(move |sink: &mut RenderSink<'_>| {
        let mut button = CopyButton::make("a\"b")
            .label("Copy")
            .aria_label("Copy token")
            .copied_label("Copied")
            .tooltip(tooltip);
        if let Some(size) = size {
            button = button.size(size);
        }
        button.render_with_context(&ClosureCtx::empty(), sink)
    })
}

#[test]
fn idle_copy_button_is_a_subtle_gray_action_icon_with_the_clipboard_contract() {
    let html = render(Some(Size::Sm), true);
    assert!(html.contains("kxed-action-icon"), "{html}");
    assert!(html.contains("kxed-color-gray"), "{html}");
    assert!(html.contains("kxed-button-subtle"), "{html}");
    assert!(html.contains("data-kxed-size=\"sm\""), "{html}");
    assert!(html.contains("aria-label=\"Copy token\""), "{html}");
    assert!(html.contains("data-livecell-copy=\"a&quot;b\""), "{html}");
    assert!(html.contains("data-kxed-copy-button"), "{html}");
    assert!(html.contains("data-kxed-copy-done=\"Copied\""), "{html}");
    assert!(!html.contains("data-kxed-copied"), "{html}");
    assert_eq!(html.matches("<svg").count(), 2, "{html}");
    assert!(html.contains("kxed-tooltip-panel"), "{html}");
    assert!(!html.contains(" title="), "{html}");
}

#[test]
fn a_copy_button_without_tooltip_carries_its_hint_in_title() {
    let html = render(None, false);
    assert!(!html.contains("kxed-tooltip-panel"), "{html}");
    assert!(html.contains("title=\"Copy\""), "{html}");
    assert!(html.contains("aria-label=\"Copy token\""), "{html}");
    assert!(html.contains("data-kxed-copy-done=\"Copied\""), "{html}");
}
