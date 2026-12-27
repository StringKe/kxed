use super::{control_tag, orders, rendered_sequence};
use crate::sdui::pagination::{Pagination, PaginationTexts};
use crate::sdui::schema::{Closure, ClosureCtx, Size};
use serde_json::Value;

#[test]
fn the_rendered_sequence_folds_with_the_configured_siblings_and_boundaries() {
    let middle = orders().with_page(5);
    let html = Pagination::make(&middle).render_to_string();
    assert_eq!(
        rendered_sequence(&html),
        ["1", "...", "4", "5", "6", "...", "10"]
    );
    assert!(
        html.contains("<span class=\"kxed-pagination-ellipsis\" aria-hidden=\"true\">...</span>")
    );

    let wide = Pagination::make(&middle)
        .siblings(2)
        .boundaries(0)
        .render_to_string();
    assert_eq!(
        rendered_sequence(&wide),
        ["...", "3", "4", "5", "6", "7", "..."]
    );

    let first = Pagination::make(&orders()).render_to_string();
    assert_eq!(
        rendered_sequence(&first),
        ["1", "2", "3", "4", "5", "...", "10"]
    );
}

fn strip_kx_s(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

#[test]
fn the_current_page_is_marked_and_the_edges_disable_at_the_boundaries() {
    let html = Pagination::make(&orders()).with_edges().render_to_string();
    assert!(html.contains("<nav class=\"kxed-pagination\" aria-label=\"Pagination\" data-kxed-size=\"md\" data-livecell-key=\"pagination:orders\""), "{html}");
    assert_eq!(
        strip_kx_s(control_tag(&html, "Page 1")),
        "<button class=\"kxed-pagination-item\" aria-current=\"page\" aria-label=\"Page 1\" type=\"button\""
    );
    assert_eq!(
        strip_kx_s(control_tag(&html, "First page")),
        "<button class=\"kxed-pagination-item\" aria-label=\"First page\" disabled type=\"button\""
    );
    assert_eq!(
        strip_kx_s(control_tag(&html, "Previous page")),
        "<button class=\"kxed-pagination-item\" aria-label=\"Previous page\" disabled type=\"button\""
    );
    assert!(
        control_tag(&html, "Next page").contains(
            "data-livecell-click=\"$pagination.orders.$page\" data-livecell-params=\"[2]\""
        )
    );
    assert!(control_tag(&html, "Last page").contains("data-livecell-params=\"[10]\""));
    assert!(control_tag(&html, "Page 3").contains("data-livecell-params=\"[3]\""));

    let last = Pagination::make(&orders().with_page(10))
        .with_edges()
        .render_to_string();
    assert!(control_tag(&last, "Next page").contains(" disabled "));
    assert!(control_tag(&last, "Last page").contains(" disabled "));
    assert!(control_tag(&last, "Previous page").contains("data-livecell-params=\"[9]\""));
    assert!(control_tag(&last, "Page 10").contains("aria-current=\"page\""));
}

#[test]
fn the_size_changer_lists_the_declared_options_and_selects_the_current_one() {
    let mut state = orders();
    state.set_per_page(20);
    let html = Pagination::make(&state).render_to_string();
    assert!(!html.contains("<select"), "{html}");
    assert!(html.contains("data-livecell-custom-select=\"\""), "{html}");
    assert!(html.contains("role=\"combobox\""), "{html}");
    assert!(html.contains("role=\"listbox\""), "{html}");
    assert!(html.contains("data-livecell-model=\"field:$pagination.orders.per_page\""));
    assert!(html.contains("data-kxed-select-input=\"\""));
    assert!(html.contains("value=\"20\""));
    assert!(
        html.contains(
            "aria-selected=\"false\" data-kxed-label=\"10 / page\" data-kxed-value=\"10\""
        )
    );
    assert!(
        html.contains(
            "aria-selected=\"true\" data-kxed-label=\"20 / page\" data-kxed-value=\"20\""
        )
    );
    assert!(
        html.contains(
            "aria-selected=\"false\" data-kxed-label=\"50 / page\" data-kxed-value=\"50\""
        )
    );
    let without = Pagination::make(&state)
        .without_size_changer()
        .render_to_string();
    assert!(!without.contains("<select") && !without.contains("data-livecell-custom-select"));
}

#[test]
fn simple_mode_and_total_text_describe_the_position_in_words() {
    let state = orders().with_page(2);
    let html = Pagination::make(&state)
        .simple()
        .with_total_count()
        .render_to_string();
    assert!(html.contains("class=\"kxed-pagination kxed-pagination-simple\""));
    assert!(html.contains(
        "<span class=\"kxed-pagination-total\"><!--kx:t-->11-20 of 95<!--/kx:t--></span>"
    ));
    assert!(html.contains(
        "<span class=\"kxed-pagination-simple-pager\" aria-current=\"page\"><!--kx:t-->2 / 10<!--/kx:t--></span>"
    ));
    assert!(rendered_sequence(&html).is_empty());
    assert!(!html.contains("<select") && !html.contains("data-livecell-custom-select"));

    let custom = Pagination::make(&state)
        .total_text(|ctx: &ClosureCtx<'_>| {
            let total = ctx.get("total").and_then(Value::as_u64).unwrap_or(0);
            format!("Total {total} items")
        })
        .render_to_string();
    assert!(custom.contains("<!--kx:t-->Total 95 items<!--/kx:t--></span>"));
}

