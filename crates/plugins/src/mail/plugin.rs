use crate::mail::events::{MailEvent, MailEventBus};
#[cfg(feature = "mail-imap")]
use crate::mail::imap::{ImapClient, ImapConfig, ImapFake};
#[cfg(feature = "mail-pop3")]
use crate::mail::pop3::{Pop3Client, Pop3Config, Pop3Fake};
use crate::mail::trace::MailTraceContributor;
use crate::mail::{MailAddress, MailConfig, MailFake, Mailer};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use std::sync::Arc;
use tokio::sync::broadcast;

/// 依赖邮件收发能力的 plugin 或通道用 `require_capability::<MailCapability>()` 排在本 plugin 之后。
pub struct MailCapability;

impl PluginCapability for MailCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("MailPlugin::new()", "mail"),
    );
}

/// 按 `mail.smtp.*`（以及按 feature 启用的 `mail.imap.*`、`mail.pop3.*`）统一初始化邮件客户端并发布到 `AppState`；
/// `ready` 可选探测连通性，`shutdown` 优雅关池/断连。
/// 测试中可用 [`MailPlugin::fake`]、[`MailPlugin::with_imap_fake`] 与 [`MailPlugin::with_pop3_fake`] 注入内存替身，零真实网络验证。
#[derive(Default)]
pub struct MailPlugin {
    fake: Option<MailFake>,
    verify_on_startup: Option<bool>,
    default_from: Option<String>,
    mailer: Option<Mailer>,
    event_bus: MailEventBus,
    #[cfg(feature = "mail-imap")]
    imap_fake: Option<ImapFake>,
    #[cfg(feature = "mail-imap")]
    imap_verify_on_startup: Option<bool>,
    #[cfg(feature = "mail-imap")]
    imap_client: Option<ImapClient>,
    #[cfg(feature = "mail-pop3")]
    pop3_fake: Option<Pop3Fake>,
    #[cfg(feature = "mail-pop3")]
    pop3_verify_on_startup: Option<bool>,
    #[cfg(feature = "mail-pop3")]
    pop3_client: Option<Pop3Client>,
}

impl MailPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册拦截全部出站邮件的测试替身，无需连接真实 SMTP 服务器。
    pub fn fake(fake: MailFake) -> Self {
        Self {
            fake: Some(fake),
            ..Self::default()
        }
    }

    /// 返回共享的邮件脱敏事件广播总线句柄。
    pub fn event_bus(&self) -> MailEventBus {
        self.event_bus.clone()
    }

    /// 在插件装配阶段预先订阅进程内邮件发送成功/失败脱敏事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<MailEvent> {
        self.event_bus.subscribe()
    }

    /// 覆盖 `mail.smtp.verify_on_startup`，控制是否在 `ready` 阶段向 SMTP 服务端发起 NOOP 连通性校验。
    #[must_use]
    pub fn with_verify_on_startup(mut self, verify: bool) -> Self {
        self.verify_on_startup = Some(verify);
        self
    }

    /// 在代码中指定默认发件人地址（支持 `user@example.com` 或 `Name <user@example.com>`），覆盖未配置的 `mail.smtp.from_address`。
    #[must_use]
    pub fn with_default_from(mut self, address: impl Into<String>) -> Self {
        self.default_from = Some(address.into());
        self
    }

    /// 注册零网络 IMAP 内存测试替身，无需连接真实 IMAP 服务器。
    #[cfg(feature = "mail-imap")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mail-imap")))]
    #[must_use]
    pub fn with_imap_fake(mut self, fake: ImapFake) -> Self {
        self.imap_fake = Some(fake);
        self
    }

    /// 覆盖 `mail.imap.verify_on_startup`，控制是否在 `ready` 阶段向 IMAP 服务端发起 `NOOP` 检查。
    #[cfg(feature = "mail-imap")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mail-imap")))]
    #[must_use]
    pub fn with_imap_verify_on_startup(mut self, verify: bool) -> Self {
        self.imap_verify_on_startup = Some(verify);
        self
    }

    /// 注册零网络 POP3 内存测试替身，无需连接真实 POP3 服务器。
    #[cfg(feature = "mail-pop3")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mail-pop3")))]
    #[must_use]
    pub fn with_pop3_fake(mut self, fake: Pop3Fake) -> Self {
        self.pop3_fake = Some(fake);
        self
    }

    /// 覆盖 `mail.pop3.verify_on_startup`，控制是否在 `ready` 阶段向 POP3 服务端发起 `NOOP` 连通性校验。
    #[cfg(feature = "mail-pop3")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mail-pop3")))]
    #[must_use]
    pub fn with_pop3_verify_on_startup(mut self, verify: bool) -> Self {
        self.pop3_verify_on_startup = Some(verify);
        self
    }

    fn parsed_default_from(&self) -> PluginResult<Option<MailAddress>> {
        self.default_from
            .as_deref()
            .map(|raw| {
                MailAddress::parse(raw).map_err(|error| {
                    PluginError::config(format!("mail default_from is invalid: {error}"))
                })
            })
            .transpose()
    }
}

