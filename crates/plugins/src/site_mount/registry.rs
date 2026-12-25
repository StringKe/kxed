use crate::site_mount::SiteMountError;
use crate::site_mount::host::normalize_binding_host;
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 网站产物在对象存储里的位置：对象键根为 `<prefix>/<version>`，`release.json` 位于其下。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteMountArtifact {
    prefix: String,
    version: String,
}

impl SiteMountArtifact {
    pub fn new(
        prefix: impl Into<String>,
        version: impl Into<String>,
    ) -> Result<Self, SiteMountError> {
        let prefix = prefix.into();
        let version = version.into();
        validate_segments("prefix", &prefix)?;
        validate_segments("version", &version)?;
        Ok(Self { prefix, version })
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub(crate) fn root_key(&self) -> String {
        format!("{}/{}", self.prefix, self.version)
    }
}

fn validate_segments(label: &str, value: &str) -> Result<(), SiteMountError> {
    if value.is_empty() {
        return Err(SiteMountError::Artifact(format!(
            "artifact {label} must not be empty"
        )));
    }
    if value.starts_with('/') || value.ends_with('/') {
        return Err(SiteMountError::Artifact(format!(
            "artifact {label} {value:?} must not start or end with '/'"
        )));
    }
    if value.contains('\\') || value.chars().any(char::is_control) {
        return Err(SiteMountError::Artifact(format!(
            "artifact {label} {value:?} must not contain backslashes or control characters"
        )));
    }
    for segment in value.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(SiteMountError::Artifact(format!(
                "artifact {label} {value:?} contains an empty, '.' or '..' segment"
            )));
        }
    }
    Ok(())
}

#[derive(Clone)]
enum Binding {
    Live(SiteMountArtifact),
    Gone,
}

pub(crate) enum Resolved {
    Live(String, SiteMountArtifact),
    Gone,
}

#[derive(Default)]
struct RegistryInner {
    hosts: RwLock<BTreeMap<String, Binding>>,
    fallback: RwLock<Option<String>>,
}

/// 进程内「主机名 -> 产物前缀与版本」映射；切换版本就是替换指针，下一次请求立即生效。克隆共用同一份映射。
#[derive(Clone, Default)]
pub struct SiteMountRegistry {
    inner: Arc<RegistryInner>,
}

impl SiteMountRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记或替换主机映射；主机名归一化为小写裸域名，产物路径校验在构造 `SiteMountArtifact` 时完成。
    pub fn set(&self, host: &str, artifact: SiteMountArtifact) -> Result<(), SiteMountError> {
        let host = normalize_binding_host(host)?;
        self.inner
            .hosts
            .write()
            .insert(host, Binding::Live(artifact));
        Ok(())
    }

    /// 把主机标为已下线：之后的请求一律返回 410，不走兜底主机；再次 `set` 即恢复上线。
    pub fn set_gone(&self, host: &str) -> Result<(), SiteMountError> {
        let host = normalize_binding_host(host)?;
        self.inner.hosts.write().insert(host, Binding::Gone);
        Ok(())
    }

    /// 删除主机登记（上线或已下线），之后按未登记主机处理（兜底主机或 404）。返回删除前的产物，已下线的返回 `None`。
    pub fn remove(&self, host: &str) -> Option<SiteMountArtifact> {
        let host = normalize_binding_host(host).ok()?;
        match self.inner.hosts.write().remove(&host)? {
            Binding::Live(artifact) => Some(artifact),
            Binding::Gone => None,
        }
    }

    /// 上线主机的产物；未登记或已下线返回 `None`。
    pub fn get(&self, host: &str) -> Option<SiteMountArtifact> {
        let host = normalize_binding_host(host).ok()?;
        match self.inner.hosts.read().get(&host)? {
            Binding::Live(artifact) => Some(artifact.clone()),
            Binding::Gone => None,
        }
    }

    pub fn is_gone(&self, host: &str) -> bool {
        normalize_binding_host(host)
            .is_ok_and(|host| matches!(self.inner.hosts.read().get(&host), Some(Binding::Gone)))
    }

    /// 已登记的主机名，包含已下线的。
    pub fn hosts(&self) -> Vec<String> {
        self.inner.hosts.read().keys().cloned().collect()
    }

    /// 未登记主机名使用的兜底主机；`None` 清除兜底，未登记的请求直接返回 404。
    pub fn set_fallback_host(&self, host: Option<&str>) -> Result<(), SiteMountError> {
        let normalized = match host {
            Some(host) => Some(normalize_binding_host(host)?),
            None => None,
        };
        *self.inner.fallback.write() = normalized;
        Ok(())
    }

    pub fn fallback_host(&self) -> Option<String> {
        self.inner.fallback.read().clone()
    }

    pub(crate) fn resolve(&self, host: &str) -> Option<Resolved> {
        let hosts = self.inner.hosts.read();
        match hosts.get(host) {
            Some(Binding::Live(artifact)) => {
                return Some(Resolved::Live(host.to_owned(), artifact.clone()));
            }
            Some(Binding::Gone) => return Some(Resolved::Gone),
            None => {}
        }
        let fallback = self.inner.fallback.read();
        let fallback = fallback.as_deref()?;
        match hosts.get(fallback)? {
            Binding::Live(artifact) => Some(Resolved::Live(fallback.to_owned(), artifact.clone())),
            Binding::Gone => Some(Resolved::Gone),
        }
    }
}
