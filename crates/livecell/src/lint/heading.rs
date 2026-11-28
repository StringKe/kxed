use super::tree::Doc;
use super::{PageRule, PageWarning};
use std::collections::BTreeMap;

fn level(tag: &str) -> Option<u8> {
    match tag {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

pub(super) fn check(doc: &Doc, out: &mut Vec<PageWarning>) {
    let mut scopes: BTreeMap<usize, Vec<(usize, u8)>> = BTreeMap::new();
    for i in doc.elements().filter(|&i| !doc.hidden(i)) {
        if let Some(level) = level(doc.tag(i)) {
            scopes.entry(doc.scope(i)).or_default().push((i, level));
        }
    }
    if let Some(page) = scopes.get(&0) {
        let h1: Vec<usize> = page
            .iter()
            .filter(|(_, l)| *l == 1)
            .map(|(i, _)| *i)
            .collect();
        if h1.len() > 1 {
            out.push(PageWarning::new(
                PageRule::MultipleH1,
                &format!(
                    "the page body has {} h1 headings; keep one page title and use h2 for sections",
                    h1.len()
                ),
                doc.snippet(h1[1]),
            ));
        }
    }
    for headings in scopes.values() {
        for pair in headings.windows(2) {
            let ((_, before), (i, after)) = (pair[0], pair[1]);
            if after > before + 1 {
                out.push(PageWarning::new(
                    PageRule::HeadingSkip,
                    &format!(
                        "heading level jumps from h{before} to h{after}; use h{} here",
                        before + 1
                    ),
                    doc.snippet(i),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::lint::{page_warnings, PageRule};

    fn count(html: &str, rule: PageRule) -> usize {
        page_warnings(html)
            .iter()
            .filter(|warning| warning.rule == rule)
            .count()
    }

    #[test]
    fn second_h1_in_the_page_body_is_reported_but_not_in_a_modal() {
        assert_eq!(count("<h1>A</h1><h1>B</h1>", PageRule::MultipleH1), 1);
        let modal =
            r#"<h1>A</h1><div class="kxed-modal"><h1>B</h1></div><template><h1>C</h1></template>"#;
        assert_eq!(count(modal, PageRule::MultipleH1), 0);
    }

    #[test]
    fn skipped_level_is_reported_and_stepping_down_or_up_is_not() {
        assert_eq!(count("<h1>A</h1><h3>B</h3>", PageRule::HeadingSkip), 1);
        assert_eq!(
            count(
                "<h1>A</h1><h2>B</h2><h3>C</h3><h2>D</h2><h4>E</h4>",
                PageRule::HeadingSkip
            ),
            1
        );
        assert_eq!(
            count(
                "<h1>A</h1><h2>B</h2><h3>C</h3><h2>D</h2><h1>E</h1>",
                PageRule::HeadingSkip
            ),
            0
        );
        assert_eq!(count("<h2>A</h2><h3>B</h3>", PageRule::HeadingSkip), 0);
    }

    #[test]
    fn overlay_headings_form_their_own_sequence() {
        let html = r#"<h1>A</h1><h2>B</h2><div class="kxed-drawer"><h3>C</h3><h4>D</h4></div>"#;
        assert_eq!(count(html, PageRule::HeadingSkip), 0);
        let skipped = r#"<h1>A</h1><div class="kxed-drawer"><h2>C</h2><h4>D</h4></div>"#;
        assert_eq!(count(skipped, PageRule::HeadingSkip), 1);
    }

    #[test]
    fn text_before_the_first_element_is_checked_without_failing() {
        assert_eq!(count("plain<h1>A</h1><h1>B</h1>", PageRule::MultipleH1), 1);
        assert_eq!(count("only text", PageRule::MultipleH1), 0);
    }
}
