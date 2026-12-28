use super::attribute;
use crate::sdui::display::Burger;
use crate::sdui::schema::Size;

#[test]
fn burger_is_a_labelled_button_whose_default_size_is_md() {
    let html = Burger::make("Menu").render_to_string();
    assert!(html.starts_with("<button class=\"kxed-burger\""), "{html}");
    assert_eq!(attribute(&html, "type"), Some("button"));
    assert_eq!(attribute(&html, "aria-label"), Some("Menu"));
    assert_eq!(attribute(&html, "aria-expanded"), Some("false"));
    assert_eq!(attribute(&html, "data-kxed-size"), Some("md"), "{html}");
    assert!(!html.contains("data-opened"), "{html}");
}

#[test]
fn burger_size_and_opened_state_land_on_the_markup() {
    let html = Burger::make("Menu")
        .size(Size::Xl)
        .opened()
        .render_to_string();
    assert_eq!(attribute(&html, "data-kxed-size"), Some("xl"));
    assert_eq!(attribute(&html, "aria-expanded"), Some("true"));
    let lines = &html[html.find("kxed-burger-lines").expect("lines")..];
    assert!(lines.contains("data-opened"), "{html}");
}
