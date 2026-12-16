use crate::http_client::{HttpClient, HttpClientConfig};
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginResult, PluginRun, ProcessLocalProbe,
};

/// 在 start 或 drain 里发出站请求的 plugin 用 `require_capability::<HttpClientCapability>()` 排在本 plugin 之后。
pub struct HttpClientCapability;

impl PluginCapability for HttpClientCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("HttpClientPlugin::new()", "http-client"),
    );
}

/// start 时按 `http_client.*` 建连接池并把 [`HttpClient`] 放进 AppState。没有外部端点可探，start 成功即就绪；连接池随 AppState 在 shutdown 时释放，两轮 drain 期间仍可发请求。
#[derive(Default)]
pub struct HttpClientPlugin {
    _private: (),
}

impl HttpClientPlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for HttpClientPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<HttpClientCapability>();
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<HttpClientConfig>()?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.register_trace_contributor(std::sync::Arc::new(
            crate::http_client::trace::HttpClientTraceContributor,
        ))?;
        let client = HttpClient::new(&*ctx.config::<HttpClientConfig>()?)?;
        #[cfg(feature = "testing")]
        let client = match ctx.app_state().get::<crate::http_client::HttpFake>() {
            Some(fake) => client.with_fake((*fake).clone()),
            None => client,
        };
        ctx.provide(client)?;
        Ok(())
    }
}
