use crate::mail::imap::{ImapClient, ImapConfig, ImapFake};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::{AppCtx, AppErr};

/// 依赖 IMAP 收信能力的 plugin 可用 `require_capability::<ImapCapability>()` 排在本 plugin 之后。
pub struct ImapCapability;

impl PluginCapability for ImapCapability {}

/// 从任何带 `AppCtx` 的上下文取绑定当前作用域期限的 [`ImapClient`]；未注册 `ImapPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxImap {
    fn imap(&self) -> Result<ImapClient, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxImap for C {
    #[track_caller]
    fn imap(&self) -> Result<ImapClient, AppErr> {
        let ctx = self.as_ref();
        Ok(ctx.require_state::<ImapClient>()?.scoped(ctx))
    }
}

/// 按 `mail_imap.*` 注册 [`ImapClient`] 到 `AppState`；`ready` 可选发起 `NOOP` 连通性检查。
/// 测试中可用 [`ImapPlugin::fake`] 注入 [`ImapFake`]，零真实网络验证全部 IMAP 收信流程。
#[derive(Default)]
pub struct ImapPlugin {
    fake: Option<ImapFake>,
    verify_on_startup: Option<bool>,
    client: Option<ImapClient>,
}

impl ImapPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册零网络内存测试替身，无需连接真实 IMAP 服务器。
    pub fn fake(fake: ImapFake) -> Self {
        Self {
            fake: Some(fake),
            ..Self::default()
        }
    }

    /// 覆盖 `mail_imap.verify_on_startup`，控制是否在 `ready` 阶段向 IMAP 服务端发起 `NOOP` 检查。
    #[must_use]
    pub fn with_verify_on_startup(mut self, verify: bool) -> Self {
        self.verify_on_startup = Some(verify);
        self
    }
}

impl Plugin for ImapPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<ImapCapability>();
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<ImapConfig>()?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<ImapConfig>()?;
        let fake = self.fake.clone().or_else(|| {
            ctx.app_state()
                .get::<ImapFake>()
                .map(|state| (*state).clone())
        });
        let client = match fake {
            Some(fake) => ImapClient::from_fake(fake, &config)
                .map_err(|err| PluginError::config(format!("imap plugin config invalid: {err}")))?,
            None => ImapClient::from_config(&config)
                .map_err(|err| PluginError::config(format!("imap plugin config invalid: {err}")))?,
        };
        ctx.provide(client.clone())?;
        self.client = Some(client);
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<ImapConfig>()?;
        let verify = self.verify_on_startup.unwrap_or(config.verify_on_startup);
        if !verify || CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        if let Some(client) = &self.client {
            if !client.is_fake() {
                client.noop().await.map_err(|err| {
                    PluginError::message(format!("imap readiness check failed: {err}"))
                })?;
            }
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.client = None;
        Ok(())
    }
}