#[test]
fn a_disabled_pagination_renders_no_actions() {
    let html = Pagination::make(&orders().with_page(3).disable()).render_to_string();
    assert!(html.contains("data-disabled=\"\""));
    assert!(!html.contains("data-livecell-click"));
    assert!(control_tag(&html, "Page 3").contains(" disabled "));
    assert!(control_tag(&html, "Next page").contains(" disabled "));
    assert!(html.contains("data-livecell-debounce=\"0\" data-livecell-events=\"change\" data-livecell-model=\"field:$pagination.orders.per_page\" disabled"));
    for attr in [
        "aria-disabled=\"true\"",
        "aria-label=\"Per page\"",
        "tabindex=\"-1\"",
    ] {
        assert!(html.contains(attr), "{attr}: {html}");
    }
}

#[test]
fn url_mode_renders_navigation_links_that_keep_other_keys() {
    let mut state = orders().with_url();
    state.read_location("/orders", Some("tab=a&orders_page=2"));
    let html = Pagination::make(&state).render_to_string();
    assert_eq!(
        strip_kx_s(control_tag(&html, "Page 2")),
        "<a class=\"kxed-pagination-item\" aria-current=\"page\" aria-label=\"Page 2\" data-livecell-navigate=\"\" href=\"/orders?tab=a&amp;orders_page=2\""
    );
    assert!(control_tag(&html, "Previous page").contains("href=\"/orders?tab=a\" rel=\"prev\""));
    assert!(
        control_tag(&html, "Next page")
            .contains("href=\"/orders?tab=a&amp;orders_page=3\" rel=\"next\"")
    );
    assert!(!html.contains("data-livecell-click"));
}

#[test]
fn single_pages_can_be_hidden_and_texts_are_replaceable() {
    let single = orders().with_total(4);
    assert!(
        Pagination::make(&single)
            .hidden_on_single_page()
            .render_to_string()
            .is_empty()
    );
    let html = Pagination::make(&single)
        .texts(PaginationTexts {
            page: Closure::value("Seite".to_string()),
            ..PaginationTexts::default()
        })
        .label("Orders pages")
        .render_to_string();
    assert!(html.contains("aria-label=\"Orders pages\""));
    assert!(control_tag(&html, "Seite 1").contains("aria-current=\"page\""));
}

#[test]
fn the_size_is_one_attribute_shared_by_the_pages_and_the_size_changer() {
    let md = Pagination::make(&orders()).render_to_string();
    assert!(md.contains("data-kxed-size=\"md\""), "缺省档是 md：{md}");

    for (size, token) in [(Size::Xs, "xs"), (Size::Lg, "lg")] {
        let html = Pagination::make(&orders()).size(size).render_to_string();
        let attribute = format!("data-kxed-size=\"{token}\"");
        assert!(
            html.starts_with(&format!(
                "<nav class=\"kxed-pagination\" aria-label=\"Pagination\" {attribute}"
            )),
            "{html}"
        );
        assert!(
            html.contains(&format!(
                "class=\"kxed-select-panel kxed-picker-root kxed-select-compact\" {attribute}"
            )),
            "{html}"
        );
        assert!(
            html.contains("class=\"kxed-input kxed-select-trigger kxed-pagination-select\""),
            "{html}"
        );
        assert_eq!(html.matches(&attribute).count(), 2, "{html}");
    }
}
