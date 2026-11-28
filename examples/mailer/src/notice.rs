//! 通知写法：发货通知经 `kxed-plugin-notify` 写站内信，同时经应用自建的 `mail` 通道发邮件。
//! 邮件通道与在线推送共用 outbox：SMTP 临时故障退避重试，永久拒收进 `notify dead` 死信，`Message-ID` 取 outbox 行号。

use crate::access;
use crate::mail::{rejected, send_mail, Mailer};
use kxed::plugins::notify::{
    ChannelDelivery, Channels, Notification, NotifyChannel, NotifyStore, Recipient,
};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed::plugins::seaorm::{async_trait, MigrationLock};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

/// 通道名，`NotifyPlugin::with_channel` 登记与 `Channels::custom` 选用写同一个名字。
pub(crate) const MAIL: &str = "mail";

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }
}

pub(crate) fn migration_lock() -> MigrationLock {
    MigrationLock::new("mailer.migrations")
}

pub(crate) struct OrderShipped {
    order_id: u64,
    email: String,
}

impl Notification for OrderShipped {
    const NAME: &'static str = "order_shipped";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().custom(MAIL)
    }

    fn to_database(&self) -> Value {
        json!({ "order": self.order_id })
    }

    /// 收件地址写进 outbox 行：relay 在别的进程、别的时刻投递，那时已经没有请求者的身份。
    fn to_channel(&self, _channel: &str) -> Value {
        json!({ "to": self.email, "order": self.order_id })
    }
}

#[derive(Deserialize)]
struct MailBody {
    to: String,
    order: u64,
}

/// 应用自建的邮件通道。`send_mail` 的 503 与 502 退避重试，422 进死信；重试与被其他进程接手时 `outbox_id` 不变，`Message-ID` 随之不变。
pub(crate) struct MailChannel;

impl NotifyChannel for MailChannel {
    type Error = AppErr;

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), AppErr> {
        let body: MailBody = kxed::serde_json::from_value(delivery.body.clone())
            .map_err(|_| rejected("invalid_message"))?;
        let mailer = ctx.require_state::<Mailer>()?;
        let message_id = format!("<notify-{}@example.com>", delivery.outbox_id);
        let subject = format!("Order {} has shipped", body.order);
        let text = format!("Order {} is on its way.", body.order);
        send_mail(&mailer, &message_id, &body.to, &subject, text).await
    }
}

/// 站内信与邮件只发给请求者本人：收件人是登录身份的 uid，邮件地址取自 token 的 `email` claim。
pub(crate) async fn order_shipped(
    ctx: AppCtx,
    Path(order): Path<u64>,
) -> Result<StatusCode, AppErr> {
    let (_, email) = access::requester(&ctx).await?;
    let me = ctx.require_identity().await?.uid();
    ctx.notify(
        me,
        OrderShipped {
            order_id: order,
            email,
        },
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}
