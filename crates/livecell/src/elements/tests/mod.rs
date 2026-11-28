use super::*;
use crate::Html;

mod event;

#[test]
fn attributes_remove_named_and_open_values() {
    let attributes = HtmlAttributes::new()
        .id("before")
        .class("one")
        .data("livecell-model", "name")
        .without("id")
        .without("class")
        .without("data-livecell-model");
    assert_eq!(
        HtmlDiv::new()
            .with_attributes(attributes)
            .to_html()
            .rendered(),
        "<div></div>"
    );
}

fn container(tag: &str) -> String {
    format!("<{tag}></{tag}>")
}

#[test]
fn typed_elements_render_html5_tags() {
    assert_eq!(
        HtmlArticle::new().to_html().rendered(),
        container("article")
    );
    assert_eq!(HtmlAside::new().to_html().rendered(), container("aside"));
    assert_eq!(
        HtmlAddress::new().to_html().rendered(),
        container("address")
    );
    assert_eq!(HtmlSearch::new().to_html().rendered(), container("search"));
    assert_eq!(HtmlHgroup::new().to_html().rendered(), container("hgroup"));
    assert_eq!(HtmlPre::new().to_html().rendered(), container("pre"));
    assert_eq!(HtmlFigure::new().to_html().rendered(), container("figure"));
    assert_eq!(
        HtmlFigcaption::new().to_html().rendered(),
        container("figcaption")
    );
    assert_eq!(HtmlBody::new().to_html().rendered(), container("body"));
    assert_eq!(HtmlMenu::new().to_html().rendered(), container("menu"));
    assert_eq!(HtmlDl::new().to_html().rendered(), container("dl"));
    assert_eq!(HtmlDt::new().to_html().rendered(), container("dt"));
    assert_eq!(HtmlDd::new().to_html().rendered(), container("dd"));
    assert_eq!(HtmlEm::new().to_html().rendered(), container("em"));
    assert_eq!(HtmlStrong::new().to_html().rendered(), container("strong"));
    assert_eq!(HtmlCode::new().to_html().rendered(), container("code"));
    assert_eq!(HtmlRuby::new().to_html().rendered(), container("ruby"));
    assert_eq!(HtmlIns::new().to_html().rendered(), container("ins"));
    assert_eq!(HtmlDel::new().to_html().rendered(), container("del"));
    assert_eq!(
        HtmlPicture::new().to_html().rendered(),
        container("picture")
    );
    assert_eq!(HtmlIframe::new().to_html().rendered(), container("iframe"));
    assert_eq!(HtmlVideo::new().to_html().rendered(), container("video"));
    assert_eq!(HtmlAudio::new().to_html().rendered(), container("audio"));
    assert_eq!(HtmlCanvas::new().to_html().rendered(), container("canvas"));
    assert_eq!(
        HtmlCaption::new().to_html().rendered(),
        container("caption")
    );
    assert_eq!(HtmlTfoot::new().to_html().rendered(), container("tfoot"));
    assert_eq!(
        HtmlColgroup::new().to_html().rendered(),
        container("colgroup")
    );
    assert_eq!(
        HtmlFieldset::new().to_html().rendered(),
        container("fieldset")
    );
    assert_eq!(HtmlLegend::new().to_html().rendered(), container("legend"));
    assert_eq!(
        HtmlDatalist::new().to_html().rendered(),
        container("datalist")
    );
    assert_eq!(HtmlOutput::new().to_html().rendered(), container("output"));
    assert_eq!(
        HtmlProgress::new().to_html().rendered(),
        container("progress")
    );
    assert_eq!(HtmlMeter::new().to_html().rendered(), container("meter"));
    assert_eq!(
        HtmlDetails::new().to_html().rendered(),
        container("details")
    );
    assert_eq!(
        HtmlSummary::new().to_html().rendered(),
        container("summary")
    );
    assert_eq!(HtmlDialog::new().to_html().rendered(), container("dialog"));
    assert_eq!(HtmlHr::new().to_html().rendered(), "<hr>");
    assert_eq!(HtmlBr::new().to_html().rendered(), "<br>");
    assert_eq!(HtmlWbr::new().to_html().rendered(), "<wbr>");
    assert_eq!(HtmlCol::new().to_html().rendered(), "<col>");
    assert_eq!(HtmlSource::new().to_html().rendered(), "<source>");
    assert_eq!(HtmlTrack::new().to_html().rendered(), "<track>");
    assert_eq!(HtmlArea::new().to_html().rendered(), "<area>");
    assert_eq!(HtmlEmbed::new().to_html().rendered(), "<embed>");
}

