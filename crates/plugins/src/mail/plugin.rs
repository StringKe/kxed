use crate::mail::{MailAddress, MailConfig, MailFake, Mailer};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};

/// 依赖邮件发送能力的 plugin 或通道用 `require_capability::<MailCapability>()` 排在本 plugin 之后。
pub struct MailCapability;

impl PluginCapability for MailCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("MailPlugin::new()", "mail"),
    );
}

/// 按 `mail.*` 建 SMTP 连接池并将 [`Mailer`] 发布到 `AppState`；`ready` 可选探测连通性，`shutdown` 优雅关池。
/// 测试中可用 [`MailPlugin::fake`] 注入 [`MailFake`]，零真实网络拦截全部出站邮件。
#[derive(Default)]
pub struct MailPlugin {
    fake: Option<MailFake>,
    verify_on_startup: Option<bool>,
    default_from: Option<String>,
    mailer: Option<Mailer>,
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

    /// 覆盖 `mail.verify_on_startup`，控制是否在 `ready` 阶段向 SMTP 服务端发起 NOOP 连通性校验。
    #[must_use]
    pub fn with_verify_on_startup(mut self, verify: bool) -> Self {
        self.verify_on_startup = Some(verify);
        self
    }

    /// 在代码中指定默认发件人地址（支持 `user@example.com` 或 `Name <user@example.com>`），覆盖未配置的 `mail.from_address`。
    #[must_use]
    pub fn with_default_from(mut self, address: impl Into<String>) -> Self {
        self.default_from = Some(address.into());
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
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        self.parsed_default_from()?;
        Ok(())
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<MailConfig>()?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<MailConfig>()?;
        let override_from = self.parsed_default_from()?;
        let fake = self.fake.clone().or_else(|| {
            ctx.app_state()
                .get::<MailFake>()
                .map(|state| (*state).clone())
        });
        let mailer = match fake {
            Some(fake) => Mailer::from_fake(fake, &config, override_from)?,
            None => Mailer::new_with_override(&config, override_from)?,
        };
        ctx.provide(mailer.clone())?;
        self.mailer = Some(mailer);
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<MailConfig>()?;
        let verify = self.verify_on_startup.unwrap_or(config.verify_on_startup);
        if !verify || CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        if let Some(mailer) = &self.mailer {
            if !mailer.is_fake() {
                mailer.check_connection().await.map_err(|error| {
                    PluginError::message(format!("mail readiness check failed: {error}"))
                })?;
            }
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(mailer) = self.mailer.take() {
            mailer.shutdown().await;
        }
        Ok(())
    }
}
