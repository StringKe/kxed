//! `object_store.disks.<name>.*`：具名存储。每个 disk 与缺省存储同一组 `s3` 或 `local` 键，外加 `prefix` 与 `read_only`；section 校验管名字、键与取值，后端选择依赖构造器（`memory()` 时每个 disk 一份进程内存储），由预检与 start 共用 [`DiskConfig::source`]。

use crate::object_store::{
    LocalStoreConfig, ObjectStoreClient, ObjectStoreConfig, ObjectStoreMirrorPolicy, S3Config,
};
use kxed_core::{ConfigError, ConfigSection};
use object_store::path::Path;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiskConfig {
    /// 这个 disk 的 key 都放在前缀之下，多个 disk 可以共用一个 bucket 或目录。
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    read_only: bool,
    /// 写入成功后同步写到这个 disk，读只走本 disk；留空不镜像。
    #[serde(default)]
    mirror_to: String,
    /// 镜像写失败的处理，只在写了 `mirror_to` 时有意义，缺省 `fail`。
    mirror_policy: Option<ObjectStoreMirrorPolicy>,
    s3: Option<S3Config>,
    local: Option<LocalStoreConfig>,
}

pub(crate) enum DiskSource<'a> {
    Memory,
    Local(&'a LocalStoreConfig),
    S3(&'a S3Config),
}

pub(crate) fn validate(
    disks: &BTreeMap<String, DiskConfig>,
    default: &str,
) -> Result<(), ConfigError> {
    for (name, disk) in disks {
        let allowed = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
        if name.is_empty() || !name.bytes().all(allowed) {
            return Err(invalid(format!(
                "disk name {name:?} must use only a-z, 0-9 and _"
            )));
        }
        disk.validate(name)?;
        disk.validate_mirror(name, disks)?;
    }
    if !default.is_empty() && !disks.contains_key(default) {
        return Err(invalid(format!(
            "default names disk {default:?}, which object_store.disks does not configure"
        )));
    }
    Ok(())
}

impl DiskConfig {
    fn validate(&self, name: &str) -> Result<(), ConfigError> {
        if self.s3.is_some() && self.local.is_some() {
            return Err(invalid(format!(
                "disks.{name}: s3 and local are both configured: keep the one this disk uses"
            )));
        }
        if parse_prefix(&self.prefix).is_none() {
            return Err(invalid(format!(
                "disks.{name}.prefix must be segments separated by /, without empty, ., .., \\ or : characters"
            )));
        }
        if let Some(s3) = &self.s3 {
            s3.validate().map_err(|error| nested(name, "s3", error))?;
        }
        if let Some(local) = &self.local {
            local
                .validate()
                .map_err(|error| nested(name, "local", error))?;
        }
        Ok(())
    }

    fn validate_mirror(
        &self,
        name: &str,
        disks: &BTreeMap<String, DiskConfig>,
    ) -> Result<(), ConfigError> {
        if self.mirror_to.is_empty() {
            if self.mirror_policy.is_some() {
                return Err(invalid(format!(
                    "disks.{name}.mirror_policy needs disks.{name}.mirror_to"
                )));
            }
            return Ok(());
        }
        let target = &self.mirror_to;
        let Some(other) = disks.get(target) else {
            return Err(invalid(format!(
                "disks.{name}.mirror_to names disk {target:?}, which object_store.disks does not configure"
            )));
        };
        let refusal = if target == name {
            "cannot mirror to itself"
        } else if self.read_only {
            "needs a writable disk: remove read_only"
        } else if other.read_only {
            "needs a writable target disk: the target is read_only"
        } else if !other.mirror_to.is_empty() {
            "cannot chain: the target disk mirrors to another disk"
        } else {
            return Ok(());
        };
        Err(invalid(format!("disks.{name}.mirror_to {refusal}")))
    }

    /// 配了 `mirror_to` 时的镜像目标名与失败策略。
    pub(crate) fn mirror(&self) -> Option<(&str, ObjectStoreMirrorPolicy)> {
        (!self.mirror_to.is_empty()).then(|| {
            (
                self.mirror_to.as_str(),
                self.mirror_policy.unwrap_or_default(),
            )
        })
    }

    /// `memory` 为真时（`ObjectStorePlugin::memory()`）不读 `s3` 与 `local`，否则两者必须写一个。
    pub(crate) fn source(&self, name: &str, memory: bool) -> Result<DiskSource<'_>, ConfigError> {
        match (memory, &self.local, &self.s3) {
            (true, _, _) => Ok(DiskSource::Memory),
            (false, Some(local), _) => Ok(DiskSource::Local(local)),
            (false, None, Some(_)) if !cfg!(feature = "object-store-s3") => Err(s3_feature(name)),
            (false, None, Some(s3)) => Ok(DiskSource::S3(s3)),
            (false, None, None) => Err(invalid(format!(
                "disks.{name}: set disks.{name}.s3.* or disks.{name}.local.root"
            ))),
        }
    }

    /// 本机目录的前缀并进目录路径，其余后端由 [`ObjectStoreClient::scoped`] 套前缀；只读的本机 disk 不建目录。
    pub(crate) fn open(&self, name: &str, memory: bool) -> Result<ObjectStoreClient, ConfigError> {
        let prefix = parse_prefix(&self.prefix).ok_or_else(|| {
            invalid(format!(
                "disks.{name}.prefix must be segments separated by /, without empty, ., .., \\ or : characters"
            ))
        })?;
        let opened = match self.source(name, memory)? {
            DiskSource::Memory => ObjectStoreClient::memory(),
            DiskSource::Local(local) => {
                let root = prefix
                    .parts()
                    .fold(PathBuf::from(&local.root), |root, part| {
                        root.join(part.as_ref())
                    });
                ObjectStoreClient::local_at(&root, !self.read_only)
                    .map_err(|error| nested(name, "local", error))?
            }
            DiskSource::S3(s3) => open_s3(name, s3)?,
        };
        Ok(opened.scoped(&prefix, self.read_only))
    }
}

