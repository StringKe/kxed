use super::loader::serialized_layer;
use super::text::Text;
use super::{ConfigError, ConfigSources};
use config::Config;
use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::any::{type_name, Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

type CachedSection = Arc<dyn Any + Send + Sync>;

#[derive(Default)]
struct SectionCache {
    values: HashMap<TypeId, CachedSection>,
    owners: HashMap<&'static str, (TypeId, &'static str)>,
}

/// 一个配置 namespace 的 typed schema：`defaults` 是优先级最低的一层，未知字段与 `validate` 失败都让读取失败。
/// 应用与 plugin 用 `#[derive(ConfigSection)]` 生成实现并登记预检；下例的手写实现只说明 trait 的含义。
/// ```
/// use kxed_core::{ConfigError, ConfigLoader, ConfigSection};
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct Billing {
///     currency: String,
///     max_retries: u32,
/// }
///
/// impl ConfigSection for Billing {
///     const NAMESPACE: &'static str = "billing";
///
///     fn defaults() -> serde_json::Value {
///         serde_json::json!({ "currency": "USD", "max_retries": 3 })
///     }
///
///     fn validate(&self) -> Result<(), ConfigError> {
///         ConfigError::ensure_range(Self::NAMESPACE, "max_retries", u64::from(self.max_retries), 1, 10)
///     }
/// }
///
/// let config = ConfigLoader::testing().with_override("billing.max_retries", 5)?.load()?;
/// let billing = config.config::<Billing>()?;
/// assert_eq!((billing.currency.as_str(), billing.max_retries), ("USD", 5));
///
/// let invalid = ConfigLoader::testing().with_override("billing.max_retries", 0)?.load()?;
/// assert!(invalid.config::<Billing>().is_err());
/// let unknown = ConfigLoader::testing().with_override("billing.retries", 5)?.load()?;
/// assert!(unknown.config::<Billing>().is_err());
/// # Ok::<(), ConfigError>(())
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` 未实现 `ConfigSection`",
    label = "为该配置结构体添加 `#[derive(ConfigSection)]` 或实现 `ConfigSection`",
    note = "配置段需同时满足 `DeserializeOwned + Send + Sync + 'static` 并用 `config_section!` / `#[derive(ConfigSection)]` 注册命名空间"
)]
pub trait ConfigSection: DeserializeOwned + Send + Sync + 'static {
    const NAMESPACE: &'static str;

    fn defaults() -> Value {
        Value::Object(Map::new())
    }

    /// 反序列化之后的业务校验，默认全部通过；返回的 `ConfigError` 原样交给 [`ConfigRepository::config`] 的调用方，启动期读取时启动失败。
    fn validate(&self) -> Result<(), ConfigError> {
        Ok(())
    }
}

struct RepositoryInner {
    values: Config,
    section_defaults: Config,
    sources: ConfigSources,
    sections: RwLock<SectionCache>,
    raw_reads: RwLock<HashSet<String>>,
}

#[derive(Clone)]
pub struct ConfigRepository {
    inner: Arc<RepositoryInner>,
}

impl ConfigRepository {
    pub(crate) fn new(values: Config, sources: ConfigSources, section_defaults: Config) -> Self {
        Self {
            inner: Arc::new(RepositoryInner {
                values,
                section_defaults,
                sources,
                sections: RwLock::new(SectionCache::default()),
                raw_reads: RwLock::new(HashSet::new()),
            }),
        }
    }

    pub fn environment(&self) -> &str {
        &self.inner.sources.environment
    }

    /// 本次加载读到的来源，不含生效值。
    pub fn sources(&self) -> &ConfigSources {
        &self.inner.sources
    }

    pub fn contains(&self, path: &str) -> Result<bool, ConfigError> {
        match self.inner.values.get::<config::Value>(path) {
            Ok(_) => Ok(true),
            Err(config::ConfigError::NotFound(_)) => Ok(false),
            Err(_) => Err(ConfigError::InvalidPath(path.to_string())),
        }
    }

