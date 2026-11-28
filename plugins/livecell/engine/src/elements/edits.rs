use super::element::{container_element, text_attribute};

container_element!(HtmlIns, "ins");
container_element!(HtmlDel, "del");

impl HtmlIns {
    text_attribute!(cite, "cite");
    text_attribute!(datetime, "datetime");
}

impl HtmlDel {
    text_attribute!(cite, "cite");
    text_attribute!(datetime, "datetime");
}
