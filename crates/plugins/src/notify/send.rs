use crate::notify::channel::{ChannelRegistry, PUSH};
use crate::notify::notification::{encode_body, validate_name};
use crate::notify::store::sql::{millis, now_ms};
use crate::notify::store::{NewNotification, NotifyStore, OutboxDelivery};
use crate::notify::{Channels, Notification, NotifyError, Recipient};
use crate::seaorm::sea_orm::DatabaseTransaction;
use crate::seaorm::sea_orm::prelude::DateTimeUtc;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// 一次发送的结果。`id` 是通知 id：站内信的主键，也随在线推送下发，客户端据它去重与标记已读。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub id: String,
    /// 这次实际走的通道，`via` 返回空集合时为空。
    pub channels: Channels,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum DeliverySchedule {
    At(i64),
    Delay(Duration),
}

impl DeliverySchedule {
    pub(crate) fn resolve_ms(self, now: i64) -> i64 {
        match self {
            Self::At(ms) => ms.max(0),
            Self::Delay(delay) => now.saturating_add(millis(delay)),
        }
    }
}

pub(crate) fn datetime_to_ms(at: DateTimeUtc) -> i64 {
    let millis = at.unix_timestamp_nanos() / 1_000_000;
    i64::try_from(millis).unwrap_or(if millis < 0 { 0 } else { i64::MAX })
}

/// 通道正文在构造时就序列化好：之后的 future 不借用调用方的通知值。
pub(crate) struct Prepared {
    pub(crate) id: String,
    pub(crate) to: Recipient,
    pub(crate) name: &'static str,
    pub(crate) channels: Channels,
    pub(crate) database: Option<String>,
    pub(crate) push: Option<String>,
    /// 应用通道的名字与正文。
    pub(crate) custom: Vec<(String, String)>,
}

impl Prepared {
    pub(crate) fn has_outbox(&self) -> bool {
        self.push.is_some() || !self.custom.is_empty()
    }

    pub(crate) fn to_batch(&self, created_at_ms: i64, deliver_at_ms: i64) -> NewNotification {
        let push = self.push.as_ref().map(|body| (PUSH, body));
        let custom = self
            .custom
            .iter()
            .map(|(channel, body)| (channel.as_str(), body));
        let deliveries = push
            .into_iter()
            .chain(custom)
            .map(|(channel, body)| OutboxDelivery {
                id: 0,
                notification_id: self.id.clone(),
                channel: channel.to_owned(),
                recipient: self.to.clone(),
                name: self.name.to_owned(),
                body: body.clone(),
                attempts: 0,
            })
            .collect();
        NewNotification {
            id: self.id.clone(),
            recipient: self.to.clone(),
            name: self.name.to_owned(),
            database_body: self.database.clone(),
            deliveries,
            created_at_ms,
            deliver_at_ms,
        }
    }
}

/// `ctx.notify(..)` 的结果，`.await` 时才写入。不带 `.within` 时站内信与待投递行在一个事务里自行提交；带 `.within` 时随调用方的事务提交或回滚。
#[must_use = "a notification is only sent when awaited"]
pub struct Notify<'a> {
    store: Result<Arc<NotifyStore>, NotifyError>,
    prepared: Result<Prepared, NotifyError>,
    schedule: Option<DeliverySchedule>,
    transaction: Option<&'a DatabaseTransaction>,
}

