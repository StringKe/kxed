use super::element::{container_element, text_attribute, void_element};

container_element!(HtmlSpan, "span");
container_element!(HtmlEm, "em");
container_element!(HtmlStrong, "strong");
container_element!(HtmlSmall, "small");
container_element!(HtmlS, "s");
container_element!(HtmlCite, "cite");
container_element!(HtmlQ, "q");
container_element!(HtmlDfn, "dfn");
container_element!(HtmlAbbr, "abbr");
container_element!(HtmlData, "data");
container_element!(HtmlTime, "time");
container_element!(HtmlCode, "code");
container_element!(HtmlVar, "var");
container_element!(HtmlSamp, "samp");
container_element!(HtmlKbd, "kbd");
container_element!(HtmlSub, "sub");
container_element!(HtmlSup, "sup");
container_element!(HtmlI, "i");
container_element!(HtmlB, "b");
container_element!(HtmlU, "u");
container_element!(HtmlMark, "mark");
container_element!(HtmlBdi, "bdi");
container_element!(HtmlBdo, "bdo");
container_element!(HtmlRuby, "ruby");
container_element!(HtmlRt, "rt");
container_element!(HtmlRp, "rp");
void_element!(HtmlBr, "br");
void_element!(HtmlWbr, "wbr");

impl HtmlQ {
    text_attribute!(cite, "cite");
}

impl HtmlData {
    text_attribute!(value, "value");
}

impl HtmlTime {
    text_attribute!(datetime, "datetime");
}
