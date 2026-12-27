use crate::notify::send::{DeliverySchedule, Prepared, Sent, datetime_to_ms, prepare};
use crate::notify::store::NotifyStore;
use crate::notify::store::sql::now_ms;
use crate::notify::{Notification, NotifyError, Recipient};
use crate::seaorm::sea_orm::DatabaseTransaction;
use crate::seaorm::sea_orm::prelude::DateTimeUtc;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// `ctx.notify_many(..)` 的批量发送句柄，`.await` 时使用 multi-row INSERT 原子写入全部收件人的站内信与 outbox 行。
#[must_use = "a batch notification is only sent when awaited"]
pub struct NotifyMany<'a> {
    store: Result<Arc<NotifyStore>, NotifyError>,
    prepared: Result<Vec<Prepared>, NotifyError>,
    schedule: Option<DeliverySchedule>,
    transaction: Option<&'a DatabaseTransaction>,
}

impl NotifyMany<'static> {
    pub(crate) fn new<R, I, N>(
        store: Result<Arc<NotifyStore>, NotifyError>,
        recipients: I,
        notification: &N,
    ) -> Self
    where
        R: Into<Recipient>,
        I: IntoIterator<Item = R>,
        N: Notification,
    {
        let prepared = match &store {
            Ok(store) => recipients
                .into_iter()
                .map(|recipient| prepare(store.channels(), &recipient.into(), notification))
                .collect(),
            Err(error) => Err(error.clone()),
        };
        Self {
            store,
            prepared,
            schedule: None,
            transaction: None,
        }
    }
}

impl<'a> NotifyMany<'a> {
    /// 指定整批通知的最早投递时刻（UTC），直接写入 outbox `lease_until` 列。
    pub fn deliver_at(mut self, at: DateTimeUtc) -> Self {
        self.schedule = Some(DeliverySchedule::At(datetime_to_ms(at)));
        self
    }

    /// 相对提交时刻延迟 `delay` 后再允许 relay 认领投递。
    pub fn delay(mut self, delay: Duration) -> Self {
        self.schedule = Some(DeliverySchedule::Delay(delay));
        self
    }

    /// 在调用方的 sea-orm 事务里批量写入。
    pub fn within<'c>(self, transaction: &'c DatabaseTransaction) -> NotifyMany<'c>
    where
        'a: 'c,
    {
        NotifyMany {
            store: self.store,
            prepared: self.prepared,
            schedule: self.schedule,
            transaction: Some(transaction),
        }
    }

    /// 显式按单收件人隔离单元逐条写入（事务外各自独立事务，事务内使用 savepoint 隔离；不支持单收件人事务隔离的后端会在写入前拒绝）。
    /// 全部收件人成功时返回 `Ok(outcomes)`；任一收件人失败时返回 `Err(NotifyError::BatchFailed { outcomes })`，按原顺序保留每人结果以便仅重试失败项。
    pub async fn send_individually(
        self,
    ) -> Result<Vec<(Recipient, Result<Sent, NotifyError>)>, NotifyError> {
        let store = self.store?;
        let prepared = self.prepared?;
        if self.transaction.is_some() && !store.backend().supports_isolated_txn_writes() {
            return Err(NotifyError::invalid(
                "the configured notify store backend does not support isolated per-recipient writes within a SQL transaction (notify_many().within().send_individually())",
            ));
        }
        if prepared.is_empty() {
            return Ok(Vec::new());
        }
        let now = now_ms();
        let deliver_at_ms = self.schedule.map_or(0, |schedule| schedule.resolve_ms(now));
        let mut results = Vec::with_capacity(prepared.len());
        let mut should_wake = false;
        let mut has_failure = false;
        for item in prepared {
            let recipient = item.to.clone();
            if item.channels.is_empty() {
                results.push((
                    recipient,
                    Ok(Sent {
                        id: item.id,
                        channels: item.channels,
                    }),
                ));
                continue;
            }
            let batch = item.to_batch(now, deliver_at_ms);
            let write_res = match self.transaction {
                Some(transaction) => {
                    store
                        .backend()
                        .insert_notification_batch_isolated_in_txn(transaction, batch)
                        .await
                }
                None => store.backend().insert_notification_batch(batch).await,
            };
            match write_res {
                Ok(()) => {
                    if self.transaction.is_none() {
                        if item.has_outbox() && deliver_at_ms <= now {
                            should_wake = true;
                        }
                        if item.database.is_some() && item.push.is_none() {
                            store.refresh_inbox(&item.to, &item.id).await;
                        }
                    }
                    results.push((
                        recipient,
                        Ok(Sent {
                            id: item.id,
                            channels: item.channels,
                        }),
                    ));
                }
                Err(error) => {
                    has_failure = true;
                    results.push((recipient, Err(error)));
                }
            }
        }
        if should_wake {
            store.wake();
        }
        if has_failure {
            return Err(NotifyError::BatchFailed { outcomes: results });
        }
        Ok(results)
    }
}

impl<'a> IntoFuture for NotifyMany<'a> {
    type Output = Result<Vec<Sent>, NotifyError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let store = self.store?;
            let prepared = self.prepared?;
            if prepared.is_empty() {
                return Ok(Vec::new());
            }
            let now = now_ms();
            let deliver_at_ms = self.schedule.map_or(0, |schedule| schedule.resolve_ms(now));
            let batches: Vec<_> = prepared
                .iter()
                .filter(|item| !item.channels.is_empty())
                .map(|item| item.to_batch(now, deliver_at_ms))
                .collect();
            let has_outbox = prepared.iter().any(Prepared::has_outbox);
            if !batches.is_empty() {
                match self.transaction {
                    Some(transaction) => {
                        store
                            .backend()
                            .insert_notification_batches_in_txn(transaction, batches)
                            .await?;
                    }
                    None => {
                        store.backend().insert_notification_batches(batches).await?;
                        if has_outbox && deliver_at_ms <= now {
                            store.wake();
                        }
                        for item in &prepared {
                            if item.database.is_some() && item.push.is_none() {
                                store.refresh_inbox(&item.to, &item.id).await;
                            }
                        }
                    }
                }
            }
            Ok(prepared
                .into_iter()
                .map(|item| Sent {
                    id: item.id,
                    channels: item.channels,
                })
                .collect())
        })
    }
}
