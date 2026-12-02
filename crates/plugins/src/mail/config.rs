use crate::mail::address::{validate_display_name, validate_email_address, validate_header_text};
use crate::mail::auth::{MailAuth, MailAuthMechanism};
use crate::mail::MailPlugin;
use kxed_core::{ConfigSection, ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::Duration;

/// 默认单封邮件收件人总数上限（`to + cc + bcc`）。
pub const DEFAULT_MAX_RECIPIENTS: usize = 50;
/// 允许配置的最高单封收件人总数上限。
pub const MAX_RECIPIENTS_LIMIT: usize = 1_000;
/// 默认单封邮件附件总大小上限（20 MiB）。
pub const DEFAULT_MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
/// 允许配置的最高附件总大小上限（100 MiB）。
pub const MAX_ATTACHMENT_BYTES_LIMIT: usize = 100 * 1024 * 1024;

const MIN_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_CONNECT_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_SEND_TIMEOUT: Duration = Duration::from_secs(600);
const MIN_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(3_600);
const MAX_POOL_CONNECTIONS: u32 = 256;

/// SMTP 传输层加密模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailTlsMode {
    /// 明文建连后强制升级 STARTTLS（默认，常见端口 587），拒绝降级攻击。
    #[default]
    #[serde(rename = "starttls")]
    StartTls,
    /// 建连即走 TLS 包装（SMTPS，常见端口 465）。
    Implicit,
    /// 不加密明文传输；仅允许回环地址，非回环须显式开启 `mail.allow_insecure_plaintext`。
    None,
}

/// `[mail]` 强类型配置段，声明 SMTP 主机、凭据、默认发件人、TLS 护栏、连接池与体积上限。
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(namespace = "mail", owners = [MailPlugin], check = check_config)]
pub struct MailConfig {
    /// SMTP 服务器主机名或 IP 地址。
    #[config(default = "127.0.0.1")]
    pub smtp_host: String,
    /// SMTP 服务器端口，默认 587（STARTTLS）。
    #[config(default = 587)]
    pub smtp_port: u16,
    /// SMTP 认证用户名；设置时须与 `mail.password` 或 `mail.oauth2_access_token` 配套。
    #[config(default = None)]
    pub username: Option<String>,
    /// SMTP 认证密码，由 `SecretString` 保护，日志与配置检查绝不回显明文。
    #[serde(default)]
    pub password: Option<SecretString>,
    /// SMTP 认证机制：`password`（默认）或 `xoauth2`。
    #[config(default = MailAuthMechanism::Password)]
    pub auth_mechanism: MailAuthMechanism,
    /// SMTP XOAUTH2 访问令牌，由 `SecretString` 保护；`auth_mechanism = "xoauth2"` 时必填。
    #[serde(default)]
    pub oauth2_access_token: Option<SecretString>,
    /// 默认发件人邮箱地址；未配置时每封 `MailMessage` 必须显式指定发件人。
    #[config(default = None)]
    pub from_address: Option<String>,
    /// 默认发件人展示名，仅在同时配置 `mail.from_address` 时有效。
    #[config(default = None)]
    pub from_name: Option<String>,
    /// SMTP TLS 加密模式：`starttls`、`implicit` 或 `none`。
    #[config(default = MailTlsMode::StartTls)]
    pub tls_mode: MailTlsMode,
    /// 显式放行向非回环地址使用明文 `tls_mode = "none"`；缺省关闭（fail-closed）。
    #[config(default = false)]
    pub allow_insecure_plaintext: bool,
    /// 建立 TCP/TLS 连接与启动探测的超时上限。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(5))]
    pub connect_timeout: Duration,
    /// 单封邮件发送总超时上限（不小于 `connect_timeout`）。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(30))]
    pub send_timeout: Duration,
    /// 单封邮件允许的最大收件人总数（`to + cc + bcc`），默认 50。
    #[config(default = DEFAULT_MAX_RECIPIENTS)]
    pub max_recipients: usize,
    /// 单封邮件允许的附件总字节上限，默认 20 MiB；设为 0 表示禁止附件。
    #[config(default = DEFAULT_MAX_ATTACHMENT_BYTES)]
    pub max_attachment_bytes: usize,
    /// SMTP 连接池最大并发连接数。
    #[config(default = 10)]
    pub pool_max_connections: u32,
    /// SMTP 连接池保持的最小空闲连接数。
    #[config(default = 0)]
    pub pool_min_idle_connections: u32,
    /// SMTP 空闲连接在池中回收前的最长闲置时间。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(60))]
    pub pool_idle_timeout: Duration,
    /// 是否在插件 `ready` 阶段向 SMTP 服务端发起 NOOP 连通性校验。
    #[config(default = false)]
    pub verify_on_startup: bool,
    /// 自定义 EHLO/HELO 域名；缺省使用本机主机名。
    #[config(default = None)]
    pub helo_domain: Option<String>,
}

