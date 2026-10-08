//! 事务邮件：已登录用户请求订单回执，回执交给带死信的持久 Task，Task 经 SMTP 发到该用户自己的邮箱，临时故障按退避重试，永久拒收进死信。

mod access;
mod mail;
#[cfg(test)]
mod tests;

use kxed::plugins::auth::AuthPlugin;
use kxed::prelude::*;
use mail::Mailer;

const SMTP_HOST_ENV: &str = "MAILER_SMTP_HOST";
const SMTP_PORT_ENV: &str = "MAILER_SMTP_PORT";
const JWT_KEY_ENV: &str = "MAILER_JWT_KEY_BASE64";

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let key = App::exit_on_config_error(
        std::env::var(JWT_KEY_ENV)
            .map_err(|_| format!("{JWT_KEY_ENV} must hold the base64 HS256 key")),
    )?;
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("token") {
        let (Some(subject), Some(email)) = (args.next(), args.next()) else {
            return Err("usage: kxed-mailer token <uid> <email>".into());
        };
        println!("{}", access::sign(&key, &subject, &email)?);
        return Ok(());
    }
    let host = std::env::var(SMTP_HOST_ENV).unwrap_or_else(|_| "127.0.0.1".to_owned());
    let port = match std::env::var(SMTP_PORT_ENV) {
        Ok(port) => App::exit_on_config_error(
            port.parse::<u16>()
                .map_err(|_| format!("{SMTP_PORT_ENV} must be a TCP port")),
        )?,
        Err(_) => 2525,
    };
    let mailer = Mailer::builder_dangerous(host).port(port).build();
    App::exit_on_config_error(app(ConfigLoader::new(), mailer, &key))?
        .run()
        .await
}

pub(crate) fn app(loader: ConfigLoader, mailer: Mailer, jwt_key: &str) -> kxed::Result<App> {
    let mut loader = loader;
    for (path, value) in access::overrides(jwt_key) {
        loader = loader.with_override(path, value)?;
    }
    let runtime = RuntimeConfig::from_repository(loader.load()?)?;
    Ok(App::new()
        .runtime_config(runtime)
        .provide(mailer)
        .plugin(AuthPlugin::new())
        .routes(|router| {
            router.route("/orders/{order}/receipt", post(mail::order_receipt));
        }))
}
