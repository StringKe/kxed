use crate::mail::config::{check_host_and_port, check_tls_guard_for};
use crate::mail::pop3::Pop3Plugin;
use crate::mail::{MailAuth, MailError, MailTlsMode};
use kxed_core::{ConfigSection, ExposeSecret, SecretString};
use rustls::ClientConfig;
use serde::Deserialize;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// 默认单封 POP3 邮件最大字节上限（20 MiB，与底层协议缓冲上限一致）。
pub const DEFAULT_MAX_POP3_MESSAGE_BYTES: usize = 20 * 1024 * 1024;
/// 允许配置的最高单封 POP3 邮件字节上限（20 MiB）。
pub const MAX_POP3_MESSAGE_BYTES_LIMIT: usize = 20 * 1024 * 1024;
/// 默认单次增量拉取批次上限。
pub const DEFAULT_MAX_POP3_FETCH_BATCH: usize = 50;
/// 允许配置的最高单次增量拉取批次上限。
pub const MAX_POP3_FETCH_BATCH_LIMIT: usize = 1_000;

const MIN_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_CONNECT_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_OPERATION_TIMEOUT: Duration = Duration::from_secs(600);

/// `[mail_pop3]` 强类型配置段，声明 POP3 服务器、凭据、TLS 护栏、超时与单封体积上限。
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(namespace = "mail_pop3", owners = [Pop3Plugin], check = check_config)]
pub struct Pop3Config {
    /// POP3 服务器主机名或 IP 地址。
    #[config(default = "127.0.0.1")]
    pub host: String,
    /// POP3 服务器端口，默认 995（POP3S 隐式 TLS）。
    #[config(default = 995)]
    pub port: u16,
    /// POP3 认证用户名；配置时须与 `password` 或 `oauth2_token` 二选一成对出现。
    #[config(default = None)]
    pub username: Option<String>,
    /// POP3 密码认证凭据（`SecretString` 保护，绝不回显明文）。
    #[serde(default)]
    pub password: Option<SecretString>,
    /// POP3 SASL XOAUTH2 访问令牌（`SecretString` 保护，与 `password` 互斥）。
    #[serde(default)]
    pub oauth2_token: Option<SecretString>,
    /// POP3 TLS 加密模式：`implicit`（默认 995）、`starttls`（STLS 110）或 `none`（仅限回环）。
    #[config(default = MailTlsMode::Implicit)]
    pub tls_mode: MailTlsMode,
    /// 显式放行向非回环地址使用明文 `tls_mode = "none"`；缺省关闭（fail-closed）。
    #[config(default = false)]
    pub allow_insecure_plaintext: bool,
    /// 建立 TCP/TLS 连接与启动探测超时上限。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(5))]
    pub connect_timeout: Duration,
    /// 单次 POP3 命令与拉取操作总超时上限（不小于 `connect_timeout`）。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(30))]
    pub operation_timeout: Duration,
    /// 单封邮件允许拉取的最大字节数，超限在 `LIST` 阶段提前拒绝。
    #[config(default = DEFAULT_MAX_POP3_MESSAGE_BYTES)]
    pub max_message_bytes: usize,
    /// `fetch_new_since` 单次最多拉取的新邮件数量。
    #[config(default = DEFAULT_MAX_POP3_FETCH_BATCH)]
    pub max_fetch_batch: usize,
    /// 是否在插件 `ready` 阶段发起连通性探测（认证并执行 `NOOP`）。
    #[config(default = false)]
    pub verify_on_startup: bool,
}

impl Default for Pop3Config {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: 995,
            username: None,
            password: None,
            oauth2_token: None,
            tls_mode: MailTlsMode::Implicit,
            allow_insecure_plaintext: false,
            connect_timeout: Duration::from_secs(5),
            operation_timeout: Duration::from_secs(30),
            max_message_bytes: DEFAULT_MAX_POP3_MESSAGE_BYTES,
            max_fetch_batch: DEFAULT_MAX_POP3_FETCH_BATCH,
            verify_on_startup: false,
        }
    }
}

impl Pop3Config {
    /// 将配置段中的认证字段归一为共享 [`MailAuth`]。
    pub fn mail_auth(&self) -> MailAuth {
        let Some(username) = self.username.clone().filter(|value| !value.is_empty()) else {
            return MailAuth::None;
        };
        if let Some(token) = self
            .oauth2_token
            .clone()
            .filter(|secret| !secret.expose_secret().is_empty())
        {
            return MailAuth::oauth2(username, token);
        }
        if let Some(password) = self
            .password
            .clone()
            .filter(|secret| !secret.expose_secret().is_empty())
        {
            return MailAuth::password(username, password);
        }
        MailAuth::None
    }
}

/// 运行时动态创建独立 POP3 客户端的单账号配置，支持多账号、自定义 TLS 配置与 `Password`/`XOAUTH2`。
#[non_exhaustive]
#[derive(Clone)]
pub struct Pop3AccountConfig {
    pub host: String,
    pub port: u16,
    pub auth: MailAuth,
    pub tls_mode: MailTlsMode,
    pub allow_insecure_plaintext: bool,
    pub connect_timeout: Duration,
    pub operation_timeout: Duration,
    pub max_message_bytes: usize,
    pub max_fetch_batch: usize,
    pub tls_config: Option<Arc<ClientConfig>>,
}

