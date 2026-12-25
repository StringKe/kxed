//! SMTP 底层连接池与 TLS/认证构造。

use crate::mail::{MailAccountConfig, MailAuth, MailError, MailTlsMode};
use kxed_core::ExposeSecret;
use lettre::transport::smtp::PoolConfig;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::{AsyncSmtpTransport, Tokio1Executor};

pub(crate) fn build_smtp_transport(
    account: &MailAccountConfig,
) -> Result<AsyncSmtpTransport<Tokio1Executor>, MailError> {
    let tls = match account.tls_mode {
        MailTlsMode::StartTls => {
            let params = TlsParameters::new_rustls(account.smtp_host.clone()).map_err(|error| {
                MailError::Unavailable {
                    reason: format!("mail tls setup failed: {error}"),
                }
            })?;
            Tls::Required(params)
        }
        MailTlsMode::Implicit => {
            let params = TlsParameters::new_rustls(account.smtp_host.clone()).map_err(|error| {
                MailError::Unavailable {
                    reason: format!("mail tls setup failed: {error}"),
                }
            })?;
            Tls::Wrapper(params)
        }
        MailTlsMode::None => Tls::None,
    };
    let pool = PoolConfig::new()
        .max_size(account.pool_max_connections)
        .min_idle(account.pool_min_idle_connections)
        .idle_timeout(account.pool_idle_timeout);
    let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&account.smtp_host)
        .port(account.smtp_port)
        .tls(tls)
        .timeout(Some(account.connect_timeout))
        .pool_config(pool);
    match &account.auth {
        MailAuth::None => {}
        MailAuth::Password { username, password } => {
            builder = builder.credentials(Credentials::new(
                username.clone(),
                password.expose_secret().to_owned(),
            ));
        }
        MailAuth::OAuth2 {
            username,
            access_token,
        } => {
            builder = builder
                .credentials(Credentials::new(
                    username.clone(),
                    access_token.expose_secret().to_owned(),
                ))
                .authentication(vec![Mechanism::Xoauth2]);
        }
    }
    if let Some(helo) = &account.helo_domain {
        builder = builder.hello_name(ClientId::Domain(helo.clone()));
    }
    Ok(builder.build())
}
