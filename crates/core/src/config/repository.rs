use super::loader::serialized_layer;
use super::ConfigError;
use config::Config;
use parking_lot::RwLock;
use serde::de::{DeserializeOwned, IntoDeserializer};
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

    pub fn get<T>(&self, path: &str) -> Result<T, ConfigError>
    where
        T: DeserializeOwned,
    {
        self.inner
            .values
            .get(path)
            .map_err(|error| ConfigError::Value {
                path: path.to_string(),
                message: super::error::sanitized(&error),
            })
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

fn downcast_section<T>(value: CachedSection) -> Result<Arc<T>, ConfigError>
where
    T: ConfigSection,
{
    value
        .downcast::<T>()
        .map_err(|_| ConfigError::section(T::NAMESPACE, "typed cache mismatch"))
}

fn deserialize_section<T>(values: &Config) -> Result<T, ConfigError>
where
    T: ConfigSection,
{
    let value = values
        .get::<Value>(T::NAMESPACE)
        .map_err(|error| ConfigError::section(T::NAMESPACE, super::error::sanitized(&error)))?;
    let mut unknown = None;
    let parsed = serde_ignored::deserialize(value.into_deserializer(), |path| {
        if unknown.is_none() {
            unknown = Some(path.to_string());
        }
    });
    match parsed {
        Ok(section) => match unknown {
            Some(path) => Err(ConfigError::section(
                T::NAMESPACE,
                format!("unknown typed field `{path}`"),
            )),
            None => Ok(section),
        },
        Err(_) => values
            .get(T::NAMESPACE)
            .map_err(|error| ConfigError::section(T::NAMESPACE, super::error::sanitized(&error))),
    }
}

impl Debug for ConfigRepository {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConfigRepository")
            .field("environment", &self.environment())
            .finish_non_exhaustive()
    }
}
