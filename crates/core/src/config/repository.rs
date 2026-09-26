use super::loader::serialized_layer;
use super::text::Text;
use super::ConfigError;
use config::Config;
use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::any::{type_name, Any, TypeId};
use std::collections::HashMap;
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

type CachedSection = Arc<dyn Any + Send + Sync>;

#[derive(Default)]
struct SectionCache {
    values: HashMap<TypeId, CachedSection>,
    owners: HashMap<&'static str, (TypeId, &'static str)>,
}

pub trait ConfigSection: DeserializeOwned + Send + Sync + 'static {
    const NAMESPACE: &'static str;

    fn defaults() -> Value {
        Value::Object(Map::new())
    }

    fn validate(&self) -> Result<(), ConfigError> {
        Ok(())
    }
}

struct RepositoryInner {
    values: Config,
    environment: Arc<str>,
    sections: RwLock<SectionCache>,
}

#[derive(Clone)]
pub struct ConfigRepository {
    inner: Arc<RepositoryInner>,
}

impl ConfigRepository {
    pub(crate) fn new(values: Config, environment: String) -> Self {
        Self {
            inner: Arc::new(RepositoryInner {
                values,
                environment: Arc::from(environment),
                sections: RwLock::new(SectionCache::default()),
            }),
        }
    }

    pub fn environment(&self) -> &str {
        &self.inner.environment
    }

    pub fn contains(&self, path: &str) -> Result<bool, ConfigError> {
        match self.inner.values.get::<config::Value>(path) {
            Ok(_) => Ok(true),
            Err(config::ConfigError::NotFound(_)) => Ok(false),
            Err(_) => Err(ConfigError::InvalidPath(path.to_string())),
        }
    }

    /// 与 typed section 走同一条文本解析通道，同一个 key 不会因为读法不同得到不同的值。
    pub fn get<T>(&self, path: &str) -> Result<T, ConfigError>
    where
        T: DeserializeOwned,
    {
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

    /// 列出没有任何 `ConfigSection` 认领的 namespace。unknown-field fail-closed 只在 section
    /// 内部生效，拼错第一段（`KXED__SERVR__HTTP__BIND`）的配置无人读取也无人报错。owners 在
    /// `section::<T>()` 首次读取时登记，因此调用点必须在全部 plugin 完成 boot 之后。
    pub fn unclaimed_namespaces(&self) -> Vec<String> {
        let Ok(root) = self
            .inner
            .values
            .clone()
            .try_deserialize::<Map<String, Value>>()
        else {
            return Vec::new();
        };
        let cache = self.inner.sections.read();
        let owners = cache.owners.keys().copied().collect::<Vec<_>>();
        let mut names = Vec::new();
        collect_unclaimed(&owners, "", root, &mut names);
        names.sort();
        names
    }

    pub fn section<T>(&self) -> Result<Arc<T>, ConfigError>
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
        match self.inner.values.get::<serde_json::Value>(T::NAMESPACE) {
            Ok(value) => {
                let configured = serialized_layer(T::NAMESPACE, value)
                    .map_err(|error| ConfigError::section(T::NAMESPACE, error.to_string()))?;
                builder = builder.add_source(configured);
            }
            Err(config::ConfigError::NotFound(_)) => {}
            Err(error) => {
                return Err(ConfigError::section(
                    T::NAMESPACE,
                    super::error::sanitized(&error),
                ));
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

/// 点分 namespace（`plugins.mail`）的上层 key 本身没有 owner，要下探到 owner 或第一个不在任何 owner 路径上的 key。
fn collect_unclaimed(
    owners: &[&str],
    prefix: &str,
    table: Map<String, Value>,
    out: &mut Vec<String>,
) {
    for (name, value) in table {
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}.{name}")
        };
        if owners.contains(&path.as_str()) {
            continue;
        }
        let encloses_owner = owners.iter().any(|owner| {
            owner
                .strip_prefix(path.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
        });
        match value {
            Value::Object(children) if encloses_owner => {
                collect_unclaimed(owners, &path, children, out)
            }
            _ => out.push(path),
        }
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
