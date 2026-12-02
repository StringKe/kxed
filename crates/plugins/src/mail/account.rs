use crate::mail::config::{
    check_host_and_port, check_limits_and_pool, check_tls_guard_for, validate_helo_domain,
    DEFAULT_MAX_ATTACHMENT_BYTES, DEFAULT_MAX_RECIPIENTS,
};
use crate::mail::{MailAddress, MailAuth, MailConfig, MailError, MailTlsMode};
use std::time::Duration;

/// 运行时动态创建独立 SMTP [`crate::mail::Mailer`] 的单账号配置，支持多账号与 `Password`/`XOAUTH2` 认证。
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct MailAccountConfig {
    /// SMTP 服务器主机名或 IP 地址。
    pub smtp_host: String,
    /// SMTP 服务器端口（常见 587 STARTTLS / 465 Implicit）。
    pub smtp_port: u16,
    /// SMTP 认证凭据（无认证、密码或 XOAUTH2）。
    pub auth: MailAuth,
    /// 默认发件人地址；未设置时每封 `MailMessage` 须显式指定发件人。
    pub from: Option<MailAddress>,
    /// SMTP TLS 加密模式，默认 `StartTls`。
    pub tls_mode: MailTlsMode,
    /// 显式放行向非回环地址使用明文 `tls_mode = None`；缺省关闭（fail-closed）。
    pub allow_insecure_plaintext: bool,
    /// 建立 TCP/TLS 连接与探测的超时上限。
    pub connect_timeout: Duration,
    /// 单封邮件发送总超时上限（不小于 `connect_timeout`）。
    pub send_timeout: Duration,
    /// 单封邮件允许的最大收件人总数。
    pub max_recipients: usize,
    /// 单封邮件允许的附件总字节上限。
    pub max_attachment_bytes: usize,
    /// SMTP 连接池最大并发连接数。
    pub pool_max_connections: u32,
    /// SMTP 连接池保持的最小空闲连接数。
    pub pool_min_idle_connections: u32,
    /// SMTP 空闲连接回收前的最长闲置时间。
    pub pool_idle_timeout: Duration,
    /// 自定义 EHLO/HELO 域名；缺省使用本机主机名。
    pub helo_domain: Option<String>,
}

impl MailAccountConfig {
    /// 构造带安全默认值的动态 SMTP 账号配置。
    pub fn new(smtp_host: impl Into<String>, smtp_port: u16) -> Self {
        Self {
            smtp_host: smtp_host.into(),
            smtp_port,
            auth: MailAuth::None,
            from: None,
            tls_mode: MailTlsMode::StartTls,
            allow_insecure_plaintext: false,
            connect_timeout: Duration::from_secs(5),
            send_timeout: Duration::from_secs(30),
            max_recipients: DEFAULT_MAX_RECIPIENTS,
            max_attachment_bytes: DEFAULT_MAX_ATTACHMENT_BYTES,
            pool_max_connections: 10,
            pool_min_idle_connections: 0,
            pool_idle_timeout: Duration::from_secs(60),
            helo_domain: None,
        }
    }

    #[must_use]
    pub fn with_auth(mut self, auth: MailAuth) -> Self {
        self.auth = auth;
        self
    }

    #[must_use]
    pub fn with_from(mut self, from: MailAddress) -> Self {
        self.from = Some(from);
        self
    }

    #[must_use]
    pub fn with_tls_mode(mut self, tls_mode: MailTlsMode) -> Self {
        self.tls_mode = tls_mode;
        self
    }

    #[must_use]
    pub fn with_allow_insecure_plaintext(mut self, allow: bool) -> Self {
        self.allow_insecure_plaintext = allow;
        self
    }

    #[must_use]
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    #[must_use]
    pub fn with_send_timeout(mut self, timeout: Duration) -> Self {
        self.send_timeout = timeout;
        self
    }

    #[must_use]
    pub fn with_max_recipients(mut self, max_recipients: usize) -> Self {
        self.max_recipients = max_recipients;
        self
    }

    #[must_use]
    pub fn with_max_attachment_bytes(mut self, max_attachment_bytes: usize) -> Self {
        self.max_attachment_bytes = max_attachment_bytes;
        self
    }

    #[must_use]
    pub fn with_pool(
        mut self,
        max_connections: u32,
        min_idle: u32,
        idle_timeout: Duration,
    ) -> Self {
        self.pool_max_connections = max_connections;
        self.pool_min_idle_connections = min_idle;
        self.pool_idle_timeout = idle_timeout;
        self
    }

    #[must_use]
    pub fn with_helo_domain(mut self, domain: impl Into<String>) -> Self {
        self.helo_domain = Some(domain.into());
        self
    }

    /// 校验主机、端口、TLS 护栏、认证凭据、超时、连接池与 HELO 域名。
    pub fn validate(&self) -> Result<(), MailError> {
        check_host_and_port(&self.smtp_host, self.smtp_port).map_err(MailError::invalid_request)?;
        check_tls_guard_for(
            &self.smtp_host,
            self.tls_mode,
            self.allow_insecure_plaintext,
        )
        .map_err(MailError::invalid_request)?;
        self.auth.validate()?;
        check_limits_and_pool(
            self.connect_timeout,
            self.send_timeout,
            self.max_recipients,
            self.max_attachment_bytes,
            self.pool_max_connections,
            self.pool_min_idle_connections,
            self.pool_idle_timeout,
        )
        .map_err(MailError::invalid_request)?;
        if let Some(helo) = &self.helo_domain {
            validate_helo_domain(helo).map_err(MailError::invalid_request)?;
        }
        Ok(())
    }

    pub(crate) fn from_mail_config(
        config: &MailConfig,
        override_from: Option<MailAddress>,
    ) -> Result<Self, MailError> {
        let from = match override_from {
            Some(address) => Some(address),
            None => config.default_from()?,
        };
        let account = Self {
            smtp_host: config.smtp_host.clone(),
            smtp_port: config.smtp_port,
            auth: config.mail_auth(),
            from,
            tls_mode: config.tls_mode,
            allow_insecure_plaintext: config.allow_insecure_plaintext,
            connect_timeout: config.connect_timeout,
            send_timeout: config.send_timeout,
            max_recipients: config.max_recipients,
            max_attachment_bytes: config.max_attachment_bytes,
            pool_max_connections: config.pool_max_connections,
            pool_min_idle_connections: config.pool_min_idle_connections,
            pool_idle_timeout: config.pool_idle_timeout,
            helo_domain: config.helo_domain.clone(),
        };
        account.validate()?;
        Ok(account)
    }
}

impl TryFrom<&MailConfig> for MailAccountConfig {
    type Error = MailError;

    fn try_from(config: &MailConfig) -> Result<Self, Self::Error> {
        Self::from_mail_config(config, None)
    }
}
