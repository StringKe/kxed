use super::msg;
use kxed_livecell::fly::sdui::{
    BadgeColumn, Color, DateColumn, Infolist, NumberColumn, NumberEntry, Table, TableState, Text,
    TextColumn, TextEntry, TextFilter,
};
use kxed_livecell::fly::{ActionScope, ResourceAction};
use serde_json::Value;

pub(super) const ACTION_REPLAY: &str = "replay";
pub(super) const ACTION_PURGE: &str = "purge";
pub(super) const ACTION_REPLAY_SELECTED: &str = "replay_selected";
pub(super) const ACTION_PURGE_SELECTED: &str = "purge_selected";

pub(super) fn table(state: &TableState) -> Table {
    Table::make(state)
        .refreshable()
        .filter(TextFilter::make("channel").label(msg("fly-notify-dead-channel")))
        .column(
            BadgeColumn::make("channel")
                .label(msg("fly-notify-dead-channel"))
                .color(Color::Danger),
        )
        .column(
            TextColumn::make("name")
                .label(msg("fly-notify-dead-name"))
                .nowrap(),
        )
        .column(
            TextColumn::make("recipient")
                .label(msg("fly-notify-dead-recipient"))
                .nowrap(),
        )
        .column(NumberColumn::make("attempts").label(msg("fly-notify-dead-attempts")))
        .column(
            TextColumn::make("reason")
                .label(msg("fly-notify-dead-reason"))
                .min_width("14rem")
                .wrap(),
        )
        .column(
            DateColumn::make("failed_at")
                .label(msg("fly-notify-dead-failed-at"))
                .viewer_time_zone(),
        )
        .column(
            TextColumn::make("id")
                .label(msg("fly-notify-dead-id"))
                .nowrap()
                .copyable(),
        )
}

pub(super) fn infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .columns(1u8)
        .columns_sm(2u8)
        .entry(
            TextEntry::make("id")
                .label(msg("fly-notify-dead-id"))
                .copyable(),
        )
        .entry(
            TextEntry::make("outbox_id")
                .label(msg("fly-notify-dead-outbox-id"))
                .copyable(),
        )
        .entry(
            TextEntry::make("notification_id")
                .label(msg("fly-notify-dead-notification-id"))
                .copyable(),
        )
        .entry(
            TextEntry::make("channel")
                .label(msg("fly-notify-dead-channel"))
                .badge(),
        )
        .entry(
            TextEntry::make("recipient")
                .label(msg("fly-notify-dead-recipient"))
                .copyable(),
        )
        .entry(TextEntry::make("name").label(msg("fly-notify-dead-name")))
        .entry(NumberEntry::make("attempts").label(msg("fly-notify-dead-attempts")))
        .entry(
            TextEntry::make("failed_at")
                .label(msg("fly-notify-dead-failed-at"))
                .viewer_time_zone(),
        )
        .entry(TextEntry::make("reason").label(msg("fly-notify-dead-reason")))
        .entry(
            TextEntry::make("body")
                .label(msg("fly-notify-dead-body"))
                .copyable(),
        )
}

pub(super) fn actions() -> Vec<ResourceAction> {
    vec![
        popconfirmed(
            ACTION_REPLAY,
            Color::Warning,
            "fly-notify-dead-replay",
            "fly-notify-dead-replay-heading",
            "fly-notify-dead-replay-description",
            "fly-notify-dead-replay-done",
        ),
        popconfirmed(
            ACTION_PURGE,
            Color::Danger,
            "fly-notify-dead-purge",
            "fly-notify-dead-purge-heading",
            "fly-notify-dead-purge-description",
            "fly-notify-dead-purge-done",
        ),
        bulk_confirmed(
            ACTION_REPLAY_SELECTED,
            Color::Warning,
            "fly-notify-dead-replay",
            "fly-notify-dead-replay-selected-heading",
            "fly-notify-dead-replay-selected-description",
            "fly-notify-dead-replay-selected-done",
        ),
        bulk_confirmed(
            ACTION_PURGE_SELECTED,
            Color::Danger,
            "fly-notify-dead-purge",
            "fly-notify-dead-purge-selected-heading",
            "fly-notify-dead-purge-description",
            "fly-notify-dead-purge-selected-done",
        ),
    ]
}

fn popconfirmed(
    name: &str,
    color: Color,
    label: &'static str,
    heading: &'static str,
    description: &'static str,
    done: &'static str,
) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Record)
        .configure(|action| action.label(msg(label)).color(color))
        .popconfirm(msg(heading))
        .confirm_description(msg(description))
        .confirm_color(color)
        .confirm_label(msg(label))
        .success_notification(Text::msg(done))
}

fn bulk_confirmed(
    name: &str,
    color: Color,
    label: &'static str,
    heading: &'static str,
    description: &'static str,
    done: &'static str,
) -> ResourceAction {
    ResourceAction::new(name, ActionScope::Bulk)
        .configure(|action| {
            action
                .label(msg(label))
                .color(color)
                .requires_confirmation()
                .modal_heading(msg(heading))
                .modal_description(msg(description))
                .modal_submit_label(msg(label))
        })
        .success_notification(Text::msg(done))
}
