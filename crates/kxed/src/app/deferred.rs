use super::builder::DeclaredPlugin;
use super::App;
use crate::plugin::{Plugin, PluginId, PluginRegistry, PluginResult, ProcessLocalProbe};
use kxed_core::ConfigRepository;
use std::future::Future;
use std::pin::Pin;

type DeferredFuture = Pin<Box<dyn Future<Output = crate::Result<PluginRegistry>> + Send>>;
type DeferredBuild = Box<dyn FnOnce(ConfigRepository) -> DeferredFuture + Send>;
type TypeCheck = (
    PluginId,
    fn(&ProcessLocalProbe) -> PluginResult,
    fn() -> Vec<PluginId>,
);

pub(crate) struct DeferredPlugins {
    ids: Vec<PluginId>,
    build: DeferredBuild,
}

/// [`App::plugins_with`] 返回的一组 plugin：`(P,)` 到 8 个元素的元组。类型在编译期已知，预检不必构造实例就能认领它们的 section。
pub trait PluginSet: Send + 'static {
    #[doc(hidden)]
    fn declare_types(declared: &mut Vec<TypeCheck>);
    #[doc(hidden)]
    fn register_into(self, registry: &mut PluginRegistry);
}

macro_rules! plugin_set {
    ($($ty:ident $var:ident),+) => {
        impl<$($ty: Plugin),+> PluginSet for ($($ty,)+) {
            fn declare_types(declared: &mut Vec<TypeCheck>) {
                $(declared.push((
                    PluginId::of::<$ty>(),
                    <$ty as Plugin>::check_type_config,
                    <$ty as Plugin>::embedded_plugins,
                ));)+
            }

            fn register_into(self, registry: &mut PluginRegistry) {
                let ($($var,)+) = self;
                $(registry.register($var);)+
            }
        }
    };
}

plugin_set!(A a);
plugin_set!(A a, B b);
plugin_set!(A a, B b, C c);
plugin_set!(A a, B b, C c, D d);
plugin_set!(A a, B b, C c, D d, E e);
plugin_set!(A a, B b, C c, D d, E e, F f);
plugin_set!(A a, B b, C c, D d, E e, F f, G g);
plugin_set!(A a, B b, C c, D d, E e, F f, G g, H h);

impl App {
    /// 注册要连库、迁移后才能构造的一组 plugin。`KXED_CONFIG_CHECK` 预检不执行 `build`，按类型认领 section 并执行
    /// [`Plugin::check_type_config`]；`start` 在配置校验通过后、Fabric 启动前执行它，失败时不启动任何 plugin。
    /// 闭包里的 plugin 预检时没有实例，不连外部服务的 plugin 用 [`App::plugin`] 直接注册，实例级判定才留在预检里。
    pub fn plugins_with<S, F, Fut>(mut self, build: F) -> Self
    where
        S: PluginSet,
        F: FnOnce(ConfigRepository) -> Fut + Send + 'static,
        Fut: Future<Output = crate::Result<S>> + Send + 'static,
    {
        let mut types = Vec::new();
        S::declare_types(&mut types);
        let ids = types.iter().map(|(id, _, _)| *id).collect();
        for (id, check, embedded) in types {
            self.declare(DeclaredPlugin {
                id,
                check,
                embedded,
            });
        }
        let build: DeferredBuild = Box::new(move |config| {
            Box::pin(async move {
                let mut registry = PluginRegistry::new();
                build(config).await?.register_into(&mut registry);
                Ok(registry)
            })
        });
        self.deferred.push(DeferredPlugins { ids, build });
        self
    }

    /// 按注册顺序串行构造，前一组的连接失败时后面的不再执行。
    pub(super) async fn build_deferred(&mut self, config: &ConfigRepository) -> crate::Result<()> {
        for deferred in std::mem::take(&mut self.deferred) {
            let registry = (deferred.build)(config.clone()).await?;
            self.plugins.extend(registry);
        }
        Ok(())
    }

    /// 延迟构造的类型与直接注册或另一组延迟构造重名时，start 合并 registry 必然报重复，预检按类型提前报出。
    pub(super) fn deferred_duplicates(&self) -> Vec<String> {
        let mut seen = self.plugins.ids();
        let mut errors = Vec::new();
        for id in self.deferred.iter().flat_map(|deferred| &deferred.ids) {
            if seen.contains(id) {
                errors.push(format!("duplicate plugin {}", id.name()));
            } else {
                seen.push(*id);
            }
        }
        errors
    }
}
