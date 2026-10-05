use super::{ConfigError, ConfigRepository};

/// 一个 typed section 的启动前检查登记。`config_section!` 在声明处提交，`check_sections` 一次跑完全部登记，
/// 让配置错误在 bind 端口与连接外部服务之前一次性报出来，而不是等到读取它的 plugin 启动时逐个暴露。
pub struct SectionCheck {
    pub namespace: &'static str,
    pub type_name: &'static str,
    /// 集群内所有进程必须取相同值的键（相对 namespace 的路径）。
    pub cluster_consistent: &'static [&'static str],
    pub defaults: fn() -> serde_json::Value,
    pub check: fn(&ConfigRepository) -> Result<(), ConfigError>,
}

inventory::collect!(SectionCheck);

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

/// 为 `ConfigSection` 类型登记启动前检查。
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
/// config_section!(Billing, cluster_consistent = ["currency"]);
/// assert!(kxed_core::section_checks().iter().any(|check| check.namespace == "billing"));
/// ```
#[macro_export]
macro_rules! config_section {
    ($section:ty) => {
        $crate::config_section!($section, cluster_consistent = []);
    };
    ($section:ty, cluster_consistent = [$($key:literal),* $(,)?]) => {
        $crate::__inventory::submit! {
            $crate::SectionCheck {
                namespace: <$section as $crate::ConfigSection>::NAMESPACE,
                type_name: ::core::stringify!($section),
                cluster_consistent: &[$($key),*],
                defaults: <$section as $crate::ConfigSection>::defaults,
                check: |repository| repository.section::<$section>().map(|_| ()),
            }
        }
    };
}