impl Default for MailConfig {
    fn default() -> Self {
        Self {
            smtp_host: "127.0.0.1".to_owned(),
            smtp_port: 587,
            username: None,
            password: None,
            auth_mechanism: MailAuthMechanism::Password,
            oauth2_access_token: None,
            from_address: None,
            from_name: None,
            tls_mode: MailTlsMode::StartTls,
            allow_insecure_plaintext: false,
            connect_timeout: Duration::from_secs(5),
            send_timeout: Duration::from_secs(30),
            max_recipients: DEFAULT_MAX_RECIPIENTS,
            max_attachment_bytes: DEFAULT_MAX_ATTACHMENT_BYTES,
            pool_max_connections: 10,
            pool_min_idle_connections: 0,
            pool_idle_timeout: Duration::from_secs(60),
            verify_on_startup: false,
            helo_domain: None,
        }
    }
}

impl MailConfig {
    /// 将配置中的认证字段转换为共享 [`MailAuth`] 凭据。
    pub fn mail_auth(&self) -> MailAuth {
        match self.auth_mechanism {
            MailAuthMechanism::Password => match (&self.username, &self.password) {
                (Some(username), Some(password)) => {
                    MailAuth::password(username.clone(), password.clone())
                }
                _ => MailAuth::None,
            },
            MailAuthMechanism::Xoauth2 => match (&self.username, &self.oauth2_access_token) {
                (Some(username), Some(token)) => MailAuth::oauth2(username.clone(), token.clone()),
                _ => MailAuth::None,
            },
        }
    }

    pub(crate) fn default_from(
        &self,
    ) -> Result<Option<crate::mail::MailAddress>, crate::mail::MailError> {
        match (&self.from_address, &self.from_name) {
            (Some(address), Some(name)) => {
                Ok(Some(crate::mail::MailAddress::named(name, address)?))
            }
            (Some(address), None) => Ok(Some(crate::mail::MailAddress::new(address)?)),
            (None, Some(_)) => Err(crate::mail::MailError::invalid_request(
                "mail.from_name requires mail.from_address",
            )),
            (None, None) => Ok(None),
        }
    }
}

fn check_config(config: &MailConfig) -> Result<(), String> {
    check_host_and_port(&config.smtp_host, config.smtp_port)?;
    check_tls_guard_for(
        &config.smtp_host,
        config.tls_mode,
        config.allow_insecure_plaintext,
    )?;
    check_credentials(config)?;
    check_sender(config)?;
    check_limits_and_pool(
        config.connect_timeout,
        config.send_timeout,
        config.max_recipients,
        config.max_attachment_bytes,
        config.pool_max_connections,
        config.pool_min_idle_connections,
        config.pool_idle_timeout,
    )?;
    if let Some(helo) = &config.helo_domain {
        validate_helo_domain(helo)?;
    }
    Ok(())
}

pub(crate) fn check_host_and_port(host: &str, port: u16) -> Result<(), String> {
    if host.is_empty()
        || host.len() > 255
        || host.trim() != host
        || host.bytes().any(|byte| byte <= 0x20 || byte == 0x7f)
    {
        return Err(
            "smtp_host must be 1..=255 visible ASCII characters without whitespace or control characters"
                .to_owned(),
        );
    }
    if port == 0 {
        return Err("smtp_port must be between 1 and 65535".to_owned());
    }
    Ok(())
}

pub(crate) fn validate_helo_domain(domain: &str) -> Result<(), String> {
    validate_header_text("helo_domain", domain).map_err(|error| error.to_string())?;
    if domain.is_empty()
        || domain.len() > 255
        || domain.trim() != domain
        || domain.chars().any(char::is_whitespace)
    {
        return Err("helo_domain must be 1..=255 non-whitespace characters".to_owned());
    }
    Ok(())
}