#[cfg(feature = "object-store-s3")]
fn open_s3(name: &str, s3: &S3Config) -> Result<ObjectStoreClient, ConfigError> {
    ObjectStoreClient::s3(s3).map_err(|error| nested(name, "s3", error))
}

#[cfg(not(feature = "object-store-s3"))]
fn open_s3(name: &str, _: &S3Config) -> Result<ObjectStoreClient, ConfigError> {
    Err(s3_feature(name))
}

fn s3_feature(name: &str) -> ConfigError {
    invalid(format!(
        "disks.{name}.s3 needs the kxed-plugins feature `object-store-s3` (enabled by kxed feature `object-store`)"
    ))
}

/// 后端自己的校验报在 `object_store.s3` 或 `object_store.local` 名下，改报到这个 disk 的键下。
fn nested(name: &str, backend: &str, error: ConfigError) -> ConfigError {
    match error {
        ConfigError::Section { message, .. } => {
            invalid(format!("disks.{name}.{backend}: {message}"))
        }
        other => other,
    }
}

fn invalid(message: String) -> ConfigError {
    ConfigError::section(ObjectStoreConfig::NAMESPACE, message)
}

fn parse_prefix(raw: &str) -> Option<Path> {
    if raw.contains(['\\', ':']) {
        return None;
    }
    let parsed = Path::parse(raw).ok()?;
    for part in parsed.parts() {
        let segment = part.as_ref();
        if segment.is_empty() || matches!(segment, "." | "..") || segment.contains(['/', '\\', ':'])
        {
            return None;
        }
    }
    Some(parsed)
}

#[cfg(test)]
mod tests {
    use super::parse_prefix;

    #[test]
    fn prefix_rejects_backslashes_colons_and_traversal_segments() {
        assert!(parse_prefix("").is_some());
        assert!(parse_prefix("reports/2026").is_some());
        for bad in [
            "a\\b",
            "..\\outside",
            "C:",
            "C:\\Windows",
            "tenant:acme",
            "a//b",
            "a/../b",
            "./a",
        ] {
            assert!(parse_prefix(bad).is_none(), "should reject {bad:?}");
        }
    }
}