impl Notify<'static> {
    pub(crate) fn new<N: Notification>(
        store: Result<Arc<NotifyStore>, NotifyError>,
        to: &Recipient,
        notification: &N,
    ) -> Self {
        let prepared = match &store {
            Ok(store) => prepare(store.channels(), to, notification),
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

impl<'a> Notify<'a> {
    /// 指定最早投递时刻（UTC）；零 schema 变更直接写入 outbox 的 `lease_until` 列，到期前不会被 relay 认领。
    pub fn deliver_at(mut self, at: DateTimeUtc) -> Self {
        self.schedule = Some(DeliverySchedule::At(datetime_to_ms(at)));
        self
    }

    /// 相对当前提交时刻延迟 `delay` 后再允许 relay 认领投递。
    pub fn delay(mut self, delay: Duration) -> Self {
        self.schedule = Some(DeliverySchedule::Delay(delay));
        self
    }

    /// 在调用方的 sea-orm 事务里写入：事务提交后通知才存在、才会推送，回滚则什么都不留下。
    /// 事务须开在 `SeaOrmPlugin` 的库上；返回错误时调用方回滚（`?` 丢弃事务即回滚）。
    pub fn within<'c>(self, transaction: &'c DatabaseTransaction) -> Notify<'c>
    where
        'a: 'c,
    {
        Notify {
            store: self.store,
            prepared: self.prepared,
            schedule: self.schedule,
            transaction: Some(transaction),
        }
    }
}

impl<'a> IntoFuture for Notify<'a> {
    type Output = Result<Sent, NotifyError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move {
            let store = self.store?;
            let prepared = self.prepared?;
            if prepared.channels.is_empty() {
                return Ok(Sent {
                    id: prepared.id,
                    channels: prepared.channels,
                });
            }
            let now = now_ms();
            let deliver_at_ms = self.schedule.map_or(0, |schedule| schedule.resolve_ms(now));
            let batch = prepared.to_batch(now, deliver_at_ms);
            let started = std::time::Instant::now();
            let channels_label = kxed_core::debug_trace::is_recording().then(|| {
                format!(
                    "{}{}{}",
                    if prepared.database.is_some() {
                        "db,"
                    } else {
                        ""
                    },
                    if prepared.push.is_some() { "push," } else { "" },
                    if prepared.custom.is_empty() {
                        ""
                    } else {
                        "custom"
                    },
                )
            });
            let write_res: Result<(), NotifyError> = match self.transaction {
                Some(transaction) => store
                    .backend()
                    .insert_notification_batch_in_txn(transaction, batch)
                    .await
                    .map(|_| ()),
                None => match store.backend().insert_notification_batch(batch).await {
                    Ok(_) => {
                        if prepared.has_outbox() && deliver_at_ms <= now {
                            store.wake();
                        }
                        if prepared.database.is_some() && prepared.push.is_none() {
                            store.refresh_inbox(&prepared.to, &prepared.id).await;
                        }
                        Ok(())
                    }
                    Err(err) => Err(err),
                },
            };
            if let Some(channels_label) = channels_label.as_deref() {
                crate::outbox::trace::record_event(
                    "notify.send",
                    "notify",
                    channels_label.trim_end_matches(','),
                    prepared.name,
                    started,
                    write_res.is_err(),
                );
            }
            write_res?;
            Ok(Sent {
                id: prepared.id,
                channels: prepared.channels,
            })
        })
    }
}

pub(crate) fn prepare<N: Notification>(
    registered: &ChannelRegistry,
    to: &Recipient,
    notification: &N,
) -> Result<Prepared, NotifyError> {
    validate_name(N::NAME)?;
    to.validate()?;
    let channels = notification.via(to);
    if channels.has_push() && !to.is_user() {
        return Err(NotifyError::invalid(format!(
            "the push channel only reaches Recipient::user; {:?} recipients have no connections",
            to.kind()
        )));
    }
    let custom = channels
        .custom_names()
        .map(|name| {
            if !registered.contains(name) {
                return Err(NotifyError::invalid(format!(
                    "notify channel {name:?} is not registered; add it with NotifyPlugin::with_channel"
                )));
            }
            let body = encode_body(name, &notification.to_channel(name))?;
            Ok((name.to_owned(), body))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let database = channels
        .has_database()
        .then(|| encode_body("database", &notification.to_database()))
        .transpose()?;
    let push = channels
        .has_push()
        .then(|| encode_body(PUSH, &notification.to_push()))
        .transpose()?;
    Ok(Prepared {
        // 19 位前导补零的 64 位 SnowflakeId 字节序与时间数值序一致：站内信按 id 倒序就是新的在前，游标也只需要这一列。
        id: kxed_utils::id::next_id().to_sortable_string(),
        to: to.clone(),
        name: N::NAME,
        channels,
        database,
        push,
        custom,
    })
}
