//! Cron 定时任务运维页的表格、详情与动作本地化呈现。

use super::describe::describe;
use kxed_livecell::fly::i18n::builtin;
use kxed_livecell::fly::sdui::{
    cell_text, ActionToggleColumn, BadgeColumn, Closure, ClosureCtx, Color, DateColumn, DateEntry,
    Infolist, PageLanguage, Table, TableState, Text, TextColumn, TextEntry,
};
use kxed_livecell::fly::{ActionScope, ResourceAction};
use serde_json::Value;

pub(super) const ACTION_TRIGGER: &str = "trigger";
pub(super) const ACTION_PAUSE: &str = "pause";
pub(super) const ACTION_RESUME: &str = "resume";

pub(super) fn text(page: &impl PageLanguage, key: &str) -> String {
    builtin().text(page, key)
}

fn msg(key: &'static str) -> Closure<String> {
    Closure::new(move |ctx| builtin().text(ctx, key))
}

fn status_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("paused") {
        Some(Value::Bool(true)) => "fly-cron-paused",
        _ => "fly-cron-active",
    };
    builtin().text(ctx, key)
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

fn expression_hint(ctx: &ClosureCtx<'_>) -> String {
    let raw = cell_text(ctx.get("expression"));
    describe(ctx, &raw).unwrap_or_default()
}

pub(super) fn table(state: &TableState) -> Table {
    let status = ActionToggleColumn::make("paused")
        .label(msg("fly-cron-status"))
        .state_using(|ctx| !kxed_livecell::fly::sdui::is_truthy(ctx.get("paused")))
        .on_action(ACTION_RESUME)
        .off_action(ACTION_PAUSE)
        .on_label(msg("fly-cron-active"))
        .off_label(msg("fly-cron-paused"))
        .confirm_off(msg("fly-cron-pause-heading"))
        .confirm_off_description(msg("fly-cron-pause-description"))
        .confirm_off_color(Color::Warning)
        .sortable();
    let declared = BadgeColumn::make("declared")
        .label(msg("fly-cron-declared"))
        .format_state_using(declared_text)
        .color_for("true", Color::Success)
        .color_for("false", Color::Warning)
        .sortable();
    Table::make(state)
        .searchable()
        .refreshable()
        .column(
            TextColumn::make("name")
                .label(msg("fly-cron-name"))
                .format_state_using(display_name)
                .description_below(display_description)
                .nowrap()
                .sortable(),
        )
        .column(status)
        .column(
            TextColumn::make("task")
                .label(msg("fly-cron-task"))
                .nowrap()
                .sortable(),
        )
        .column(
            TextColumn::make("expression")
                .label(msg("fly-cron-expression"))
                .description_below(expression_hint)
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
            TextEntry::make("expression")
                .label(msg("fly-cron-expression-readable"))
                .format_state_using(expression_hint)
                .placeholder("—"),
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
            TextEntry::make("paused")
                .label(msg("fly-cron-status"))
                .format_state_using(status_text)
                .badge(),
        )
        .entry(
            TextEntry::make("declared")
                .label(msg("fly-cron-declared"))
                .format_state_using(declared_text)
                .badge(),
        )
        .entry(
            DateEntry::make("next_fire_at")
                .label(msg("fly-cron-next-fire"))
                .viewer_time_zone()
                .unix_secs()
                .placeholder(msg("fly-cron-not-scheduled")),
        )
}

pub(super) fn actions() -> Vec<ResourceAction> {
    let trigger = ResourceAction::new(ACTION_TRIGGER, ActionScope::Record)
        .configure(|action| {
            action
                .label(msg("fly-cron-trigger"))
                .color(Color::Warning)
                .requires_confirmation()
                .modal_color(Color::Warning)
                .modal_heading(msg("fly-cron-trigger-heading"))
                .modal_description(msg("fly-cron-trigger-description"))
                .modal_submit_label(msg("fly-cron-trigger"))
        })
        .success_notification(Text::msg("fly-cron-trigger-done"));
    let pause = ResourceAction::new(ACTION_PAUSE, ActionScope::Record)
        .configure(|action| {
            action
                .label(msg("fly-cron-pause"))
                .outline()
                .color(Color::Warning)
        })
        .popconfirm(msg("fly-cron-pause-heading"))
        .confirm_description(msg("fly-cron-pause-description"))
        .confirm_color(Color::Warning)
        .confirm_label(msg("fly-cron-pause"))
        .success_notification(Text::msg("fly-cron-pause-done"));
    let resume = ResourceAction::new(ACTION_RESUME, ActionScope::Record)
        .configure(|action| action.label(msg("fly-cron-resume")).color(Color::Warning))
        .success_notification(Text::msg("fly-cron-resume-done"));
    vec![trigger, pause, resume]
}
