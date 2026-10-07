use super::{ConfigError, ConfigRepository};
use crate::plugin::PluginId;

/// 一个 typed section 的启动前检查登记。`config_section!` 在声明处提交，`check_sections` 一次跑完全部登记，
/// 让配置错误在 bind 端口与连接外部服务之前一次性报出来，而不是等到读取它的 plugin 启动时逐个暴露。
pub struct SectionCheck {
    pub namespace: &'static str,
    pub type_name: &'static str,
    /// 集群内所有进程必须取相同值的键（相对 namespace 的路径）。
    pub cluster_consistent: &'static [&'static str],
    /// 读取这个 section 的 plugin；为空表示框架或应用自己读取，与注册了哪些 plugin 无关。
    pub owners: &'static [fn() -> PluginId],
    pub defaults: fn() -> serde_json::Value,
    pub check: fn(&ConfigRepository) -> Result<(), ConfigError>,
}

inventory::collect!(SectionCheck);

impl SectionCheck {
    /// 本 App 是否认领这个 section：没有 owner，或至少一个 owner 已注册。
    pub fn claimed_by(&self, registered: &[PluginId]) -> bool {
        self.owners.is_empty()
            || self
                .owners
                .iter()
                .any(|owner| registered.contains(&owner()))
    }
}

/// 全部登记的 section，按 namespace 排序，同一 namespace 只保留首个登记。
pub fn section_checks() -> Vec<&'static SectionCheck> {
    let mut checks: Vec<&'static SectionCheck> =
        inventory::iter::<SectionCheck>.into_iter().collect();
    checks.sort_by_key(|check| (check.namespace, check.type_name));
    checks.dedup_by_key(|check| check.namespace);
    checks
}

/// 逐个读取有配置值的已登记 section，返回所有失败（不在第一个失败处停下）。没有任何配置值的
/// section 只有默认值，它属于未使用的 plugin 时缺省必填项不算错误，由 plugin 启动时自己判定。
pub fn check_sections(repository: &ConfigRepository) -> Vec<ConfigError> {
    section_checks()
        .into_iter()
        .filter(|check| repository.contains(check.namespace).unwrap_or(true))
        .filter_map(|check| (check.check)(repository).err())
        .collect()
}

/// 同 [`check_sections`]，但只读并认领本 App 的 section：owner 都没注册的 section 不读，留在未认领里。
pub fn check_registered_sections(
    repository: &ConfigRepository,
    registered: &[PluginId],
) -> Vec<ConfigError> {
    section_checks()
        .into_iter()
        .filter(|check| check.claimed_by(registered))
        .filter(|check| repository.contains(check.namespace).unwrap_or(true))
        .filter_map(|check| (check.check)(repository).err())
        .collect()
}

/// 为 `ConfigSection` 类型登记启动前检查；`plugins = [..]` 列出读取它的 plugin，
/// 这些 plugin 都没注册时 section 不算认领。
/// ```
/// use kxed_core::{config_section, ConfigSection};
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct Billing {
///     currency: String,
/// }
///
/// impl ConfigSection for Billing {
///     const NAMESPACE: &'static str = "billing";
///
///     fn defaults() -> serde_json::Value {
///         serde_json::json!({ "currency": "USD" })
///     }
/// }
///
/// struct BillingPlugin;
/// impl kxed_core::plugin::Plugin for BillingPlugin {}
///
/// config_section!(Billing, plugins = [BillingPlugin], cluster_consistent = ["currency"]);
/// assert!(kxed_core::section_checks().iter().any(|check| check.namespace == "billing"));
/// ```
#[macro_export]
macro_rules! config_section {
    ($section:ty $(, plugins = [$($plugin:ty),+ $(,)?])? $(, cluster_consistent = [$($key:literal),* $(,)?])? $(,)?) => {
        $crate::__inventory::submit! {
            $crate::SectionCheck {
                namespace: <$section as $crate::ConfigSection>::NAMESPACE,
                type_name: ::core::stringify!($section),
                cluster_consistent: &[$($($key),*)?],
                owners: &[$($($crate::plugin::PluginId::of::<$plugin>),+)?],
                defaults: <$section as $crate::ConfigSection>::defaults,
                check: |repository| repository.section::<$section>().map(|_| ()),
            }
        }
    };
}
