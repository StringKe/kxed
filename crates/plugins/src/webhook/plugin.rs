use kxed_core::plugin::{
    CapabilityHint, Plugin, PluginCapability, PluginDeclaration, PluginResult, PluginRun,
};

/// 声明签名 Webhook Outbox 插件已注册的能力标记。
pub struct WebhookCapability;

impl PluginCapability for WebhookCapability {
    const HINT: Option<CapabilityHint> = Some(CapabilityHint::new("WebhookPlugin::new()", "webhook"));
}

/// 出站签名 Webhook Outbox 官方插件：注册 `kxed_webhook_outbox` 迁移（启用 `webhook-sql` 时）并声明 Webhook 投递能力。
#[derive(Default)]
pub struct WebhookPlugin {
    _private: (),
}

impl WebhookPlugin {
    /// 创建默认 Webhook 插件实例。
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for WebhookPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<WebhookCapability>();
        #[cfg(feature = "http-client")]
        declaration.after::<crate::http_client::HttpClientPlugin>();
        #[cfg(feature = "webhook-sql")]
        {
            declaration.after::<crate::seaorm::SeaOrmPlugin>();
            #[cfg(feature = "seaorm-migration")]
            declaration.publish(crate::seaorm::PluginMigrations::new(
                "webhook",
                crate::seaorm::PRIORITY_PLUGIN,
                crate::webhook::webhook_outbox_migrations,
            ));
        }
    }

    async fn start(&mut self, _ctx: PluginRun) -> PluginResult {
        Ok(())
    }
}
