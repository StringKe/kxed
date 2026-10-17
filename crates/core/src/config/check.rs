use super::{ConfigError, ConfigRepository};
use crate::plugin::PluginId;

/// 一个 typed section 的启动前检查登记，由 `#[derive(ConfigSection)]` 在声明处提交。编入 binary 即认领它的 namespace；
/// `check_sections` 一次跑完全部登记，让配置错误在 bind 端口与连接外部服务之前一次性报出来。
pub struct SectionCheck {
    pub namespace: &'static str,
    pub type_name: fn() -> &'static str,
    /// 同一 namespace 下区分「同一类型的重复登记」与「另一个类型」。
    pub type_id: fn() -> std::any::TypeId,
    /// 集群内所有进程必须取相同值的键（相对 namespace 的路径）。
    pub cluster_consistent: &'static [&'static str],
    /// 读取这个 section 的 plugin；为空表示框架或应用自己读取，与注册了哪些 plugin 无关。
    pub owners: &'static [fn() -> PluginId],
    /// 不能显示原值的键（相对 namespace 的路径），该键与它下面的全部子键都按 secret 处理。
    pub secret_keys: &'static [&'static str],
    pub defaults: fn() -> serde_json::Value,
    pub check: fn(&ConfigRepository) -> Result<(), ConfigError>,
}

inventory::collect!(SectionCheck);

impl SectionCheck {
    /// 本 App 是否读取这个 section：没有 owner，或至少一个 owner 已注册。
    pub fn is_read_by(&self, registered: &[PluginId]) -> bool {
        self.owners.is_empty()
            || self
                .owners
                .iter()
                .any(|owner| registered.contains(&owner()))
    }

    /// 应用自己的 section 总是检查，缺必填项就在启动前失败；plugin 的 section 没有配置值时
    /// 只有默认值，不在这里报缺省必填项，留给 plugin 启动时判定。
    fn checked(&self, repository: &ConfigRepository) -> bool {
        self.owners.is_empty() || repository.contains(self.namespace).unwrap_or(true)
    }
}

fn sorted_checks() -> Vec<&'static SectionCheck> {
    let mut checks: Vec<&'static SectionCheck> =
        inventory::iter::<SectionCheck>.into_iter().collect();
    checks.sort_by_key(|check| (check.namespace, (check.type_name)()));
    checks
}

/// 全部登记的 section，按 namespace 排序，同一 namespace 只保留首个登记；不同类型的冲突由 `check_sections` 与 `check_registered_sections` 报出。
pub fn section_checks() -> Vec<&'static SectionCheck> {
    let mut checks = sorted_checks();
    checks.dedup_by_key(|check| check.namespace);
    checks
}

/// 两个类型认领同一个 namespace 时每对报一条：谁先读到就占住 namespace，另一方运行时才失败，所以在启动前判定。
fn section_conflicts() -> Vec<ConfigError> {
    conflicts_in(&sorted_checks())
}

