use crate::mail::pop3::{Pop3Client, Pop3Config, Pop3Fake};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::{AppCtx, AppErr};

/// 依赖 POP3 邮件接收能力的 plugin 或服务用 `require_capability::<Pop3Capability>()` 排在本 plugin 之后。
pub struct Pop3Capability;

impl PluginCapability for Pop3Capability {}

/// 从任何带 `AppCtx` 的上下文取绑定当前作用域的 [`Pop3Client`]；未注册 `Pop3Plugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxPop3 {
    fn pop3(&self) -> Result<Pop3Client, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxPop3 for C {
    #[track_caller]
    fn pop3(&self) -> Result<Pop3Client, AppErr> {
        let ctx = self.as_ref();
        Ok(ctx.require_state::<Pop3Client>()?.scoped(ctx))
    }
}

/// 按 `mail_pop3.*` 配置构造 [`Pop3Client`] 并发布到 `AppState`；`ready` 可选执行 `NOOP` 探测，`shutdown` 发送 `QUIT` 优雅断连。
/// 测试中可用 [`Pop3Plugin::fake`] 注入 [`Pop3Fake`]，零真实网络验证收信逻辑。
#[derive(Default)]
pub struct Pop3Plugin {
    fake: Option<Pop3Fake>,
    verify_on_startup: Option<bool>,
    client: Option<Pop3Client>,
}

impl Pop3Plugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册零网络内存测试替身 [`Pop3Fake`]，无需连接真实 POP3 服务器。
    pub fn fake(fake: Pop3Fake) -> Self {
        Self {
            fake: Some(fake),
            ..Self::default()
        }
    }

    /// 覆盖 `mail_pop3.verify_on_startup`，控制是否在 `ready` 阶段向 POP3 服务端发起 `NOOP` 连通性校验。
    #[must_use]
    pub fn with_verify_on_startup(mut self, verify: bool) -> Self {
        self.verify_on_startup = Some(verify);
        self
    }
}

impl Plugin for Pop3Plugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<Pop3Capability>();
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<Pop3Config>()?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<Pop3Config>()?;
        let fake = self.fake.clone().or_else(|| {
            ctx.app_state()
                .get::<Pop3Fake>()
                .map(|state| (*state).clone())
        });
        let client = match fake {
            Some(fake) => Pop3Client::from_fake(fake, &config)?,
            None => Pop3Client::new(&config)?,
        };
        ctx.provide(client.clone())?;
        self.client = Some(client);
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<Pop3Config>()?;
        let verify = self.verify_on_startup.unwrap_or(config.verify_on_startup);
        if !verify || CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        if let Some(client) = &self.client {
            if !client.is_fake() {
                client.noop().await.map_err(|error| {
                    PluginError::message(format!("mail_pop3 readiness check failed: {error}"))
                })?;
            }
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(client) = self.client.take() {
            let _ = client.quit().await;
        }
        Ok(())
    }
}