impl Pop3AccountConfig {
    /// 构造带安全默认值的动态 POP3 账号配置（默认隐式 TLS）。
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            auth: MailAuth::None,
            tls_mode: MailTlsMode::Implicit,
            allow_insecure_plaintext: false,
            connect_timeout: Duration::from_secs(5),
            operation_timeout: Duration::from_secs(30),
            max_message_bytes: DEFAULT_MAX_POP3_MESSAGE_BYTES,
            max_fetch_batch: DEFAULT_MAX_POP3_FETCH_BATCH,
            tls_config: None,
        }
    }

    #[must_use]
    pub fn with_auth(mut self, auth: MailAuth) -> Self {
        self.auth = auth;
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
    pub fn with_operation_timeout(mut self, timeout: Duration) -> Self {
        self.operation_timeout = timeout;
        self
    }

    #[must_use]
    pub fn with_max_message_bytes(mut self, max_bytes: usize) -> Self {
        self.max_message_bytes = max_bytes;
        self
    }

    #[must_use]
    pub fn with_max_fetch_batch(mut self, max_batch: usize) -> Self {
        self.max_fetch_batch = max_batch;
        self
    }

    /// 注入自定义 `rustls::ClientConfig`（如私有 CA 根证书或本机测试证书）。
    #[must_use]
    pub fn with_tls_config(mut self, tls_config: Arc<ClientConfig>) -> Self {
        self.tls_config = Some(tls_config);
        self
    }

    /// 校验主机、端口、TLS 护栏、认证凭据、超时与拉取上限。
    pub fn validate(&self) -> Result<(), MailError> {
        check_host_and_port(&self.host, self.port).map_err(MailError::invalid_request)?;
        check_tls_guard_for(&self.host, self.tls_mode, self.allow_insecure_plaintext)
            .map_err(MailError::invalid_request)?;
        self.auth.validate()?;
        check_timeouts_and_limits(
            self.connect_timeout,
            self.operation_timeout,
            self.max_message_bytes,
            self.max_fetch_batch,
        )
        .map_err(MailError::invalid_request)?;
        Ok(())
    }
}

impl fmt::Debug for Pop3AccountConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Pop3AccountConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("auth", &self.auth)
            .field("tls_mode", &self.tls_mode)
            .field("allow_insecure_plaintext", &self.allow_insecure_plaintext)
            .field("connect_timeout", &self.connect_timeout)
            .field("operation_timeout", &self.operation_timeout)
            .field("max_message_bytes", &self.max_message_bytes)
            .field("max_fetch_batch", &self.max_fetch_batch)
            .field("custom_tls_config", &self.tls_config.is_some())
            .finish()
    }
}

impl TryFrom<&Pop3Config> for Pop3AccountConfig {
    type Error = MailError;

    fn try_from(config: &Pop3Config) -> Result<Self, Self::Error> {
        check_config(config).map_err(MailError::invalid_request)?;
        let account = Self {
            host: config.host.clone(),
            port: config.port,
            auth: config.mail_auth(),
            tls_mode: config.tls_mode,
            allow_insecure_plaintext: config.allow_insecure_plaintext,
            connect_timeout: config.connect_timeout,
            operation_timeout: config.operation_timeout,
            max_message_bytes: config.max_message_bytes,
            max_fetch_batch: config.max_fetch_batch,
            tls_config: None,
        };
        account.validate()?;
        Ok(account)
    }
}

fn check_config(config: &Pop3Config) -> Result<(), String> {
    check_host_and_port(&config.host, config.port)?;
    check_tls_guard_for(
        &config.host,
        config.tls_mode,
        config.allow_insecure_plaintext,
    )?;
    check_credentials(config)?;
    check_timeouts_and_limits(
        config.connect_timeout,
        config.operation_timeout,
        config.max_message_bytes,
        config.max_fetch_batch,
    )?;
    Ok(())
}

fn check_credentials(config: &Pop3Config) -> Result<(), String> {
    let has_user = config.username.as_deref().is_some_and(|v| !v.is_empty());
    let has_pass = config
        .password
        .as_ref()
        .is_some_and(|s| !s.expose_secret().is_empty());
    let has_oauth = config
        .oauth2_token
        .as_ref()
        .is_some_and(|s| !s.expose_secret().is_empty());
    if has_pass && has_oauth {
        return Err("password and oauth2_token cannot both be set".to_owned());
    }
    if has_user != (has_pass || has_oauth) {
        return Err(
            "username must be paired with either password or oauth2_token, or all omitted"
                .to_owned(),
        );
    }
    config.mail_auth().validate().map_err(|e| e.to_string())
}

fn check_timeouts_and_limits(
    connect_timeout: Duration,
    operation_timeout: Duration,
    max_message_bytes: usize,
    max_fetch_batch: usize,
) -> Result<(), String> {
    if !(MIN_TIMEOUT..=MAX_CONNECT_TIMEOUT).contains(&connect_timeout) {
        return Err("connect_timeout must be between 100ms and 5m".to_owned());
    }
    if !(MIN_TIMEOUT..=MAX_OPERATION_TIMEOUT).contains(&operation_timeout) {
        return Err("operation_timeout must be between 100ms and 10m".to_owned());
    }
    if operation_timeout < connect_timeout {
        return Err("operation_timeout must not be shorter than connect_timeout".to_owned());
    }
    if !(1..=MAX_POP3_MESSAGE_BYTES_LIMIT).contains(&max_message_bytes) {
        return Err(format!(
            "max_message_bytes must be between 1 and {MAX_POP3_MESSAGE_BYTES_LIMIT}"
        ));
    }
    if !(1..=MAX_POP3_FETCH_BATCH_LIMIT).contains(&max_fetch_batch) {
        return Err(format!(
            "max_fetch_batch must be between 1 and {MAX_POP3_FETCH_BATCH_LIMIT}"
        ));
    }
    Ok(())
}
