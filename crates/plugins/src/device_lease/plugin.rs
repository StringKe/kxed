use crate::cache::{Cache, CacheCapability};
use crate::device_lease::DeviceLease;
use kxed_core::plugin::{Plugin, PluginCapability, PluginDeclaration, PluginResult, PluginRun};

/// 声明多端唯一操作权租约已就绪的能力标记。
#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceLeaseCapability;

impl PluginCapability for DeviceLeaseCapability {}

/// 注册 [`DeviceLease`] 服务的插件；租约存储在 [`CachePlugin`](crate::cache::CachePlugin) 选定的后端中，Redis 后端下全集群共享。
#[derive(Default)]
pub struct DeviceLeasePlugin {
    _private: (),
}

impl DeviceLeasePlugin {
    /// 创建 [`DeviceLeasePlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for DeviceLeasePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require_capability::<CacheCapability>()
            .provide_capability::<DeviceLeaseCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let cache = ctx.require_state::<Cache>()?;
        let _lease = ctx.provide(DeviceLease::new(cache, ctx.app_state()))?;
        Ok(())
    }
}
