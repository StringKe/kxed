use super::element::{container_element, number_attribute, text_attribute, void_element};

container_element!(HtmlTable, "table");
container_element!(HtmlCaption, "caption");
container_element!(HtmlThead, "thead");
container_element!(HtmlTbody, "tbody");
container_element!(HtmlTfoot, "tfoot");
container_element!(HtmlTr, "tr");
container_element!(HtmlTh, "th");
container_element!(HtmlTd, "td");
container_element!(HtmlColgroup, "colgroup");
void_element!(HtmlCol, "col");

impl HtmlTd {
    number_attribute!(colspan, "colspan", u32);
    number_attribute!(rowspan, "rowspan", u32);
    text_attribute!(headers, "headers");
}

impl HtmlTh {
    number_attribute!(colspan, "colspan", u32);
    number_attribute!(rowspan, "rowspan", u32);
    text_attribute!(headers, "headers");
    text_attribute!(scope, "scope");
}

impl HtmlCol {
    number_attribute!(span, "span", u32);
}

impl HtmlColgroup {
    number_attribute!(span, "span", u32);
}