impl Plugin for MailPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<MailCapability>();
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        declaration.after::<kxed_runtime::event::EventPlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(MailTraceContributor))
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        self.parsed_default_from()?;
        Ok(())
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<MailConfig>()?;
        #[cfg(feature = "mail-imap")]
        probe.config::<ImapConfig>()?;
        #[cfg(feature = "mail-pop3")]
        probe.config::<Pop3Config>()?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<MailConfig>()?;
        let override_from = self.parsed_default_from()?;
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        if let Some(events) = ctx.app_state().get::<kxed_runtime::event::EventService>() {
            self.event_bus.bind_event_service(events);
        }
        ctx.provide(self.event_bus.clone())?;
        let fake = self.fake.clone().or_else(|| {
            ctx.app_state()
                .get::<MailFake>()
                .map(|state| (*state).clone())
        });
        let mailer = match fake {
            Some(fake) => {
                Mailer::from_fake_with_events(fake, &config, override_from, self.event_bus.clone())?
            }
            None => Mailer::new_with_events(&config, override_from, self.event_bus.clone())?,
        };
        ctx.provide(mailer.clone())?;
        self.mailer = Some(mailer);

        #[cfg(feature = "mail-imap")]
        {
            let imap_config = ctx.config::<ImapConfig>()?;
            let imap_fake = self.imap_fake.clone().or_else(|| {
                ctx.app_state()
                    .get::<ImapFake>()
                    .map(|state| (*state).clone())
            });
            let client = match imap_fake {
                Some(fake) => ImapClient::from_fake(fake, &imap_config).map_err(|err| {
                    PluginError::config(format!("mail.imap config invalid: {err}"))
                })?,
                None => ImapClient::from_config(&imap_config).map_err(|err| {
                    PluginError::config(format!("mail.imap config invalid: {err}"))
                })?,
            };
            ctx.provide(client.clone())?;
            self.imap_client = Some(client);
        }

        #[cfg(feature = "mail-pop3")]
        {
            let pop3_config = ctx.config::<Pop3Config>()?;
            let pop3_fake = self.pop3_fake.clone().or_else(|| {
                ctx.app_state()
                    .get::<Pop3Fake>()
                    .map(|state| (*state).clone())
            });
            let client = match pop3_fake {
                Some(fake) => Pop3Client::from_fake(fake, &pop3_config)?,
                None => Pop3Client::new(&pop3_config)?,
            };
            ctx.provide(client.clone())?;
            self.pop3_client = Some(client);
        }

        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }

        let config = ctx.config::<MailConfig>()?;
        let verify = self.verify_on_startup.unwrap_or(config.verify_on_startup);
        if verify {
            if let Some(mailer) = &self.mailer {
                if !mailer.is_fake() {
                    mailer.check_connection().await.map_err(|error| {
                        PluginError::message(format!("mail.smtp readiness check failed: {error}"))
                    })?;
                }
            }
        }

        #[cfg(feature = "mail-imap")]
        {
            let imap_config = ctx.config::<ImapConfig>()?;
            let imap_verify = self
                .imap_verify_on_startup
                .unwrap_or(imap_config.verify_on_startup);
            if imap_verify {
                if let Some(client) = &self.imap_client {
                    if !client.is_fake() {
                        client.noop().await.map_err(|err| {
                            PluginError::message(format!("mail.imap readiness check failed: {err}"))
                        })?;
                    }
                }
            }
        }

        #[cfg(feature = "mail-pop3")]
        {
            let pop3_config = ctx.config::<Pop3Config>()?;
            let pop3_verify = self
                .pop3_verify_on_startup
                .unwrap_or(pop3_config.verify_on_startup);
            if pop3_verify {
                if let Some(client) = &self.pop3_client {
                    if !client.is_fake() {
                        client.noop().await.map_err(|error| {
                            PluginError::message(format!(
                                "mail.pop3 readiness check failed: {error}"
                            ))
                        })?;
                    }
                }
            }
        }

        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(mailer) = self.mailer.take() {
            mailer.shutdown().await;
        }
        #[cfg(feature = "mail-imap")]
        {
            self.imap_client = None;
        }
        #[cfg(feature = "mail-pop3")]
        if let Some(client) = self.pop3_client.take() {
            let _ = client.quit().await;
        }
        Ok(())
    }
}
