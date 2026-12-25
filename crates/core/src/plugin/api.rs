use super::context::{PluginBuild, PluginRun, PluginStop};
use super::error::PluginError;
use super::{
    CleanupBarrier, PluginCapability, PluginCapabilityId, PluginRegistry, ProcessLocalProbe,
};
use crate::command::RouteInfo;
use crate::{ConfigRepository, ProcessLocalUse};
use std::any::{Any, TypeId, type_name};
use std::fmt::{Debug, Formatter};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub type PluginResult<T = ()> = std::result::Result<T, PluginError>;
/// 类型擦除后的 hook future，plugin 图按 `Box<dyn ErasedPlugin>` 存放各 plugin。
pub(crate) type HookFuture<'a> = Pin<Box<dyn Future<Output = PluginResult> + Send + 'a>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PluginId {
    type_id: TypeId,
    name: &'static str,
}

impl PluginId {
    pub fn of<P: 'static>() -> Self {
        Self {
            type_id: TypeId::of::<P>(),
            name: type_name::<P>(),
        }
    }

    pub fn name(self) -> &'static str {
        self.name
    }
}

impl Debug for PluginId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.debug_tuple("PluginId").field(&self.name).finish()
    }
}

/// 注册期一次性声明：依赖、顺序、能力与 cleanup completion barrier。
#[derive(Default)]
pub struct PluginDeclaration {
    required: Vec<PluginId>,
    ordered_after: Vec<PluginId>,
    required_capabilities: Vec<PluginCapabilityId>,
    ordered_after_capabilities: Vec<PluginCapabilityId>,
    provided_capabilities: Vec<PluginCapabilityId>,
    cleanup: CleanupBarrier,
    published: Vec<Arc<dyn Any + Send + Sync>>,
}

pub(crate) struct DeclarationParts {
    pub(crate) required: Vec<PluginId>,
    pub(crate) ordered_after: Vec<PluginId>,
    pub(crate) required_capabilities: Vec<PluginCapabilityId>,
    pub(crate) ordered_after_capabilities: Vec<PluginCapabilityId>,
    pub(crate) provided_capabilities: Vec<PluginCapabilityId>,
    pub(crate) cleanup: CleanupBarrier,
    pub(crate) published: Vec<Arc<dyn Any + Send + Sync>>,
}

impl PluginDeclaration {
    pub fn require<P: Plugin>(&mut self) -> &mut Self {
        let dependency = PluginId::of::<P>();
        if !self.required.contains(&dependency) {
            self.required.push(dependency);
        }
        self
    }

    pub fn after<P: Plugin>(&mut self) -> &mut Self {
        self.after_id(PluginId::of::<P>())
    }

    pub fn require_capability<C: PluginCapability>(&mut self) -> &mut Self {
        let capability = PluginCapabilityId::of::<C>();
        if !self.required_capabilities.contains(&capability) {
            self.required_capabilities.push(capability);
        }
        self
    }

    /// 弱序能力依赖：存在提供 `C` 的插件时排在其后启动；没有提供方时不报错。
    pub fn after_capability<C: PluginCapability>(&mut self) -> &mut Self {
        let capability = PluginCapabilityId::of::<C>();
        if !self.ordered_after_capabilities.contains(&capability) {
            self.ordered_after_capabilities.push(capability);
        }
        self
    }

    pub fn provide_capability<C: PluginCapability>(&mut self) -> &mut Self {
        let capability = PluginCapabilityId::of::<C>();
        if !self.provided_capabilities.contains(&capability) {
            self.provided_capabilities.push(capability);
        }
        self
    }

    /// 自带绝对 deadline 的 cleanup hook 声明为 completion barrier：manager 跳过外层超时截断，保证 owned task 的 abort 与 join 完整跑完。
    pub fn completion_barrier(&mut self, barrier: CleanupBarrier) -> &mut Self {
        self.cleanup = barrier;
        self
    }

    /// 发布一个只凭构造参数就确定的值，其他 plugin 的 `check_config` 经 [`ProcessLocalProbe::published`] 读到；
    /// 预检没有 `build`，要让另一个 plugin 在预检里核对本 plugin 的声明（例如 Fly 发布登录页、由 AuthPlugin 核对）只能走这里。
    pub fn publish<T: Any + Send + Sync>(&mut self, value: T) -> &mut Self {
        self.published.push(Arc::new(value));
        self
    }

    #[doc(hidden)]
    pub fn after_id(&mut self, dependency: PluginId) -> &mut Self {
        if !self.ordered_after.contains(&dependency) {
            self.ordered_after.push(dependency);
        }
        self
    }

