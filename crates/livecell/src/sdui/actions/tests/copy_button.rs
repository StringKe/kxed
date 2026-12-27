use crate::sdui::actions::CopyButton;
use crate::sdui::{ClosureCtx, RenderSink, Size, render_to_string};

fn render(size: Option<Size>) -> String {
    render_to_string(move |sink: &mut RenderSink<'_>| {
        let mut button = CopyButton::make("a\"b")
            .label("Copy")
            .aria_label("Copy token")
            .copied_label("Copied");
        if let Some(size) = size {
            button = button.size(size);
        }
        button.render_with_context(&ClosureCtx::empty(), sink)
    })
}

#[test]
fn idle_copy_button_is_a_subtle_gray_action_icon_with_the_clipboard_contract() {
    let html = render(Some(Size::Sm));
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
    // 只留可访问名，不挂任何悬停说明。
    assert!(!html.contains("kxed-tooltip"), "{html}");
    assert!(!html.contains(" title="), "{html}");
}
