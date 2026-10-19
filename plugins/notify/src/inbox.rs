use crate::store::sql::now_ms;
use crate::store::{notifications, NotifyStore};
use crate::{NotifyError, Recipient};
use chrono::{DateTime, Utc};
use kxed_core::{Collection, Cursor, CursorQuery};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

/// 一条站内信。`body` 是发送时 `Notification::to_database` 的返回值。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DatabaseNotification {
    pub id: String,
    /// 发送时的 `Notification::NAME`。
    pub name: String,
    pub body: Value,
    /// 第一次标记已读的时间，未读时为 `None`。
    pub read_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// 一个收件人的站内信：`ctx.notifications(&to).unread().page(&query).await?`。
/// 每个操作都以这个收件人为条件，别人的通知读不到也改不了；`to` 必须取自可信身份，不取自请求参数。
#[must_use = "the inbox handle does nothing until one of its methods is awaited"]
pub struct Notifications {
    store: Result<Arc<NotifyStore>, NotifyError>,
    of: Recipient,
    unread_only: bool,
}

impl Notifications {
    pub(crate) fn new(store: Result<Arc<NotifyStore>, NotifyError>, of: &Recipient) -> Self {
        Self {
            store,
            of: of.clone(),
            unread_only: false,
        }
    }

    /// 收件人与发送时同样校验：`Recipient::entity` 手写的用户种类读不到任何人的站内信。
    fn store(&self) -> Result<&Arc<NotifyStore>, NotifyError> {
        let store = self.store.as_ref().map_err(Clone::clone)?;
        self.of.validate()?;
        Ok(store)
    }

    /// 只看未读，作用于 [`Self::page`]。
    pub fn unread(mut self) -> Self {
        self.unread_only = true;
        self
    }

    /// 新的在前的一页。`query` 是 handler 参数里的 `CursorQuery`（`?after=<token>&limit=20`），
    /// 返回值可以直接作为响应。
    pub async fn page(
        &self,
        query: &CursorQuery,
    ) -> Result<Collection<DatabaseNotification>, NotifyError> {
        let store = self.store()?;
        let before = query
            .after()
            .map(|cursor| cursor.decode::<(String,)>())
            .transpose()
            .map_err(|_| NotifyError::invalid("cursor does not belong to a notification page"))?;
        let before = before.as_ref().map(|(id,)| id.as_str());
        let limit = query.limit();
        // 多取一条只为判断后面还有没有。
        let wanted = limit.saturating_add(1);
        let mut rows = notifications::page(
            &**store.database(),
            &self.of,
            self.unread_only,
            before,
            wanted,
        )
        .await?;
        let more = rows.len() as u64 > limit;
        rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        let next = rows
            .last()
            .filter(|_| more)
            .map(|last| Cursor::new(vec![json!(last.id)]));
        Ok(Collection::cursored(rows, next, query))
    }

    pub async fn unread_count(&self) -> Result<u64, NotifyError> {
        let store = self.store()?;
        notifications::unread_count(&**store.database(), &self.of).await
    }

    /// 把一条通知标为已读。`Ok(false)` 表示它不属于这个收件人、不存在或已经读过。
    pub async fn mark_read(&self, id: &str) -> Result<bool, NotifyError> {
        let store = self.store()?;
        let db = &**store.database();
        Ok(notifications::mark_read(db, &self.of, Some(id), now_ms()).await? > 0)
    }

    /// 把这个收件人的全部未读标为已读，返回标记的条数。
    pub async fn mark_all_read(&self) -> Result<u64, NotifyError> {
        let store = self.store()?;
        notifications::mark_read(&**store.database(), &self.of, None, now_ms()).await
    }

    /// 删除一条通知。`Ok(false)` 表示它不属于这个收件人或不存在。
    pub async fn delete(&self, id: &str) -> Result<bool, NotifyError> {
        let store = self.store()?;
        Ok(notifications::delete(&**store.database(), &self.of, id).await? > 0)
    }
}