    pub(crate) fn into_parts(self) -> DeclarationParts {
        DeclarationParts {
            required: self.required,
            ordered_after: self.ordered_after,
            required_capabilities: self.required_capabilities,
            ordered_after_capabilities: self.ordered_after_capabilities,
            provided_capabilities: self.provided_capabilities,
            cleanup: self.cleanup,
            published: self.published,
        }
    }
}

/// 一组展开为标准顶层插件注册的插件组合。
/// 经 [`PluginBundle`] 注册的成员全部进入顶层依赖图、配置预检、生命周期与 [`ProcessLocalProbe`]，替代黑盒 `embedded_plugins()`。
pub trait PluginBundle {
    fn register(self, registry: &mut PluginRegistry) -> PluginResult;
}

/// 7 个 lifecycle hook、3 种上下文：注册期 `declare`，同步 `build`，`start`/`ready` 共用 [`PluginRun`]，`begin_drain`/`drain`/`shutdown` 共用 [`PluginStop`]；另有三个只读配置的判定方法、离线 `routes` 与类型级 `embedded_plugins` 两个声明。future 必须是 `Send`。
pub trait Plugin: Send + 'static {
    fn declare(&self, _declaration: &mut PluginDeclaration) {}

    /// 内部承担其他 plugin 职责的组合 plugin 列出它们：这些 plugin 读取的配置 section 随这个类型一起算作有读者。
    /// 按类型声明，`config check` 预检没有实例也与 start 同一口径；不参与依赖图判定，也不进入 [`ProcessLocalProbe::is_registered`]，只让重复 capability 的报错给出改法。
    /// 组合 plugin 要在自己的全部 hook 里转发内嵌 plugin（含 `check_type_config`、`check_config` 与 `process_local_surfaces`），否则它们的配置判定与 N>1 的 fail-closed 被跳过。
    fn embedded_plugins() -> Vec<PluginId> {
        Vec::new()
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        Ok(())
    }

    /// 按配置与构造参数会选用的进程内实现面，只读配置、不连外部服务；build/start 与 `config check` 预检都把它交给 [`ProcessTopology::check_process_local`](crate::ProcessTopology::check_process_local)。
    fn process_local_surfaces(
        &self,
        _probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Ok(Vec::new())
    }

    /// 只凭配置与构造参数就能判定的错误，只读配置、不连外部服务。`config check` 预检对每个注册实例调用它，启动时框架在各 plugin 的 `build` 之前再调用一次：实现方不必自己调用，失败在两边都是配置错误（退出码 78）。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)
    }

    /// 对这个类型的任何实例都成立、只读配置的判定。`App::declare_plugin::<P>()` 只按类型声明、没有实例时，预检执行它；
    /// 覆写 [`Plugin::check_config`] 的实现方在开头调用 `Self::check_type_config`，注册实例才覆盖同一判定。
    fn check_type_config(_probe: &ProcessLocalProbe) -> PluginResult {
        Ok(())
    }

    /// 在 `start` 里经 `http_transform` 或 `WsRoutes` 加入的路由，供离线的 `routes` 命令列出；只读配置与构造参数。
    /// `plugins_with` 构造的实例在离线命令里不存在，这个方法不会被调用：`routes` 把它们的类型名写进表后的 note 与 `--json` 的 `unlisted_plugins`。
    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(Vec::new())
    }

    /// 启动回滚时直接丢弃未完成的 future，已持有的资源由 `Drop` 或随后的 cleanup hook 释放。
    fn start(&mut self, _ctx: PluginRun) -> impl Future<Output = PluginResult> + Send {
        async { Ok(()) }
    }

    fn ready(&mut self, _ctx: PluginRun) -> impl Future<Output = PluginResult> + Send {
        async { Ok(()) }
    }

    /// drain 第一轮：全部 plugin 按逆拓扑顺序先跑完 `begin_drain`，才开始第一个 `drain`。transport 在这里停止接纳，连接保持可写到它自己的 `drain`；需要给对端发最后一帧的 plugin 在这里发。
    fn begin_drain(&mut self, _ctx: PluginStop) -> impl Future<Output = PluginResult> + Send {
        async { Ok(()) }
    }

    /// 超时时先取消 `ctx.stop_token()`，宽限后丢弃 future；被丢弃的阶段经 `shutdown` 的 `ctx.abandoned()` 报告。
    /// 同一 hook 可能在回滚与停机里各跑一次，必须幂等。
    fn drain(&mut self, _ctx: PluginStop) -> impl Future<Output = PluginResult> + Send {
        async { Ok(()) }
    }

    fn shutdown(&mut self, _ctx: PluginStop) -> impl Future<Output = PluginResult> + Send {
        async { Ok(()) }
    }
}
