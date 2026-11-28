//! 在线推送通知：`POST /notify/{subject}` 在业务事务里写 outbox，由后台 relay 按租约推给 `/ws` 上绑定同一 uid 的连接。
//! `cargo xtask db-outage` 用它证明业务库中断下 outbox 行被交还、恢复后每条通知都送达。

use super::ClientMessage;
use kxed::net::Uid;
use kxed::plugins::notify::{AppCtxNotify, Channels, Notification, NotifyStore, Recipient};
use kxed::plugins::openapi::utoipa;
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed::plugins::seaorm::{async_trait, MigrationLock};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

pub(super) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }
}

pub(super) fn lock() -> MigrationLock {
    MigrationLock::new("full-backend.migrations")
}

struct Notice {
    text: String,
}

impl Notification for Notice {
    const NAME: &'static str = "full_backend.notice";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database().push()
    }

    fn to_database(&self) -> Value {
        json!({ "text": self.text })
    }
}

#[utoipa::path(
    post, path = "/notify/{subject}", tag = "events", request_body = ClientMessage,
    params(("subject" = String, Path, description = "Subject of the recipient in the default guard")),
    responses(
        (status = 200, description = "Notification id; it is pushed to the recipient's connections by the relay", body = String),
        (status = 503, description = "The business database is temporarily unavailable; nothing was written"),
    ),
)]
pub(super) async fn notify_user(
    Path(subject): Path<String>,
    ctx: AppCtx,
    Json(message): Json<ClientMessage>,
) -> Result<String, AppErr> {
    let to = Uid::of(&ctx.default_guard()?, &subject);
    let transaction = ctx.db()?.begin_write().await?;
    let sent = ctx
        .notify(&to, Notice { text: message.text })
        .within(&transaction)
        .await?;
    transaction.commit().await?;
    Ok(sent.id)
}

#[utoipa::path(
    get, path = "/notify/{subject}", tag = "events",
    params(("subject" = String, Path, description = "Subject of the recipient in the default guard")),
    responses((status = 200, description = "Recipient inbox page", body = Value)),
)]
pub(super) async fn inbox(
    Path(subject): Path<String>,
    ctx: AppCtx,
    query: CursorQuery,
) -> Result<Json<Value>, AppErr> {
    let to = Uid::of(&ctx.default_guard()?, &subject);
    let page = ctx.notifications(&to).page(&query).await?;
    Ok(Json(json!(page)))
}
