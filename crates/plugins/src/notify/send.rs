use crate::notify::channel::{ChannelRegistry, PUSH};
use crate::notify::notification::{encode_body, validate_name};
use crate::notify::store::outbox::{self, Delivery};
use crate::notify::store::sql::{begin, failed, now_ms};
use crate::notify::store::{notifications, NotifyStore};
use crate::notify::{Channels, Notification, NotifyError, Recipient};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;

/// 一次发送的结果。`id` 是通知 id：站内信的主键，也随在线推送下发，客户端据它去重与标记已读。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub id: String,
    /// 这次实际走的通道，`via` 返回空集合时为空。
    pub channels: Channels,
}

/// 通道正文在构造时就序列化好：之后的 future 不借用调用方的通知值。
struct Prepared {
    id: String,
    to: Recipient,
    name: &'static str,
    channels: Channels,
    database: Option<String>,
    push: Option<String>,
    /// 应用通道的名字与正文。
    custom: Vec<(String, String)>,
}

/// `ctx.notify(..)` 的结果，`.await` 时才写入。不带 `.within` 时站内信与待投递行在一个事务里自行提交；带 `.within` 时随调用方的事务提交或回滚。
#[must_use = "a notification is only sent when awaited"]
pub struct Notify<'a> {
    store: Result<Arc<NotifyStore>, NotifyError>,
    prepared: Result<Prepared, NotifyError>,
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
            transaction: None,
        }
    }
}

impl<'a> Notify<'a> {
    /// 在调用方的 sea-orm 事务里写入：事务提交后通知才存在、才会推送，回滚则什么都不留下。
    /// 事务须开在 `SeaOrmPlugin` 的库上；返回错误时调用方回滚（`?` 丢弃事务即回滚）。
    pub fn within<'c>(self, transaction: &'c DatabaseTransaction) -> Notify<'c>
    where
        'a: 'c,
    {
        Notify {
            store: self.store,
            prepared: self.prepared,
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
            match self.transaction {
                Some(transaction) => write(transaction, &prepared).await?,
                None => {
                    let transaction = begin(store.database()).await?;
                    write(&transaction, &prepared).await?;
                    transaction
                        .commit()
                        .await
                        .map_err(failed("notification commit"))?;
                    // 带 `.within` 时提交时刻在调用方手里，那些行由 relay 的轮询领取。
                    if prepared.push.is_some() || !prepared.custom.is_empty() {
                        store.wake();
                    }
                    // 选了 push 的由 relay 推送时刷新；`.within` 的提交时刻不在这里，那些页面下次进入时才看到。
                    if prepared.database.is_some() && prepared.push.is_none() {
                        store.refresh_inbox(&prepared.to, &prepared.id).await;
                    }
                }
            }
            Ok(Sent {
                id: prepared.id,
                channels: prepared.channels,
            })
        })
    }
}

fn prepare<N: Notification>(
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

async fn write<C: ConnectionTrait>(db: &C, prepared: &Prepared) -> Result<(), NotifyError> {
    let created_at = now_ms();
    if let Some(body) = &prepared.database {
        let (id, to, name) = (&prepared.id, &prepared.to, prepared.name);
        notifications::insert(db, id, to, name, body, created_at).await?;
    }
    let push = prepared.push.as_ref().map(|body| (PUSH, body));
    let custom = prepared
        .custom
        .iter()
        .map(|(channel, body)| (channel.as_str(), body));
    for (channel, body) in push.into_iter().chain(custom) {
        let row = Delivery {
            id: 0,
            notification_id: prepared.id.clone(),
            channel: channel.to_owned(),
            recipient: prepared.to.clone(),
            name: prepared.name.to_owned(),
            body: body.clone(),
            attempts: 0,
        };
        outbox::insert(db, &row, created_at).await?;
    }
    Ok(())
}
