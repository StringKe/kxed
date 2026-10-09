//! 事务邮件：已登录用户付款后，durable Event 订阅经 SMTP 把回执发到该用户自己的邮箱（首选写法）；
//! 对照写法是 handler 直接提交带死信的 Normal Task。临时故障按退避重试，永久拒收进死信。

mod access;
mod mail;
mod paid;
#[cfg(test)]
mod tests;

use kxed::plugins::auth::AuthPlugin;
use kxed::prelude::*;
use mail::MailConfig;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("token") {
        let (Some(subject), Some(email)) = (args.next(), args.next()) else {
            return Err("usage: kxed-mailer token <uid> <email>".into());
        };
        let secret = access::jwt_secret(ConfigLoader::new())?;
        println!(
            "{}",
            access::sign(secret.expose_secret(), &subject, &email)?
        );
        return Ok(());
    }
    app(ConfigLoader::new())?.run().await
}

pub(crate) fn app(loader: ConfigLoader) -> kxed::Result<App> {
    Ok(App::new()
        .config(access::require_auth(loader)?)
        .provide_with(|config| Ok(config.section::<MailConfig>()?.mailer()))
        .plugin(AuthPlugin::new())
        .routes(|router| {
            router
                .route("/orders/{order}/paid", post(paid::order_paid))
                .route("/orders/{order}/receipt", post(mail::order_receipt));
        }))
}