#[test]
fn element_specific_attributes_and_nesting_escape() {
    let figure = HtmlFigure::new()
        .child(HtmlImg::new().src("/a.png").alt("A & B").loading("lazy"))
        .child(HtmlFigcaption::new().child(Html::text("A & B")))
        .to_html()
        .into_string();
    assert!(figure.starts_with("<figure>"));
    assert!(figure.contains("src=\"/a.png\""));
    assert!(figure.contains("alt=\"A &amp; B\""));
    assert!(figure.contains("loading=\"lazy\""));
    assert!(figure.contains(">A &amp; B</figcaption>"));

    assert_eq!(
        HtmlDetails::new().open().to_html().rendered(),
        "<details open></details>"
    );
    assert!(HtmlVideo::new()
        .controls()
        .poster("/p.jpg")
        .to_html()
        .rendered()
        .contains(" controls"));
    assert!(HtmlTd::new()
        .colspan(2)
        .rowspan(3)
        .to_html()
        .rendered()
        .contains("colspan=\"2\""));
    assert!(HtmlOl::new()
        .reversed()
        .start(3)
        .to_html()
        .rendered()
        .contains(" reversed"));
    assert!(HtmlSource::new()
        .src("a.mp4")
        .r#type("video/mp4")
        .to_html()
        .rendered()
        .contains("type=\"video/mp4\""));
    assert_eq!(
        HtmlTime::new()
            .datetime("2026-08-31")
            .child(Html::text("today"))
            .to_html()
            .rendered(),
        "<time datetime=\"2026-08-31\">today</time>"
    );
    assert_eq!(
        HtmlBlockquote::new().cite("/src").to_html().rendered(),
        "<blockquote cite=\"/src\"></blockquote>"
    );
}

#[test]
fn a_runtime_named_attribute_lands_in_its_own_slot_exactly_once() {
    let html = HtmlDiv::new()
        .with_attributes(
            HtmlAttributes::new()
                .role("group")
                .attr("role", "menuitem")
                .attr("spellcheck", "false")
                .attr("tabindex", "-1")
                .attr("data-livecell-click", "save"),
        )
        .to_html();
    let rendered = html.rendered();
    assert_eq!(rendered.matches("role=").count(), 1);
    assert!(rendered.contains("role=\"menuitem\""));
    assert!(rendered.contains("spellcheck=\"false\""));
    assert!(rendered.contains("tabindex=\"-1\""));
    assert!(rendered.contains("data-livecell-click=\"save\""));
}

#[test]
fn a_runtime_tabindex_that_is_not_an_integer_is_left_out_instead_of_panicking() {
    for value in ["auto", "", "1.5"] {
        let html = HtmlDiv::new()
            .with_attributes(HtmlAttributes::new().attr("tabindex", value))
            .to_html();
        assert_eq!(html.rendered(), "<div></div>");
    }
}

#[test]
fn a_boolean_attribute_set_by_name_still_answers_to_without() {
    let html = HtmlDiv::new()
        .with_attributes(
            HtmlAttributes::new()
                .attr("hidden", "")
                .attr("inert", "false")
                .without("hidden"),
        )
        .to_html();
    assert_eq!(html.rendered(), "<div></div>");
}
