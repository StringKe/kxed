use super::element::{boolean_attribute, container_element, number_attribute, text_attribute};

container_element!(HtmlUl, "ul");
container_element!(HtmlOl, "ol");
container_element!(HtmlLi, "li");
container_element!(HtmlMenu, "menu");
container_element!(HtmlDl, "dl");
container_element!(HtmlDt, "dt");
container_element!(HtmlDd, "dd");

impl HtmlOl {
    boolean_attribute!(reversed, "reversed");
    number_attribute!(start, "start", i64);
    text_attribute!(r#type, "type");
}

impl HtmlLi {
    number_attribute!(value, "value", i64);
}
