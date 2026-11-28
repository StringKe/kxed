use super::tree::Doc;
use super::{PageRule, PageWarning};

fn body_rows(doc: &Doc, table: usize) -> usize {
    doc.descendants(table)
        .filter(|&i| doc.tag(i) == "tr")
        .filter(|&i| {
            let mut chain = doc.ancestors(i).take_while(|&a| a != table);
            chain.all(|a| !matches!(doc.tag(a), "thead" | "tfoot" | "table"))
        })
        .count()
}

pub(super) fn check(doc: &Doc, out: &mut Vec<PageWarning>) {
    for table in doc
        .elements()
        .filter(|&i| doc.tag(i) == "table" && doc.has_class(i, "kxed-table"))
    {
        let has_empty = doc
            .descendants(table)
            .any(|d| doc.has_class(d, "kxed-empty"));
        if body_rows(doc, table) == 0 && !has_empty && !doc.hidden(table) {
            out.push(PageWarning::new(
                PageRule::EmptyTableWithoutState,
                "table renders no rows and no empty state; show an empty, loading, error or forbidden row so the page explains why it is blank",
                doc.snippet(table),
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
            .filter(|warning| warning.rule == PageRule::EmptyTableWithoutState)
            .count()
    }

    #[test]
    fn table_without_body_rows_or_empty_state_is_reported() {
        let html = r#"<table class="kxed-table"><thead><tr><th>Name</th></tr></thead><tbody></tbody></table>"#;
        assert_eq!(count(html), 1);
    }

    #[test]
    fn data_rows_state_rows_and_empty_elements_are_accepted() {
        let head = "<thead><tr><th>Name</th></tr></thead>";
        let data = format!(
            r#"<table class="kxed-table">{head}<tbody><tr><td>A</td></tr></tbody></table>"#
        );
        let state = format!(
            r#"<table class="kxed-table">{head}<tbody><tr data-state="empty"><td>None</td></tr></tbody></table>"#
        );
        let element = format!(
            r#"<table class="kxed-table">{head}<tbody></tbody><caption><div class="kxed-empty"></div></caption></table>"#
        );
        assert_eq!(count(&data) + count(&state) + count(&element), 0);
    }

    #[test]
    fn other_tables_are_not_checked() {
        assert_eq!(count("<table><tbody></tbody></table>"), 0);
    }
}
