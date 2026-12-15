//! Cron 定时任务运维页的表格、详情与动作本地化呈现。

use kxed_livecell::fly::i18n::builtin;
use kxed_livecell::fly::sdui::{
    cell_text, BadgeColumn, Closure, ClosureCtx, Color, DateColumn, Infolist, PageLanguage, Table,
    TableState, Text, TextColumn, TextEntry,
};
use kxed_livecell::fly::{ActionScope, ResourceAction};
use serde_json::Value;

pub(super) const ACTION_TRIGGER: &str = "trigger";

pub(super) fn text(page: &impl PageLanguage, key: &str) -> String {
    builtin().text(page, key)
}

fn msg(key: &'static str) -> Closure<String> {
    Closure::new(move |ctx| builtin().text(ctx, key))
}

fn declared_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("declared") {
        Some(Value::Bool(true)) => "fly-cron-declared-yes",
        _ => "fly-cron-declared-no",
    };
    builtin().text(ctx, key)
}

fn misfire_text(ctx: &ClosureCtx<'_>) -> String {
    let Some(raw) = ctx.get("misfire").and_then(Value::as_str) else {
        return String::new();
    };
    let key = match raw {
        "default" => "fly-cron-policy-default",
        "latest" => "fly-cron-misfire-latest",
        "catch_up" | "catch-up" => "fly-cron-misfire-catch-up",
        "skip" => "fly-cron-misfire-skip",
        _ => return raw.to_owned(),
    };
    builtin().text(ctx, key)
}

fn overlap_text(ctx: &ClosureCtx<'_>) -> String {
    let Some(raw) = ctx.get("overlap").and_then(Value::as_str) else {
        return String::new();
    };
    let key = match raw {
        "default" => "fly-cron-policy-default",
        "allow" => "fly-cron-overlap-allow",
        "skip" => "fly-cron-overlap-skip",
        "queue" => "fly-cron-overlap-queue",
        _ => return raw.to_owned(),
    };
    builtin().text(ctx, key)
}

fn display_name(ctx: &ClosureCtx<'_>) -> String {
    ctx.get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| cell_text(ctx.get("name")))
}

fn display_description(ctx: &ClosureCtx<'_>) -> String {
    ctx.get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn table(state: &TableState) -> Table {
    let declared = BadgeColumn::make("declared")
        .label(msg("fly-cron-declared"))
        .format_state_using(declared_text)
        .color_for("true", Color::Success)
        .color_for("false", Color::Warning)
        .sortable();
    Table::make(state)
        .searchable()
        .column(
            TextColumn::make("name")
                .label(msg("fly-cron-name"))
                .format_state_using(display_name)
                .description_below(display_description)
                .nowrap()
                .sortable(),
        )
        .column(
            TextColumn::make("task")
                .label(msg("fly-cron-task"))
                .nowrap()
                .sortable(),
        )
        .column(
            TextColumn::make("expression")
                .label(msg("fly-cron-expression"))
                .nowrap(),
        )
        .column(
            TextColumn::make("misfire")
                .label(msg("fly-cron-misfire"))
                .format_state_using(misfire_text),
        )
        .column(
            TextColumn::make("overlap")
                .label(msg("fly-cron-overlap"))
                .format_state_using(overlap_text),
        )
        .column(declared)
        .column(
            DateColumn::make("next_fire_at")
                .label(msg("fly-cron-next-fire"))
                .viewer_time_zone()
                .placeholder(msg("fly-cron-not-scheduled"))
                .sortable(),
        )
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .columns(1u8)
        .columns_sm(2u8)
        .entry(TextEntry::make("id").label(msg("fly-cron-id")).copyable())
        .entry(
            TextEntry::make("name")
                .label(msg("fly-cron-name"))
                .format_state_using(display_name)
                .copyable(),
        )
        .entry(
            TextEntry::make("description")
                .label(msg("fly-cron-description"))
                .placeholder("—"),
        )
        .entry(
            TextEntry::make("task")
                .label(msg("fly-cron-task"))
                .copyable(),
        )
        .entry(
            TextEntry::make("expression")
                .label(msg("fly-cron-expression"))
                .copyable(),
        )
        .entry(
            TextEntry::make("misfire")
                .label(msg("fly-cron-misfire"))
                .format_state_using(misfire_text),
        )
        .entry(
            TextEntry::make("overlap")
                .label(msg("fly-cron-overlap"))
                .format_state_using(overlap_text),
        )
        .entry(
            TextEntry::make("declared")
                .label(msg("fly-cron-declared"))
                .format_state_using(declared_text)
                .badge(),
        )
        .entry(
            TextEntry::make("next_fire_at")
                .label(msg("fly-cron-next-fire"))
                .viewer_time_zone()
                .placeholder(msg("fly-cron-not-scheduled")),
        )
}

pub(super) fn actions() -> Vec<ResourceAction> {
    vec![ResourceAction::new(ACTION_TRIGGER, ActionScope::Record)
        .configure(|action| {
            action
                .label(msg("fly-cron-trigger"))
                .requires_confirmation()
                .modal_heading(msg("fly-cron-trigger-heading"))
                .modal_description(msg("fly-cron-trigger-description"))
                .modal_submit_label(msg("fly-cron-trigger"))
        })
        .success_notification(Text::msg("fly-cron-trigger-done"))]
}