    /// 与 typed section 走同一条文本解析通道，同一个 key 在不同读取入口下解析结果一致。
    /// 已读取的路径记为已认领，从 `unclaimed_namespaces` 中排除。
    pub fn get<T>(&self, path: &str) -> Result<T, ConfigError>
    where
        T: DeserializeOwned,
    {
        if !self.inner.raw_reads.read().contains(path) {
            self.inner.raw_reads.write().insert(path.to_string());
        }
        let value = self
            .inner
            .values
            .get::<Value>(path)
            .map_err(|error| ConfigError::Value {
                path: path.to_string(),
                message: super::error::sanitized(&error),
            })?;
        T::deserialize(Text(value)).map_err(|error| {
            let origin = self
                .inner
                .values
                .get::<config::Value>(path)
                .ok()
                .and_then(|value| value.origin().map(str::to_owned));
            ConfigError::Value {
                path: path.to_string(),
                message: super::error::field_diagnostic(
                    &error.to_string(),
                    path,
                    origin.as_deref(),
                ),
            }
        })
    }

    /// 列出没有 `ConfigSection` 认领的 namespace：编入 binary 的登记、读过的 section 与 `get` 读过的路径都算认领。
    /// unknown-field fail-closed 只在 section 内部生效，拼错第一段（`KXED__SERVR__HTTP__BIND`）的配置靠这里报出。
    pub fn unclaimed_namespaces(&self) -> Vec<String> {
        let cache = self.inner.sections.read();
        let reads = self.inner.raw_reads.read();
        let owners = super::section_checks()
            .into_iter()
            .map(|check| check.namespace)
            .chain(cache.owners.keys().copied())
            .chain(reads.iter().map(String::as_str))
            .collect::<Vec<_>>();
        super::unclaimed::unclaimed(&self.inner.values, &owners)
    }

