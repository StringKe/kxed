use super::{msg, text, NotifyAdmin, NotifyChannelView, StoreNotifyAdmin, DEFAULT_NOTIFY_OPS_ACTION};
use crate::notify::{NotifyStore, MAX_REPLAY_ROWS};
use kxed_livecell::fly::sdui::{
    cell_text, Color, Infolist, NumberColumn, NumberEntry, PageLanguage, PreEscaped, Record,
    RecordPage, Schema, SortDirection, Table, TableQuery, TableSort, TableState, Text, TextColumn,
    TextEntry, Viewer,
};
use kxed_livecell::fly::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation, ResourceRoutes,
};
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::sync::Arc;

const ACTION_REPLAY_CHANNEL: &str = "replay_channel";

/// Fly 后台通知通道积压与死信统计资源，支持按通道批量重放死信。
#[derive(Clone)]
pub struct NotifyChannelsResource {
    admin: Arc<dyn NotifyAdmin>,
    action: String,
}

impl NotifyChannelsResource {
    /// 基于 [`NotifyAdmin`] 构造通知通道运维页，默认检查 `Ops::Action::"ManageNotify"`。
    pub fn new(admin: Arc<dyn NotifyAdmin>) -> Self {
        Self {
            admin,
            action: DEFAULT_NOTIFY_OPS_ACTION.to_owned(),
        }
    }

    /// 直接基于 [`NotifyStore`] 构造通知通道运维页。
    pub fn from_store(store: Arc<NotifyStore>) -> Self {
        Self::new(Arc::new(StoreNotifyAdmin::new(store)))
    }

    #[must_use]
    pub fn with_action(mut self, action: impl Into<String>) -> Self {
        self.action = action.into();
        self
    }

    async fn is_operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        viewer
            .can_action(&self.action)
            .await
            .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))
    }
}

fn channel_to_value(row: &NotifyChannelView) -> Value {
    json!({
        "id": row.channel,
        "channel": row.channel,
        "pending": row.pending,
        "oldest_pending_secs": row.oldest_pending_secs,
        "dead_letters": row.dead_letters,
    })
}

fn sort_channels(rows: &mut [NotifyChannelView], query: &TableQuery) {
    let sort = query.sorts().first();
    let (column, direction) = match sort {
        Some(spec) => (spec.column(), spec.direction()),
        None => ("channel", SortDirection::Ascending),
    };
    rows.sort_by(|left, right| {
        let ord = match column {
            "pending" => left.pending.cmp(&right.pending),
            "oldest_pending_secs" => left.oldest_pending_secs.cmp(&right.oldest_pending_secs),
            "dead_letters" => left.dead_letters.cmp(&right.dead_letters),
            _ => left.channel.cmp(&right.channel),
        };
        let directed = match direction {
            SortDirection::Ascending => ord,
            SortDirection::Descending => ord.reverse(),
        };
        if directed == Ordering::Equal {
            left.channel.cmp(&right.channel)
        } else {
            directed
        }
    });
}

impl ResourceContract for NotifyChannelsResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("notify-channels")
    }

    fn label() -> String {
        "Notification channel".to_owned()
    }

    fn plural_label() -> String {
        "Notification channels".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-notify-channels-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-notify-channels-plural-label")
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(kxed_livecell::sdui::icons::bell())
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-notify-channels-empty"))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-notify-channels-empty-description"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("channel"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .searchable()
            .refreshable()
            .column(
                TextColumn::make("channel")
                    .label(msg("fly-notify-channels-channel"))
                    .nowrap()
                    .sortable(),
            )
            .column(
                NumberColumn::make("pending")
                    .label(msg("fly-notify-channels-pending"))
                    .sortable(),
            )
            .column(
                NumberColumn::make("oldest_pending_secs")
                    .label(msg("fly-notify-channels-oldest-pending"))
                    .placeholder("—")
                    .sortable(),
            )
            .column(
                NumberColumn::make("dead_letters")
                    .label(msg("fly-notify-channels-dead-letters"))
                    .sortable(),
            )
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_sort(TableSort::ascending("channel"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .entry(
                TextEntry::make("channel")
                    .label(msg("fly-notify-channels-channel"))
                    .copyable(),
            )
            .entry(NumberEntry::make("pending").label(msg("fly-notify-channels-pending")))
            .entry(
                NumberEntry::make("oldest_pending_secs")
                    .label(msg("fly-notify-channels-oldest-pending"))
                    .placeholder("—"),
            )
            .entry(
                NumberEntry::make("dead_letters")
                    .label(msg("fly-notify-channels-dead-letters")),
            )
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions() -> Vec<ResourceAction> {
        let replay = ResourceAction::new(ACTION_REPLAY_CHANNEL, ActionScope::Record)
            .configure(|action| {
                action
                    .label(msg("fly-notify-channels-replay"))
                    .color(Color::Warning)
            })
            .popconfirm(msg("fly-notify-channels-replay-heading"))
            .confirm_description(msg("fly-notify-channels-replay-description"))
            .confirm_color(Color::Warning)
            .confirm_label(msg("fly-notify-channels-replay"))
            .success_notification(Text::msg("fly-notify-channels-replay-done"));
        vec![replay]
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.is_operator(viewer).await? {
            Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View))
        } else {
            Ok(ResourceAccess::none())
        }
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&String>,
    ) -> Result<bool, ResourceError> {
        if action != ACTION_REPLAY_CHANNEL || !self.is_operator(viewer).await? {
            return Ok(false);
        }
        let Some(channel) = id else {
            return Ok(false);
        };
        let rows = self.admin.channels().await?;
        Ok(rows
            .iter()
            .find(|row| row.channel == *channel)
            .is_some_and(|row| row.dead_letters > 0))
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<String>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        if action != ACTION_REPLAY_CHANNEL {
            return Err(ResourceError::operation(ResourceErrorKind::NotFound));
        }
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let ActionTarget::Record(channel) = target else {
            return Err(ResourceError::operation(ResourceErrorKind::Invalid));
        };
        let _ = self.admin.replay_channel(channel, MAX_REPLAY_ROWS).await?;
        Ok(())
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let mut rows = self.admin.channels().await?;
        let search = query.search().trim().to_ascii_lowercase();
        if !search.is_empty() {
            rows.retain(|row| row.channel.to_ascii_lowercase().contains(&search));
        }
        sort_channels(&mut rows, query);
        let total = rows.len() as u64;
        let records = rows
            .iter()
            .map(|row| Record::new(row.channel.clone(), channel_to_value(row)));
        Ok(RecordPage::new(records).with_total(total))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let rows = self.admin.channels().await?;
        let row = rows
            .into_iter()
            .find(|row| row.channel == *id)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        Ok(channel_to_value(&row))
    }
}
