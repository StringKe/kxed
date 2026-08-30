use super::element::{boolean_attribute, container_element, text_attribute};

container_element!(HtmlA, "a");
container_element!(HtmlDetails, "details");
container_element!(HtmlSummary, "summary");
container_element!(HtmlDialog, "dialog");

impl HtmlA {
    text_attribute!(href, "href");
    text_attribute!(target, "target");
    text_attribute!(rel, "rel");
    text_attribute!(download, "download");
}

impl HtmlDetails {
    boolean_attribute!(open, "open");
}

impl HtmlDialog {
    boolean_attribute!(open, "open");
}
