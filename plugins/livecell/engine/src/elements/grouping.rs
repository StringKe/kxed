use super::element::{container_element, text_attribute, void_element};

container_element!(HtmlDiv, "div");
container_element!(HtmlP, "p");
container_element!(HtmlPre, "pre");
container_element!(HtmlBlockquote, "blockquote");
container_element!(HtmlFigure, "figure");
container_element!(HtmlFigcaption, "figcaption");
void_element!(HtmlHr, "hr");

impl HtmlBlockquote {
    text_attribute!(cite, "cite");
}
