//! 事务邮件：已登录用户付款后，durable Event 订阅经 SMTP 把回执发到该用户自己的邮箱（首选写法）；
//! 对照写法是 handler 直接提交带死信的 Normal Task；发货通知经 notify 的应用自建 `mail` 通道发信。

mod access;
mod mail;
mod notice;
mod paid;
#[cfg(test)]
mod tests;

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::notify::NotifyPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;
use mail::MailConfig;
use notice::{MailChannel, MAIL};

const DEFAULT_DATABASE: &str = "sqlite://mailer.sqlite?mode=rwc";

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app(ConfigLoader::new())?.run().await
}

pub(crate) fn app(loader: ConfigLoader) -> kxed::Result<App> {
    let loader = loader.with_default("database.url", DEFAULT_DATABASE)?;
    Ok(App::new()
        .config(access::require_auth(loader)?)
        .provide_with(|config| Ok(config.config::<MailConfig>()?.mailer()))
        .plugin(AuthPlugin::new())
        .plugin(SeaOrmPlugin::new().migrate::<notice::Migrator>(notice::migration_lock()))
        .plugin(NotifyPlugin::new().with_channel(MAIL, MailChannel))
        .routes(|router| {
            router
                .route("/orders/{order}/paid", post(paid::order_paid))
                .route("/orders/{order}/receipt", post(mail::order_receipt))
                .route("/orders/{order}/shipped", post(notice::order_shipped));
        }))
}