pub(super) fn conflicts_in(sorted: &[&'static SectionCheck]) -> Vec<ConfigError> {
    sorted
        .chunk_by(|left, right| left.namespace == right.namespace)
        .flat_map(|group| {
            let first = group[0];
            group[1..]
                .iter()
                .filter(move |other| (other.type_id)() != (first.type_id)())
                .map(move |other| ConfigError::NamespaceConflict {
                    namespace: first.namespace,
                    first: (first.type_name)(),
                    second: (other.type_name)(),
                })
        })
        .collect()
}

/// 读取全部登记的 section，返回所有失败（不在第一个失败处停下）。
pub fn check_sections(repository: &ConfigRepository) -> Vec<ConfigError> {
    let checked = section_checks()
        .into_iter()
        .filter(|check| check.checked(repository))
        .filter_map(|check| (check.check)(repository).err());
    section_conflicts().into_iter().chain(checked).collect()
}

/// 同 [`check_sections`]，但跳过 owner 都没注册的 plugin section。
pub fn check_registered_sections(
    repository: &ConfigRepository,
    registered: &[PluginId],
) -> Vec<ConfigError> {
    let checked = section_checks()
        .into_iter()
        .filter(|check| check.is_read_by(registered) && check.checked(repository))
        .filter_map(|check| (check.check)(repository).err());
    section_conflicts().into_iter().chain(checked).collect()
}

/// 配了值、读取它的 plugin 本 App 都没注册、应用也没读过的 section，每项写成 `<namespace> (<plugin>)`，
/// 多个 owner 用 ` or ` 连接。调用方要在 `App::config_rule`、`uses_config` 与 `provide_with` 的闭包执行之后判定，它们读过的 section 算应用自用；
/// 无法判定某个 namespace 是否配了值时返回 `ConfigError`，不当作没配置放过。
pub fn unregistered_owner_sections(
    repository: &ConfigRepository,
    registered: &[PluginId],
) -> Result<Vec<String>, ConfigError> {
    let mut sections = Vec::new();
    for check in section_checks() {
        if check.is_read_by(registered)
            || !repository.contains(check.namespace)?
            || repository.has_read(check.namespace)
        {
            continue;
        }
        let owners: Vec<&str> = check
            .owners
            .iter()
            .map(|owner| short_type_name(owner().name()))
            .collect();
        sections.push(format!("{} ({})", check.namespace, owners.join(" or ")));
    }
    Ok(sections)
}

fn short_type_name(name: &'static str) -> &'static str {
    let base = name.split('<').next().unwrap_or(name);
    base.rsplit("::").next().unwrap_or(base)
}

/// `#[config(check = f)]` 的返回值约束：签名写错时首行报出要求的签名，不暴露展开内部的调用。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "#[derive(ConfigSection)] `check = ..` requires `fn(&Self) -> Result<(), E>` with `E: Display`, but the check function returns `{Self}`",
    label = "this check function must return `Result<(), E>` where `E` implements `Display`, such as `String` or `AppErr`",
    note = "return `Err(message)` to reject the section; the message is reported under the section namespace"
)]
pub trait ConfigCheckOutcome {
    fn into_check_result(self) -> Result<(), String>;
}

impl<E: std::fmt::Display> ConfigCheckOutcome for Result<(), E> {
    fn into_check_result(self) -> Result<(), String> {
        self.map_err(|error| error.to_string())
    }
}

/// `#[derive(ConfigSection)]` 展开时的登记入口，应用与 plugin 不直接调用；`plugins = [..]` 列出读取它的 plugin，
/// 这些 plugin 都没注册时预检不读它；`secret_keys = [..]` 列出 `config show` 要隐藏原值的键。
/// ```
/// use kxed_core::{config_section, ConfigSection};
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct Billing {
///     currency: String,
///     api_key: kxed_core::SecretString,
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
/// config_section!(Billing, plugins = [BillingPlugin], cluster_consistent = ["currency"], secret_keys = ["api_key"]);
/// let check = kxed_core::section_checks().into_iter().find(|check| check.namespace == "billing").unwrap();
/// assert_eq!(check.secret_keys, ["api_key"]);
/// ```
#[doc(hidden)]
#[macro_export]
macro_rules! config_section {
    ($section:ty $(, plugins = [$($plugin:ty),+ $(,)?])? $(, cluster_consistent = [$($key:literal),* $(,)?])? $(, secret_keys = [$($secret:literal),* $(,)?])? $(,)?) => {
        $crate::__inventory::submit! {
            $crate::SectionCheck {
                namespace: <$section as $crate::ConfigSection>::NAMESPACE,
                type_name: ::core::any::type_name::<$section>,
                type_id: ::core::any::TypeId::of::<$section>,
                cluster_consistent: &[$($($key),*)?],
                owners: &[$($($crate::plugin::PluginId::of::<$plugin>),+)?],
                secret_keys: &[$($($secret),*)?],
                defaults: <$section as $crate::ConfigSection>::defaults,
                check: |repository| repository.config::<$section>().map(|_| ()),
            }
        }
    };
}
