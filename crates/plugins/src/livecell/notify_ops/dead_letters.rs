use super::dead_letters_view::{
    self, ACTION_PURGE, ACTION_PURGE_SELECTED, ACTION_REPLAY, ACTION_REPLAY_SELECTED,
};
use super::{
    DEFAULT_NOTIFY_OPS_ACTION, NotifyAdmin, NotifyDeadLetterView, StoreNotifyAdmin,
    system_time_secs, text,
};
use crate::notify::{MAX_PURGE_IDS, NotifyStore};
use kxed_livecell::fly::sdui::{
    Infolist, PageLanguage, PreEscaped, Record, RecordPage, Schema, Table, TableQuery, TableState,
    Viewer, cell_text,
};
use kxed_livecell::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation, ResourceRoutes,
};
use serde_json::{Value, json};
use std::sync::Arc;

/// Fly 后台通知死信分页资源，支持按通道筛选、单条/批量重放与清理。
#[derive(Clone)]
pub struct NotifyDeadLettersResource {
    admin: Arc<dyn NotifyAdmin>,
    action: String,
}

impl NotifyDeadLettersResource {
    /// 基于 [`NotifyAdmin`] 构造通知死信运维页，默认检查 `Ops::Action::"ManageNotify"`。
    pub fn new(admin: Arc<dyn NotifyAdmin>) -> Self {
        Self {
            admin,
            action: DEFAULT_NOTIFY_OPS_ACTION.to_owned(),
        }
    }

    /// 直接基于 [`NotifyStore`] 构造通知死信运维页。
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

    async fn find_dead_letter(
        &self,
        target_id: u64,
    ) -> Result<Option<NotifyDeadLetterView>, ResourceError> {
        let mut after: Option<u64> = None;
        for _ in 0..64 {
            let page = self.admin.dead_letters(None, after, 256).await?;
            if let Some(found) = page.rows.into_iter().find(|row| row.id == target_id) {
                return Ok(Some(found));
            }
            match page.next {
                Some(cursor) => after = Some(cursor),
                None => return Ok(None),
            }
        }
        Ok(None)
    }
}

fn dead_letter_to_value(row: &NotifyDeadLetterView) -> Value {
    let recipient = format!("{}:{}", row.recipient_kind, row.recipient_id);
    json!({
        "id": row.id.to_string(),
        "outbox_id": row.outbox_id.to_string(),
        "notification_id": row.notification_id,
        "channel": row.channel,
        "recipient": recipient,
        "name": row.name,
        "attempts": row.attempts,
        "reason": row.reason,
        "failed_at": system_time_secs(row.failed_at),
        "body": row.body,
    })
}

fn parse_id(raw: &str) -> Result<u64, ResourceError> {
    raw.parse::<u64>()
        .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))
}

fn parse_ids(ids: &[String]) -> Result<Vec<u64>, ResourceError> {
    if ids.is_empty() || ids.len() > MAX_PURGE_IDS {
        return Err(ResourceError::operation(ResourceErrorKind::Invalid));
    }
    ids.iter().map(|raw| parse_id(raw)).collect()
}

impl ResourceContract for NotifyDeadLettersResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("notify-dead-letters")
    }

    fn label() -> String {
        "Notification dead letter".to_owned()
    }

    fn plural_label() -> String {
        "Notification dead letters".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-notify-dead-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-notify-dead-plural-label")
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(kxed_livecell::sdui::icons::alert_triangle())
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-notify-dead-empty"))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-notify-dead-empty-description"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("id"))
    }

    fn table(state: &TableState) -> Table {
        dead_letters_view::table(state)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        dead_letters_view::infolist(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        dead_letters_view::actions()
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
        _id: Option<&String>,
    ) -> Result<bool, ResourceError> {
        let known = matches!(
            action,
            ACTION_REPLAY | ACTION_PURGE | ACTION_REPLAY_SELECTED | ACTION_PURGE_SELECTED
        );
        Ok(known && self.is_operator(viewer).await?)
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<String>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        match (action, target) {
            (ACTION_REPLAY, ActionTarget::Record(id)) => {
                let _ = self.admin.replay_by_id(&[parse_id(id)?]).await?;
                Ok(())
            }
            (ACTION_PURGE, ActionTarget::Record(id)) => {
                let _ = self.admin.purge_by_id(&[parse_id(id)?]).await?;
                Ok(())
            }
            (ACTION_REPLAY_SELECTED, ActionTarget::Bulk(ids)) => {
                let _ = self.admin.replay_by_id(&parse_ids(ids)?).await?;
                Ok(())
            }
            (ACTION_PURGE_SELECTED, ActionTarget::Bulk(ids)) => {
                let _ = self.admin.purge_by_id(&parse_ids(ids)?).await?;
                Ok(())
            }
            _ => Err(ResourceError::operation(ResourceErrorKind::Invalid)),
        }
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let channel = query
            .filters()
            .get("channel")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let after = query.cursor().map(parse_id).transpose()?;
        let limit = u64::from(query.per_page().clamp(1, 256));
        let page = self.admin.dead_letters(channel, after, limit).await?;
        let records = page
            .rows
            .iter()
            .map(|row| Record::new(row.id.to_string(), dead_letter_to_value(row)));
        Ok(RecordPage::new(records).with_cursors(None, page.next.map(|id| id.to_string())))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let row = self
            .find_dead_letter(parse_id(id)?)
            .await?
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        Ok(dead_letter_to_value(&row))
    }
}
