use crate::mail::imap::ImapPlugin;
use crate::mail::tls::check_transport_guard;
use crate::mail::{MailAuth, MailTlsMode, DEFAULT_MAX_INBOUND_MESSAGE_BYTES};
use kxed_core::{ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use std::time::Duration;

/// 默认 IMAP 单批增量拉取邮件数量上限。
pub const DEFAULT_IMAP_MAX_FETCH_BATCH: usize = 50;
/// 允许配置的最高 IMAP 单批拉取上限。
pub const MAX_IMAP_FETCH_BATCH_LIMIT: usize = 500;
/// 允许配置的最高单封邮件体积上限（100 MiB）。
pub const MAX_IMAP_MESSAGE_BYTES_LIMIT: usize = 100 * 1024 * 1024;
/// 默认 IMAP `IDLE` 单轮超时（29 分钟，遵守 RFC 2177 建议）。
pub const DEFAULT_IMAP_IDLE_TIMEOUT: Duration = Duration::from_secs(29 * 60);

const MIN_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_CONNECT_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_OPERATION_TIMEOUT: Duration = Duration::from_secs(600);
const MIN_IDLE_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_IDLE_TIMEOUT: Duration = Duration::from_secs(29 * 60);

/// `[mail_imap]` 强类型配置段，声明 IMAP4rev1 主机、凭据、TLS 护栏、超时与拉取上限。
#[non_exhaustive]
#[derive(Clone, Debug, Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(namespace = "mail_imap", owners = [ImapPlugin], check = check_config)]
pub struct ImapConfig {
    /// IMAP 服务器主机名或 IP 地址。
    #[config(default = "127.0.0.1")]
    pub host: String,
    /// IMAP 服务器端口，默认 993（IMAPS 隐式 TLS）。
    #[config(default = 993)]
    pub port: u16,
    /// IMAP 认证用户名；配置密码或 OAuth2 令牌时必须非空。
    #[config(default = None)]
    pub username: Option<String>,
    /// IMAP 密码（`LOGIN`），由 `SecretString` 保护，日志与配置检查绝不回显明文。
    #[serde(default)]
    pub password: Option<SecretString>,
    /// IMAP OAuth2 Bearer 令牌（`AUTHENTICATE XOAUTH2`），与 `password` 互斥。
    #[serde(default)]
    pub oauth2_token: Option<SecretString>,
    /// TLS 加密模式：默认 `implicit`（993），也支持 `starttls`（143）或回环 `none`。
    #[config(default = MailTlsMode::Implicit)]
    pub tls_mode: MailTlsMode,
    /// 显式放行向非回环地址使用明文 `tls_mode = "none"`；缺省关闭（fail-closed）。
    #[config(default = false)]
    pub allow_insecure_plaintext: bool,
    /// 建立 TCP/TLS 连接与启动探测的超时上限。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(5))]
    pub connect_timeout: Duration,
    /// 单次 IMAP 命令执行总超时上限（不小于 `connect_timeout`）。
    #[serde(with = "kxed_duration")]
    #[config(default = Duration::from_secs(30))]
    pub operation_timeout: Duration,
    /// 单轮 `IDLE` 等待超时上限，默认 29 分钟（RFC 2177）。
    #[serde(with = "kxed_duration")]
    #[config(default = DEFAULT_IMAP_IDLE_TIMEOUT)]
    pub idle_timeout: Duration,
    /// 单封邮件拉取与解析允许的最大原始字节数，默认 25 MiB。
    #[config(default = DEFAULT_MAX_INBOUND_MESSAGE_BYTES)]
    pub max_message_bytes: usize,
    /// `fetch_since_uid` 单次拉取的最大邮件封数，默认 50。
    #[config(default = DEFAULT_IMAP_MAX_FETCH_BATCH)]
    pub max_fetch_batch: usize,
    /// 是否在插件 `ready` 阶段向 IMAP 服务端发起 `NOOP` 连通性检查。
    #[config(default = false)]
    pub verify_on_startup: bool,
}

impl Default for ImapConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: 993,
            username: None,
            password: None,
            oauth2_token: None,
            tls_mode: MailTlsMode::Implicit,
            allow_insecure_plaintext: false,
            connect_timeout: Duration::from_secs(5),
            operation_timeout: Duration::from_secs(30),
            idle_timeout: DEFAULT_IMAP_IDLE_TIMEOUT,
            max_message_bytes: DEFAULT_MAX_INBOUND_MESSAGE_BYTES,
            max_fetch_batch: DEFAULT_IMAP_MAX_FETCH_BATCH,
            verify_on_startup: false,
        }
    }
}

impl ImapConfig {
    /// 按配置字段构造共享 [`MailAuth`] 认证凭据。
    pub fn mail_auth(&self) -> MailAuth {
        let Some(username) = self.username.as_deref().filter(|v| !v.is_empty()) else {
            return MailAuth::None;
        };
        if let Some(token) = self
            .oauth2_token
            .as_ref()
            .filter(|s| !s.expose_secret().is_empty())
        {
            return MailAuth::oauth2(username, token.clone());
        }
        if let Some(password) = self
            .password
            .as_ref()
            .filter(|s| !s.expose_secret().is_empty())
        {
            return MailAuth::password(username, password.clone());
        }
        MailAuth::None
    }
}

pub(crate) fn check_config(config: &ImapConfig) -> Result<(), String> {
    check_transport_guard(
        &config.host,
        config.port,
        config.tls_mode,
        config.allow_insecure_plaintext,
    )
    .map_err(|error| error.to_string())?;
    check_credentials(config)?;
    check_timeouts_and_limits(
        config.connect_timeout,
        config.operation_timeout,
        config.idle_timeout,
        config.max_message_bytes,
        config.max_fetch_batch,
    )?;
    Ok(())
}

fn check_credentials(config: &ImapConfig) -> Result<(), String> {
    let has_user = config
        .username
        .as_deref()
        .is_some_and(|value| !value.is_empty());
    let has_pass = config
        .password
        .as_ref()
        .is_some_and(|secret| !secret.expose_secret().is_empty());
    let has_oauth = config
        .oauth2_token
        .as_ref()
        .is_some_and(|secret| !secret.expose_secret().is_empty());
    if has_pass && has_oauth {
        return Err("mail_imap.password and mail_imap.oauth2_token cannot both be set".to_owned());
    }
    if (has_pass || has_oauth) && !has_user {
        return Err(
            "mail_imap.username is required when password or oauth2_token is set".to_owned(),
        );
    }
    if has_user && !has_pass && !has_oauth {
        return Err(
            "mail_imap.username requires either mail_imap.password or mail_imap.oauth2_token"
                .to_owned(),
        );
    }
    config
        .mail_auth()
        .validate()
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) fn check_timeouts_and_limits(
    connect_timeout: Duration,
    operation_timeout: Duration,
    idle_timeout: Duration,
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
    if !(MIN_IDLE_TIMEOUT..=MAX_IDLE_TIMEOUT).contains(&idle_timeout) {
        return Err("idle_timeout must be between 1s and 29m".to_owned());
    }
    if !(1..=MAX_IMAP_MESSAGE_BYTES_LIMIT).contains(&max_message_bytes) {
        return Err(format!(
            "max_message_bytes must be between 1 and {MAX_IMAP_MESSAGE_BYTES_LIMIT}"
        ));
    }
    if !(1..=MAX_IMAP_FETCH_BATCH_LIMIT).contains(&max_fetch_batch) {
        return Err(format!(
            "max_fetch_batch must be between 1 and {MAX_IMAP_FETCH_BATCH_LIMIT}"
        ));
    }
    Ok(())
}
