use super::labels::{
    KIND_COLORS, action_colors, action_display, actor_display, entity_display, kind_display,
    subject_display, tenant_display,
};
use crate::fly::i18n::{builtin, msg};
use crate::sdui::display::empty_text;
use crate::sdui::{
    ClosureCtx, CodeEntry, Color, DateEntry, ElementKind, Infolist, PreEscaped, RepeatableColumn,
    RepeatableEntry, TextEntry, cell_text, css_color,
};
use serde_json::Value;

/// 详情卡片与通用 `infolist` 共用的条目；顺序即三列横排下从左到右、从上到下的阅读顺序。
pub(super) fn summary_infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(
            TextEntry::make("id")
                .label(msg("fly-audit-log-id"))
                .copyable(),
        )
        .entry(
            DateEntry::make("created_at")
                .label(msg("fly-audit-log-created-at"))
                .viewer_time_zone()
                .with_millis(),
        )
        .entry(
            TextEntry::make("kind")
                .label(msg("fly-audit-log-kind"))
                .format_state_using(kind_display)
                .badge()
                .colors(KIND_COLORS),
        )
        .entry(
            TextEntry::make("entity")
                .label(msg("fly-audit-log-entity"))
                .format_state_using(entity_display),
        )
        .entry(
            TextEntry::make("subject_id")
                .label(msg("fly-audit-log-subject-id"))
                .format_state_using(subject_display),
        )
        .entry(
            TextEntry::make("action")
                .label(msg("fly-audit-log-action"))
                .format_state_using(action_display)
                .badge()
                .colors(action_colors()),
        )
        .entry(
            TextEntry::make("actor")
                .label(msg("fly-audit-log-actor"))
                .format_state_using(actor_display),
        )
        // 跨两列把请求编号挤到下一行，与设计稿的四行排布一致。
        .entry(
            TextEntry::make("tenant_id")
                .label(msg("fly-audit-log-tenant"))
                .format_state_using(tenant_display)
                .column_span_md(2),
        )
        .entry(
            TextEntry::make("request_id")
                .label(msg("fly-audit-log-request-id"))
                .monospace()
                .copyable(),
        )
}

pub(super) fn changes_entry() -> CodeEntry {
    CodeEntry::make("changes_pretty")
        .label(msg("fly-audit-log-changes"))
        .syntax("json")
}

/// 详情页「操作信息」：对象、动作、操作者与时间已在页头，这里只放标识类字段。
pub(super) fn info_infolist(record: &Value) -> Infolist {
    let has_tenant = !cell_text(record.get("tenant_id")).is_empty();
    Infolist::make(record.clone())
        .entry(
            TextEntry::make("subject_id")
                .label(msg("fly-audit-log-subject-id"))
                .format_state_using(subject_display),
        )
        .entry(
            TextEntry::make("id")
                .label(msg("fly-audit-log-id"))
                .monospace()
                .copyable(),
        )
        .entry(
            TextEntry::make("request_id")
                .label(msg("fly-audit-log-request-id"))
                .monospace()
                .copyable(),
        )
        .entry(
            TextEntry::make("tenant_id")
                .label(msg("fly-audit-log-tenant"))
                .format_state_using(tenant_display)
                .visible(has_tenant),
        )
}

/// 改动对比表；`compared` 为假时只有「字段 / 内容」两列。
pub(super) fn changes_table(compared: bool) -> RepeatableEntry {
    let field = RepeatableColumn::new(
        msg("fly-audit-log-change-field"),
        TextEntry::make("field").record_title(),
    )
    .width_percent(20);
    let columns = if compared {
        vec![
            field,
            RepeatableColumn::new(
                msg("fly-audit-log-change-before"),
                change_value("before").color(Color::Gray),
            )
            .width_percent(40),
            RepeatableColumn::new(msg("fly-audit-log-change-after"), change_value("after"))
                .width_percent(40),
        ]
    } else {
        vec![
            field,
            RepeatableColumn::new(msg("fly-audit-log-change-content"), change_value("after"))
                .width_percent(80),
        ]
    };
    RepeatableEntry::make("change_rows")
        .hidden_label()
        .placeholder(empty_text())
        .compact_table(columns)
}

fn change_value(side: &'static str) -> TextEntry {
    TextEntry::make(side)
        .format_state_using(move |ctx: &ClosureCtx<'_>| match ctx.get(side) {
            Some(Value::Bool(true)) => builtin().text(ctx, "fly-audit-log-value-enabled"),
            Some(Value::Bool(false)) => builtin().text(ctx, "fly-audit-log-value-disabled"),
            value => Some(cell_text(value))
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| empty_text().to_owned()),
        })
        .placeholder(empty_text())
        .icon(move |ctx: &ClosureCtx<'_>| swatch(&cell_text(ctx.get(side))))
}

/// 只认 `#rrggbb`：取值要写进 inline style，别的形状一律不上色。
fn swatch(value: &str) -> PreEscaped<String> {
    let color = css_color(value).filter(|color| color.len() == 7 && color.starts_with('#'));
    PreEscaped(color.map_or_else(String::new, |color| {
        format!(
            "<span class=\"{}\" style=\"--kxed-infolist-swatch:{color}\"></span>",
            ElementKind::INFOLIST_COLOR.default_classes()
        )
    }))
}
