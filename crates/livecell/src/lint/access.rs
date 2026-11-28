use super::tree::{Doc, TEXT};
use super::{PageRule, PageWarning};
use std::collections::BTreeSet;

const NAME_ATTRS: [&str; 3] = ["aria-label", "aria-labelledby", "title"];
const BOUND_NAMES: [&str; 5] = [
    "x-text",
    "x-html",
    "x-bind:aria-label",
    "x-bind:title",
    "x-bind:aria-labelledby",
];
const SELF_NAMED_INPUTS: [&str; 5] = ["hidden", "submit", "reset", "button", "image"];

fn named_by_attribute(doc: &Doc, i: usize) -> bool {
    NAME_ATTRS.iter().any(|name| {
        doc.attr(i, name)
            .is_some_and(|value| !value.trim().is_empty())
    }) || BOUND_NAMES.iter().any(|name| doc.attr(i, name).is_some())
        || doc.attr(i, ":aria-label").is_some()
        || doc.attr(i, ":title").is_some()
}

fn has_content_name(doc: &Doc, i: usize) -> bool {
    doc.descendants(i).any(|d| {
        !doc.hidden(d)
            && (doc.tag(d) == TEXT
                || doc.attr(d, "alt").is_some_and(|alt| !alt.trim().is_empty())
                || named_by_attribute(doc, d))
    })
}

fn is_form_control(doc: &Doc, i: usize) -> bool {
    match doc.tag(i) {
        "input" => !doc
            .attr(i, "type")
            .is_some_and(|kind| SELF_NAMED_INPUTS.contains(&kind.to_ascii_lowercase().as_str())),
        "select" | "textarea" => true,
        _ => false,
    }
}

pub(super) fn check(doc: &Doc, out: &mut Vec<PageWarning>) {
    let labelled_ids: BTreeSet<&str> = doc
        .elements()
        .filter(|&i| doc.tag(i) == "label")
        .filter_map(|i| doc.attr(i, "for"))
        .collect();
    for i in doc.elements().filter(|&i| !doc.hidden(i)) {
        let link = doc.tag(i) == "a" && doc.attr(i, "href").is_some();
        let unnamed = if doc.tag(i) == "button" || link {
            !named_by_attribute(doc, i) && !has_content_name(doc, i)
        } else if is_form_control(doc, i) {
            let wrapped = doc.ancestors(i).any(|a| doc.tag(a) == "label");
            let by_id = doc
                .attr(i, "id")
                .is_some_and(|id| labelled_ids.contains(id));
            !named_by_attribute(doc, i) && !wrapped && !by_id
        } else {
            continue;
        };
        if unnamed {
            out.push(PageWarning::new(
                PageRule::UnlabeledControl,
                "control has no accessible name; add visible text, aria-label, aria-labelledby, title or a linked label",
                doc.snippet(i),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::lint::{page_warnings, PageRule};

    fn count(html: &str) -> usize {
        page_warnings(html)
            .iter()
            .filter(|warning| warning.rule == PageRule::UnlabeledControl)
            .count()
    }

    #[test]
    fn icon_only_button_and_link_without_a_name_are_reported() {
        assert_eq!(
            count(r#"<button class="kxed-button"><svg><path d="M0"/></svg></button>"#),
            1
        );
        assert_eq!(
            count(r#"<a href="/x"><span aria-hidden="true">x</span></a>"#),
            1
        );
    }

    #[test]
    fn text_aria_label_title_and_bound_names_count_as_names() {
        assert_eq!(count("<button>Save</button>"), 0);
        assert_eq!(
            count(r#"<button aria-label="Close"><svg></svg></button>"#),
            0
        );
        assert_eq!(count(r#"<a href="/x" title="Home"><svg></svg></a>"#), 0);
        assert_eq!(
            count(r#"<button x-bind:aria-label="label"><svg></svg></button>"#),
            0
        );
        assert_eq!(
            count(r#"<button><span class="kxed-sr-only">Delete</span><svg></svg></button>"#),
            0
        );
    }

    #[test]
    fn input_without_label_is_reported_and_labelled_ones_are_not() {
        assert_eq!(count(r#"<input type="text" id="a" placeholder="Name">"#), 1);
        assert_eq!(
            count(r#"<label for="a">Name</label><input type="text" id="a">"#),
            0
        );
        assert_eq!(count(r#"<label>Name <input type="text"></label>"#), 0);
        assert_eq!(count(r#"<select aria-label="Role"></select>"#), 0);
        assert_eq!(
            count(r#"<input type="hidden" name="t"><input type="submit" value="Go">"#),
            0
        );
        assert_eq!(count(r#"<textarea id="b"></textarea>"#), 1);
    }
}
