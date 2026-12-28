//! 分组标题行。它和数据行同处一个 `<tbody>`，组标题因此不打断表格的行列结构。

use super::Frame;
use crate::sdui::display::{empty_text, render_empty};
use crate::sdui::schema::ElementKind;
use crate::sdui::table::records::RecordGroup;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink};

pub(super) fn header(frame: &Frame<'_>, group: &RecordGroup, sink: &mut RenderSink<'_>) {
    let tr_attrs = AttrBag::new()
        .class(ElementKind::TABLE_GROUP_HEADER.default_classes())
        .data("livecell-key", format!("group:{}", group.key()));
    let colspan = frame.span().to_string();
    let label = group.label().trim();
    if label.is_empty() {
        let empty = crate::Lazy::new(|sink: &mut RenderSink<'_>| render_empty(empty_text(), sink));
        sink.render(crate::view! {
            <tr ..&tr_attrs>
                <th colspan={&colspan} scope="colgroup">
                    <span class="kxed-table-group-label">{empty}</span>
                </th>
            </tr>
        });
    } else {
        let text = match label {
            "true" => frame.ctx.sdui("sdui-yes"),
            "false" => frame.ctx.sdui("sdui-no"),
            _ => group.label().to_string(),
        };
        sink.render(crate::view! {
            <tr ..&tr_attrs>
                <th colspan={&colspan} scope="colgroup">
                    <span class="kxed-table-group-label">{&text}</span>
                </th>
            </tr>
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::Locale;
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::table::query::{TableGroup, TableQuery};
    use crate::sdui::table::records::MemoryRecords;
    use crate::sdui::table::state::TableState;
    use crate::sdui::table::{Table, TextColumn};
    use serde_json::json;
    use std::sync::Arc;

    #[tokio::test]
    async fn group_header_formats_empty_and_boolean_values_by_locale() {
        let source = Arc::new(MemoryRecords::new([
            json!({"id": 1, "active": true}),
            json!({"id": 2, "active": false}),
            json!({"id": 3, "active": null}),
        ]));
        let mut state = TableState::new("items", source)
            .with_defaults(TableQuery::new().with_group(TableGroup::ascending("active")));
        state.read_location("/items", None);
        state.load().await;
        let table = Table::make(&state).column(TextColumn::make("id"));

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_html = crate::sdui::table::tests::support::strip_kx_anchors(
            &table.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None)),
        );
        assert!(
            zh_html.contains(
                "<span class=\"kxed-table-group-label\"><span class=\"kxed-cell-empty\">—</span></span>"
            ),
            "{zh_html}"
        );
        assert!(
            zh_html.contains(
                "scope=\"colgroup\"><span class=\"kxed-table-group-label\">是</span></th>"
            ),
            "{zh_html}"
        );
        assert!(
            zh_html.contains(
                "scope=\"colgroup\"><span class=\"kxed-table-group-label\">否</span></th>"
            ),
            "{zh_html}"
        );

        let en = Locale::parse("en").unwrap();
        let en_html = crate::sdui::table::tests::support::strip_kx_anchors(
            &table.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None)),
        );
        assert!(
            en_html.contains(
                "scope=\"colgroup\"><span class=\"kxed-table-group-label\">Yes</span></th>"
            ),
            "{en_html}"
        );
        assert!(
            en_html.contains(
                "scope=\"colgroup\"><span class=\"kxed-table-group-label\">No</span></th>"
            ),
            "{en_html}"
        );
    }
}
