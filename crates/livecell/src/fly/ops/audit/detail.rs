use super::labels::{
    action_colors, action_display, actor_display, entity_display, kind_display, subject_display,
    tenant_display, KIND_COLORS,
};
use crate::fly::i18n::msg;
use crate::sdui::display::EMPTY_TEXT;
use crate::sdui::{CodeEntry, DateEntry, Infolist, TextEntry};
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
                .format_state_using(subject_display)
                .placeholder(EMPTY_TEXT),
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
                .placeholder(EMPTY_TEXT)
                .column_span_md(2),
        )
        .entry(
            TextEntry::make("request_id")
                .label(msg("fly-audit-log-request-id"))
                .monospace()
                .copyable()
                .placeholder(EMPTY_TEXT),
        )
}

pub(super) fn changes_entry() -> CodeEntry {
    CodeEntry::make("changes_pretty")
        .label(msg("fly-audit-log-changes"))
        .syntax("json")
}