    /// 经 `config::<T>()` 读过这个 namespace，或经 `get` 读过它下面的路径。
    pub(crate) fn has_read(&self, namespace: &str) -> bool {
        if self.inner.sections.read().owners.contains_key(namespace) {
            return true;
        }
        self.inner.raw_reads.read().iter().any(|path| {
            path == namespace
                || path
                    .strip_prefix(namespace)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }

    pub(super) fn section_default(&self, namespace: &str) -> Option<Value> {
        self.inner.section_defaults.get::<Value>(namespace).ok()
    }

    /// 把 `T::defaults()` 与已加载的来源合并后反序列化并校验，结果按类型缓存；与 handler、plugin 上下文的 `config::<T>()` 同名同义。
    /// namespace 已被另一个类型认领、出现未知字段、值的类型不符或 `T::validate` 失败时返回 `ConfigError`。
    pub fn config<T>(&self) -> Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        let requested = TypeId::of::<T>();
        if let Some(value) = self.inner.sections.read().values.get(&requested).cloned() {
            return downcast_section::<T>(value);
        }
        let mut cache = self.inner.sections.write();
        if let Some(value) = cache.values.get(&requested) {
            return downcast_section::<T>(value.clone());
        }
        if let Some((owner, owner_name)) = cache.owners.get(T::NAMESPACE) {
            if *owner != requested {
                return Err(ConfigError::NamespaceOwner {
                    namespace: T::NAMESPACE,
                    owner: owner_name,
                    requested: type_name::<T>(),
                });
            }
        } else {
            cache
                .owners
                .insert(T::NAMESPACE, (requested, type_name::<T>()));
        }
        let defaults = serialized_layer(T::NAMESPACE, T::defaults())
            .map_err(|error| ConfigError::section(T::NAMESPACE, error.to_string()))?;
        let mut builder = Config::builder().add_source(defaults);
        for layer in [&self.inner.section_defaults, &self.inner.values] {
            if let Some(layer) = namespace_layer(layer, T::NAMESPACE)? {
                builder = builder.add_source(layer);
            }
        }
        let values = builder
            .build()
            .map_err(|error| ConfigError::section(T::NAMESPACE, super::error::sanitized(&error)))?;
        let section = deserialize_section::<T>(&values)?;
        section.validate()?;
        let section = Arc::new(section);
        cache.values.insert(requested, section.clone());
        Ok(section)
    }
}

fn namespace_layer(
    values: &Config,
    namespace: &'static str,
) -> Result<Option<Config>, ConfigError> {
    match values.get::<serde_json::Value>(namespace) {
        Ok(value) => serialized_layer(namespace, value)
            .map(Some)
            .map_err(|error| ConfigError::section(namespace, error.to_string())),
        Err(config::ConfigError::NotFound(_)) => Ok(None),
        Err(error) => Err(ConfigError::section(
            namespace,
            super::error::sanitized(&error),
        )),
    }
}

fn downcast_section<T>(value: CachedSection) -> Result<Arc<T>, ConfigError>
where
    T: ConfigSection,
{
    value
        .downcast::<T>()
        .map_err(|_| ConfigError::section(T::NAMESPACE, "typed cache mismatch"))
}

enum SectionFailure<E> {
    Unknown(String),
    Invalid(E),
}

fn deserialize_section<T>(values: &Config) -> Result<T, ConfigError>
where
    T: ConfigSection,
{
    // config 合并时丢弃空数组与空表，默认值全是空集合的 section 未配置时没有这个 key。
    let value = match values.get::<Value>(T::NAMESPACE) {
        Err(config::ConfigError::NotFound(_)) => Value::Object(Map::new()),
        value => value.map_err(section_error::<T>)?,
    };
    let mut track = serde_path_to_error::Track::new();
    let parsed = tracked_deserialize::<T, _>(serde_path_to_error::Deserializer::new(
        Text(value),
        &mut track,
    ));
    match parsed {
        Ok(section) => Ok(section),
        Err(SectionFailure::Unknown(path)) => Err(unknown_field::<T>(&path)),
        Err(SectionFailure::Invalid(error)) => Err(invalid_field::<T>(
            values,
            &track.path().to_string(),
            &error,
        )),
    }
}

/// 取值来源（文件或环境变量）只有 config-rs 记得，按出错字段的完整 key 回查。
fn invalid_field<T>(values: &Config, path: &str, error: &serde_json::Error) -> ConfigError
where
    T: ConfigSection,
{
    let key = match path {
        "." => T::NAMESPACE.to_string(),
        path => format!("{}.{path}", T::NAMESPACE),
    };
    let origin = values
        .get::<config::Value>(&key)
        .ok()
        .and_then(|value| value.origin().map(str::to_owned));
    ConfigError::section(
        T::NAMESPACE,
        super::error::field_diagnostic(&error.to_string(), &key, origin.as_deref()),
    )
}

fn section_error<T>(error: config::ConfigError) -> ConfigError
where
    T: ConfigSection,
{
    ConfigError::section(T::NAMESPACE, super::error::sanitized(&error))
}

fn tracked_deserialize<'de, T, D>(deserializer: D) -> Result<T, SectionFailure<D::Error>>
where
    T: DeserializeOwned,
    D: serde::Deserializer<'de>,
{
    let mut unknown = None;
    let parsed = serde_ignored::deserialize(deserializer, |path| {
        if unknown.is_none() {
            unknown = Some(path.to_string());
        }
    });
    match (parsed, unknown) {
        (_, Some(path)) => Err(SectionFailure::Unknown(path)),
        (Ok(section), None) => Ok(section),
        (Err(error), None) => Err(SectionFailure::Invalid(error)),
    }
}

fn unknown_field<T>(path: &str) -> ConfigError
where
    T: ConfigSection,
{
    ConfigError::section(T::NAMESPACE, format!("unknown typed field `{path}`"))
}

impl Debug for ConfigRepository {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConfigRepository")
            .field("environment", &self.environment())
            .finish_non_exhaustive()
    }
}
