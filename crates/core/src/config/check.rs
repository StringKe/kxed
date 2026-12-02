use super::{ConfigError, ConfigRepository};
use crate::plugin::PluginId;

/// 一个 typed section 的启动前检查登记，由 `#[derive(ConfigSection)]` 在声明处提交。编入 binary 即认领它的 namespace；
/// `check_sections` 一次跑完全部登记，让配置错误在 bind 端口与连接外部服务之前一次性报出来。
pub struct SectionCheck {
    pub namespace: &'static str,
    pub type_name: fn() -> &'static str,
    /// 同一 namespace 下区分「同一类型的重复登记」与「另一个类型」。
    pub type_id: fn() -> std::any::TypeId,
    /// 集群内所有进程必须取相同值的键（相对 namespace 的路径，`*` 匹配任意一段）。
    pub cluster_consistent: &'static [&'static str],
    /// 读取这个 section 的 owner plugin；为空表示框架或应用自己读取，与注册了哪些 plugin 无关。
    pub owners: &'static [fn() -> PluginId],
    /// 不能显示原值的键（相对 namespace 的路径，`*` 匹配任意一段），该键与它下面的全部子键都按 secret 处理。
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

    /// 登记的键（`pattern`）按 `.` 分段覆盖 `path`：逐段相同或该段是 `*`，`path` 可以更长，即等于该键或在它下面。
    /// `secret_keys` 与 `cluster_consistent` 都按这个规则匹配，具名子表写成 `disks.*.s3.bucket`。
    pub fn matches_key(pattern: &str, path: &str) -> bool {
        let mut parts = path.split('.');
        pattern.split('.').all(|segment| {
            parts
                .next()
                .is_some_and(|part| segment == "*" || segment == part)
        })
    }

    /// 编译期缺省值叠加 `ConfigLoader::with_section_default` 后的有效缺省值；不计入显式配置也不计入已读路径。
    pub fn effective_defaults(&self, repository: &ConfigRepository) -> serde_json::Value {
        match repository.section_default(self.namespace) {
            Some(overrides) => overlay((self.defaults)(), overrides),
            None => (self.defaults)(),
        }
    }

    /// 把显式配置值叠在有效缺省值上（对象逐键合并，其余覆盖），与 typed section 的合并顺序一致。
    pub fn effective_value(
        &self,
        repository: &ConfigRepository,
        configured: serde_json::Value,
    ) -> serde_json::Value {
        overlay(self.effective_defaults(repository), configured)
    }

    /// 每个集群一致键的完整路径与生效值：不带 `*` 的键取配置值，没配时取叠加 `section_defaults` 后的缺省；带 `*` 的键按已配置与缺省条目展开，叶子没配时取 null。读过的 section 会被算作应用自用，调用方要在全部判定之后调用。
    pub fn cluster_values(
        &self,
        repository: &ConfigRepository,
    ) -> Vec<(String, serde_json::Value)> {
        if self.cluster_consistent.is_empty() {
            return Vec::new();
        }
        let defaults = self.effective_defaults(repository);
        let mut values = Vec::new();
        for key in self.cluster_consistent {
            let segments: Vec<&str> = key.split('.').collect();
            if segments.contains(&"*") {
                let effective = match repository.get::<serde_json::Value>(self.namespace) {
                    Ok(configured) => overlay(defaults.clone(), configured),
                    Err(_) => defaults.clone(),
                };
                expand(
                    self.namespace.to_owned(),
                    &effective,
                    &segments,
                    &mut values,
                );
                continue;
            }
            let path = format!("{}.{key}", self.namespace);
            let fallback = defaults
                .pointer(&format!("/{}", segments.join("/")))
                .cloned()
                .unwrap_or_default();
            let effective = match repository.get::<serde_json::Value>(&path) {
                Ok(configured) => overlay(fallback, configured),
                Err(_) => fallback,
            };
            values.push((path, effective));
        }
        values
    }

    /// 应用自己的 section 总是检查，缺必填项就在启动前失败；plugin 的 section 没有配置值时只有默认值，不在这里报缺省必填项，留给 plugin 启动时判定。
    fn checked(&self, repository: &ConfigRepository) -> bool {
        self.owners.is_empty() || repository.contains(self.namespace).unwrap_or(true)
    }
}

fn overlay(base: serde_json::Value, top: serde_json::Value) -> serde_json::Value {
    match (base, top) {
        (serde_json::Value::Object(mut base), serde_json::Value::Object(top)) => {
            for (key, value) in top {
                let merged = match base.remove(&key) {
                    Some(existing) => overlay(existing, value),
                    None => value,
                };
                base.insert(key, merged);
            }
            serde_json::Value::Object(base)
        }
        (_, top) => top,
    }
}

fn expand(
    path: String,
    value: &serde_json::Value,
    segments: &[&str],
    values: &mut Vec<(String, serde_json::Value)>,
) {
    match segments.split_first() {
        None => values.push((path, value.clone())),
        Some((&"*", rest)) => {
            if let serde_json::Value::Object(entries) = value {
                let mut names: Vec<&String> = entries.keys().collect();
                names.sort();
                for name in names {
                    expand(format!("{path}.{name}"), &entries[name], rest, values);
                }
            }
        }
        Some((segment, rest)) => {
            let child = value.get(*segment).unwrap_or(&serde_json::Value::Null);
            expand(format!("{path}.{segment}"), child, rest, values);
        }
    }
}

