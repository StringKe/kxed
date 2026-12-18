use crate::mail::imap::config::{
    check_config, check_timeouts_and_limits, ImapConfig, DEFAULT_IMAP_IDLE_TIMEOUT,
    DEFAULT_IMAP_MAX_FETCH_BATCH,
};
use crate::mail::tls::check_transport_guard;
use crate::mail::{
    InboundMailLimits, MailAuth, MailError, MailTlsMode, DEFAULT_MAX_INBOUND_MESSAGE_BYTES,
};
use rustls::ClientConfig;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// 运行时动态创建独立 IMAP [`crate::mail::imap::ImapClient`] 的单账号配置，支持多账号与自定义 TLS 配置。
#[non_exhaustive]
#[derive(Clone)]
pub struct ImapAccountConfig {
    pub host: String,
    pub port: u16,
    pub auth: MailAuth,
    pub tls_mode: MailTlsMode,
    pub allow_insecure_plaintext: bool,
    pub connect_timeout: Duration,
    pub operation_timeout: Duration,
    pub idle_timeout: Duration,
    pub max_message_bytes: usize,
    pub max_fetch_batch: usize,
    pub tls_config: Option<Arc<ClientConfig>>,
}

impl fmt::Debug for ImapAccountConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ImapAccountConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("auth", &self.auth)
            .field("tls_mode", &self.tls_mode)
            .field("allow_insecure_plaintext", &self.allow_insecure_plaintext)
            .field("connect_timeout", &self.connect_timeout)
            .field("operation_timeout", &self.operation_timeout)
            .field("idle_timeout", &self.idle_timeout)
            .field("max_message_bytes", &self.max_message_bytes)
            .field("max_fetch_batch", &self.max_fetch_batch)
            .field("custom_tls_config", &self.tls_config.is_some())
            .finish()
    }
}

impl ImapAccountConfig {
    /// 构造带安全默认值的动态 IMAP 账号配置（默认隐式 TLS）。
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            auth: MailAuth::None,
            tls_mode: MailTlsMode::Implicit,
            allow_insecure_plaintext: false,
            connect_timeout: Duration::from_secs(5),
            operation_timeout: Duration::from_secs(30),
            idle_timeout: DEFAULT_IMAP_IDLE_TIMEOUT,
            max_message_bytes: DEFAULT_MAX_INBOUND_MESSAGE_BYTES,
            max_fetch_batch: DEFAULT_IMAP_MAX_FETCH_BATCH,
            tls_config: None,
        }
    }

    value_builders! {
        #[must_use]
        with_auth(auth: MailAuth) => auth = auth;
        #[must_use]
        with_tls_mode(tls_mode: MailTlsMode) => tls_mode = tls_mode;
        #[must_use]
        with_allow_insecure_plaintext(allow: bool) => allow_insecure_plaintext = allow;
        #[must_use]
        with_connect_timeout(timeout: Duration) => connect_timeout = timeout;
        #[must_use]
        with_operation_timeout(timeout: Duration) => operation_timeout = timeout;
        #[must_use]
        with_idle_timeout(timeout: Duration) => idle_timeout = timeout;
        #[must_use]
        with_max_message_bytes(bytes: usize) => max_message_bytes = bytes;
        #[must_use]
        with_max_fetch_batch(batch: usize) => max_fetch_batch = batch;
        /// 注入自定义 `rustls::ClientConfig`（如私有 CA 证书或测试根证书）。
        #[must_use]
        with_tls_config(tls_config: Arc<ClientConfig>) => tls_config = Some(tls_config);
    }

    /// 校验主机、端口、TLS 护栏、凭据、超时与拉取上限。
    pub fn validate(&self) -> Result<(), MailError> {
        check_transport_guard(
            &self.host,
            self.port,
            self.tls_mode,
            self.allow_insecure_plaintext,
        )?;
        self.auth.validate()?;
        check_timeouts_and_limits(
            self.connect_timeout,
            self.operation_timeout,
            self.idle_timeout,
            self.max_message_bytes,
            self.max_fetch_batch,
        )
        .map_err(MailError::invalid_request)?;
        Ok(())
    }

    pub(crate) fn inbound_limits(&self) -> InboundMailLimits {
        InboundMailLimits::default().with_max_message_bytes(self.max_message_bytes)
    }
}

impl TryFrom<&ImapConfig> for ImapAccountConfig {
    type Error = MailError;

    fn try_from(config: &ImapConfig) -> Result<Self, Self::Error> {
        check_config(config).map_err(MailError::invalid_request)?;
        let account = Self {
            host: config.host.clone(),
            port: config.port,
            auth: config.mail_auth(),
            tls_mode: config.tls_mode,
            allow_insecure_plaintext: config.allow_insecure_plaintext,
            connect_timeout: config.connect_timeout,
            operation_timeout: config.operation_timeout,
            idle_timeout: config.idle_timeout,
            max_message_bytes: config.max_message_bytes,
            max_fetch_batch: config.max_fetch_batch,
            tls_config: None,
        };
        account.validate()?;
        Ok(account)
    }
}