pub(crate) fn check_tls_guard_for(
    host: &str,
    tls_mode: MailTlsMode,
    allow_insecure_plaintext: bool,
) -> Result<(), String> {
    if tls_mode == MailTlsMode::None && !is_loopback_host(host) && !allow_insecure_plaintext {
        return Err(
            "tls_mode = \"none\" is only allowed for loopback hosts; use \"starttls\" or \"implicit\", or explicitly set mail.allow_insecure_plaintext = true"
                .to_owned(),
        );
    }
    Ok(())
}

fn check_credentials(config: &MailConfig) -> Result<(), String> {
    let has_user = config.username.as_deref().is_some_and(|v| !v.is_empty());
    let has_pass = config
        .password
        .as_ref()
        .is_some_and(|s| !s.expose_secret().is_empty());
    let has_oauth = config
        .oauth2_access_token
        .as_ref()
        .is_some_and(|s| !s.expose_secret().is_empty());
    match config.auth_mechanism {
        MailAuthMechanism::Password if has_oauth => {
            return Err("oauth2_access_token requires auth_mechanism = \"xoauth2\"".to_owned());
        }
        MailAuthMechanism::Password if has_user != has_pass => {
            return Err("username and password must both be set or both be omitted".to_owned());
        }
        MailAuthMechanism::Xoauth2 if has_pass => {
            return Err(
                "password cannot be used together with auth_mechanism = \"xoauth2\"".to_owned(),
            );
        }
        MailAuthMechanism::Xoauth2 if !has_user || !has_oauth => {
            return Err(
                "username and oauth2_access_token must both be set when auth_mechanism = \"xoauth2\""
                    .to_owned(),
            );
        }
        _ => {}
    }
    config.mail_auth().validate().map_err(|e| e.to_string())
}

fn check_sender(config: &MailConfig) -> Result<(), String> {
    if let Some(address) = &config.from_address {
        validate_email_address(address)
            .map_err(|error| format!("from_address is invalid: {error}"))?;
    }
    if let Some(name) = &config.from_name {
        if config.from_address.is_none() {
            return Err("from_name requires from_address to be configured".to_owned());
        }
        validate_display_name(name).map_err(|error| format!("from_name is invalid: {error}"))?;
    }
    Ok(())
}

pub(crate) fn check_limits_and_pool(
    connect_timeout: Duration,
    send_timeout: Duration,
    max_recipients: usize,
    max_attachment_bytes: usize,
    pool_max_connections: u32,
    pool_min_idle_connections: u32,
    pool_idle_timeout: Duration,
) -> Result<(), String> {
    if !(MIN_TIMEOUT..=MAX_CONNECT_TIMEOUT).contains(&connect_timeout) {
        return Err("connect_timeout must be between 100ms and 5m".to_owned());
    }
    if !(MIN_TIMEOUT..=MAX_SEND_TIMEOUT).contains(&send_timeout) {
        return Err("send_timeout must be between 100ms and 10m".to_owned());
    }
    if send_timeout < connect_timeout {
        return Err("send_timeout must not be shorter than connect_timeout".to_owned());
    }
    if !(1..=MAX_RECIPIENTS_LIMIT).contains(&max_recipients) {
        return Err(format!(
            "max_recipients must be between 1 and {MAX_RECIPIENTS_LIMIT}"
        ));
    }
    if max_attachment_bytes > MAX_ATTACHMENT_BYTES_LIMIT {
        return Err(format!(
            "max_attachment_bytes must not exceed {MAX_ATTACHMENT_BYTES_LIMIT}"
        ));
    }
    if !(1..=MAX_POOL_CONNECTIONS).contains(&pool_max_connections) {
        return Err(format!(
            "pool_max_connections must be between 1 and {MAX_POOL_CONNECTIONS}"
        ));
    }
    if pool_min_idle_connections > pool_max_connections {
        return Err("pool_min_idle_connections must not exceed pool_max_connections".to_owned());
    }
    if !(MIN_POOL_IDLE_TIMEOUT..=MAX_POOL_IDLE_TIMEOUT).contains(&pool_idle_timeout) {
        return Err("pool_idle_timeout must be between 1s and 1h".to_owned());
    }
    Ok(())
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    let stripped = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    if stripped.eq_ignore_ascii_case("localhost") || stripped.eq_ignore_ascii_case("localhost.") {
        return true;
    }
    stripped
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.to_canonical().is_loopback())
}
