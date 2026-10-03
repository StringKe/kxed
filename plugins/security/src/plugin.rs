use crate::layer::build_transform;
use crate::rate::ClientKey;
use crate::{SecurityConfig, SecurityMetrics};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginStart,
};

pub struct SecurityCapability;

impl PluginCapability for SecurityCapability {}

#[derive(Clone, Copy, Debug, Default)]
pub struct SecurityPlugin;

impl SecurityPlugin {
    pub const fn new() -> Self {
        Self
    }
}

impl Plugin for SecurityPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<SecurityCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<SecurityConfig>()?;
            // 同进程的其它 plugin 要拿「实际生效的加固策略」做交叉校验（例如
            // Livecell 判断 CSP 与 body limit 会不会封死页面），只读配置仓库
            // 分不清「运维显式关闭」与「本 binary 根本没装 SecurityPlugin」。
            ctx.provide(config.as_ref().clone())?;
            let metrics = SecurityMetrics::default();
            ctx.provide(metrics.clone())?;
            let key = ClientKey::new(&config.trusted_proxy);
            let transform = build_transform(config.as_ref(), key, metrics)?;
            ctx.http_transform(HttpStage::Security, transform)
        })
    }
}