fn sorted_checks() -> Vec<&'static SectionCheck> {
    let mut checks: Vec<&'static SectionCheck> =
        inventory::iter::<SectionCheck>.into_iter().collect();
    checks.sort_by_key(|check| (check.namespace, (check.type_name)()));
    checks
}

/// 全部登记的 section，按 namespace 排序，每个 namespace 一项；同一类型的多次登记合并 owner、集群一致键与 secret 键，另一个 crate 的 plugin 因此能为同一 section 追加 owner。不同类型的冲突由 `check_sections` 与 `check_registered_sections` 报出。
pub fn section_checks() -> Vec<&'static SectionCheck> {
    static MERGED: std::sync::OnceLock<Vec<SectionCheck>> = std::sync::OnceLock::new();
    MERGED
        .get_or_init(|| merged(&sorted_checks()))
        .iter()
        .collect()
}

/// 任一次登记没有 owner 时整段算应用自读，与单次登记的口径一致。
pub(super) fn merged(sorted: &[&'static SectionCheck]) -> Vec<SectionCheck> {
    sorted
        .chunk_by(|left, right| left.namespace == right.namespace)
        .map(|group| {
            let first = group[0];
            let same: Vec<_> = group
                .iter()
                .filter(|check| (check.type_id)() == (first.type_id)())
                .collect();
            let mut owners: Vec<fn() -> PluginId> = Vec::new();
            if same.iter().all(|check| !check.owners.is_empty()) {
                for owner in same.iter().flat_map(|check| check.owners) {
                    if !owners.iter().any(|known| known() == owner()) {
                        owners.push(*owner);
                    }
                }
            }
            // 多处登记的提交顺序由链接决定，按名字排序让报错里的 owner 顺序固定。
            if same.len() > 1 {
                owners.sort_by_key(|owner| short_type_name(owner().name()));
            }
            SectionCheck {
                namespace: first.namespace,
                type_name: first.type_name,
                type_id: first.type_id,
                cluster_consistent: union(same.iter().map(|check| check.cluster_consistent)),
                owners: Box::leak(owners.into_boxed_slice()),
                secret_keys: union(same.iter().map(|check| check.secret_keys)),
                defaults: first.defaults,
                check: first.check,
            }
        })
        .collect()
}

fn union(lists: impl Iterator<Item = &'static [&'static str]>) -> &'static [&'static str] {
    let mut keys: Vec<&'static str> = Vec::new();
    for key in lists.flatten() {
        if !keys.contains(key) {
            keys.push(*key);
        }
    }
    Box::leak(keys.into_boxed_slice())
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

/// 配了值、读取它的 plugin 本 App 都没注册、应用也没读过的 section，每项写成 `<namespace> (<plugin>)`，多个 owner 用 ` or ` 连接。
/// 调用方要在 `App::config_rule`、`uses_config` 与 `provide_with` 的闭包执行之后判定，它们读过的 section 算应用自用；无法判定某个 namespace 是否配了值时返回 `ConfigError`，不当作没配置放过。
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

/// 泛型实现不进诊断：`Result<(), ()>` 也按上面的首行报错，不报内层的 `(): Display`。
#[diagnostic::do_not_recommend]
impl<E: std::fmt::Display> ConfigCheckOutcome for Result<(), E> {
    fn into_check_result(self) -> Result<(), String> {
        self.map_err(|error| error.to_string())
    }
}

/// `#[derive(ConfigSection)]` 展开时的登记入口；`owners = [..]` 列出读取它的 owner plugin，都没注册时预检不读它，另一个 crate 为同一类型再登记一次即追加 owner；`secret_keys = [..]` 列出 `config show` 要隐藏原值的键。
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
/// config_section!(Billing, owners = [BillingPlugin], cluster_consistent = ["currency"], secret_keys = ["api_key"]);
/// let check = kxed_core::section_checks().into_iter().find(|check| check.namespace == "billing").unwrap();
/// assert_eq!(check.secret_keys, ["api_key"]);
/// ```
#[doc(hidden)]
#[macro_export]
macro_rules! config_section {
    ($section:ty $(, owners = [$($owner:ty),+ $(,)?])? $(, cluster_consistent = [$($key:literal),* $(,)?])? $(, secret_keys = [$($secret:literal),* $(,)?])? $(,)?) => {
        $crate::__inventory::submit! {
            $crate::SectionCheck {
                namespace: <$section as $crate::ConfigSection>::NAMESPACE,
                type_name: ::core::any::type_name::<$section>,
                type_id: ::core::any::TypeId::of::<$section>,
                cluster_consistent: &[$($($key),*)?],
                owners: &[$($($crate::plugin::PluginId::of::<$owner>),+)?],
                secret_keys: &[$($($secret),*)?],
                defaults: <$section as $crate::ConfigSection>::defaults,
                check: |repository| repository.config::<$section>().map(|_| ()),
            }
        }
    };
}
