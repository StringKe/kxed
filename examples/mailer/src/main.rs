//! 事务邮件：下单后把回执交给带死信的持久 Task，Task 经 SMTP 发信，临时故障按退避重试，永久拒收进死信。

mod mail;
#[cfg(test)]
mod tests;

use kxed::prelude::*;
use mail::Mailer;

const SMTP_HOST_ENV: &str = "MAILER_SMTP_HOST";
const SMTP_PORT_ENV: &str = "MAILER_SMTP_PORT";

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let host = std::env::var(SMTP_HOST_ENV).unwrap_or_else(|_| "127.0.0.1".to_owned());
    let port = match std::env::var(SMTP_PORT_ENV) {
        Ok(port) => App::exit_on_config_error(
            port.parse::<u16>()
                .map_err(|_| format!("{SMTP_PORT_ENV} must be a TCP port")),
        )?,
        Err(_) => 2525,
    };
    let mailer = Mailer::builder_dangerous(host).port(port).build();
    App::exit_on_config_error(app(ConfigLoader::new(), mailer))?
        .run()
        .await
}

pub(crate) fn app(loader: ConfigLoader, mailer: Mailer) -> kxed::Result<App> {
    let runtime = RuntimeConfig::from_repository(loader.load()?)?;
    Ok(App::new()
        .runtime_config(runtime)
        .provide(mailer)
        .routes(|router| {
            router.route("/orders/{order}/receipt", post(mail::order_receipt));
        }))
}
