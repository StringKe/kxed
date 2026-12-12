//! 分组标题行。它和数据行同处一个 `<tbody>`，组标题因此不打断表格的行列结构。

use super::Frame;
use crate::sdui::display::display_style;
use crate::sdui::schema::ElementKind;
use crate::sdui::table::records::RecordGroup;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};

pub(super) fn header(frame: &Frame<'_>, group: &RecordGroup, sink: &mut RenderSink<'_>) {
    let tr_attrs = AttrBag::new()
        .class(ElementKind::TABLE_GROUP_HEADER.default_classes())
        .data("livecell-key", format!("group:{}", group.key()));
    sink.buf.push_static("<tr");
    tr_attrs.write_to(sink.buf);
    sink.buf.push_static("><th colspan=\"");
    sink.buf.push_u64(u64::from(frame.span()));
    sink.buf.push_static("\" scope=\"colgroup\">");
    let label = group.label().trim();
    if label.is_empty() {
        sink.buf
            .push_static("<span class=\"kxed-cell-empty\">—</span>");
        push_style(sink, display_style());
    } else {
        match label {
            "true" => sink.buf.push_escaped(&frame.ctx.sdui("sdui-yes")),
            "false" => sink.buf.push_escaped(&frame.ctx.sdui("sdui-no")),
            _ => sink.buf.push_escaped(group.label()),
        }
    }
    sink.buf.push_static("</th></tr>");
}

#[cfg(test)]
mod tests {
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::table::query::{TableGroup, TableQuery};
    use crate::sdui::table::records::MemoryRecords;
    use crate::sdui::table::state::TableState;
    use crate::sdui::table::{Table, TextColumn};
    use crate::sdui::SchemaComponentExt;
    use crate::Locale;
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
        let zh_html = table.render_schema_to_string(&ClosureCtx::empty().with_language(&zh, None));
        assert!(
            zh_html.contains("<span class=\"kxed-cell-empty\">—</span>"),
            "{zh_html}"
        );
        assert!(zh_html.contains("scope=\"colgroup\">是</th>"), "{zh_html}");
        assert!(zh_html.contains("scope=\"colgroup\">否</th>"), "{zh_html}");

        let en = Locale::parse("en").unwrap();
        let en_html = table.render_schema_to_string(&ClosureCtx::empty().with_language(&en, None));
        assert!(en_html.contains("scope=\"colgroup\">Yes</th>"), "{en_html}");
        assert!(en_html.contains("scope=\"colgroup\">No</th>"), "{en_html}");
    }
}
