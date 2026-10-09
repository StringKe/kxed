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

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("token") {
        let (Some(subject), Some(email)) = (args.next(), args.next()) else {
            return Err("usage: kxed-mailer token <uid> <email>".into());
        };
        let key = access::jwt_key(ConfigLoader::new())?;
        println!("{}", access::sign(&key, &subject, &email)?);
        return Ok(());
    }
    App::exit_on_config_error(app(|| Ok(ConfigLoader::new())))?
        .run()
        .await
}

/// 加载两次同一组来源：第一次只取签名密钥，第二次把 JWT 校验作为 override 写入。
pub(crate) fn app(loader: impl Fn() -> kxed::Result<ConfigLoader>) -> kxed::Result<App> {
    let key = access::jwt_key(loader()?)?;
    let mut overridden = loader()?;
    for (path, value) in access::overrides(&key) {
        overridden = overridden.with_override(path, value)?;
    }
    let runtime = RuntimeConfig::from_repository(overridden.load()?)?;
    let mailer = runtime.repository().section::<MailConfig>()?.mailer();
    Ok(App::new()
        .runtime_config(runtime)
        .provide(mailer)
        .plugin(AuthPlugin::new())
        .routes(|router| {
            router
                .route("/orders/{order}/paid", post(paid::order_paid))
                .route("/orders/{order}/receipt", post(mail::order_receipt));
        }))
}
