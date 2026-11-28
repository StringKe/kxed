use super::{SqlTaskStoreConfig, TaskStoreError};
use crate::storage::TaskStoreLocality;
use kxed_core::ExposeSecret;

impl SqlTaskStoreConfig {
    /// 只解析 URL，不连接也不访问文件系统。
    pub fn locality(&self) -> TaskStoreLocality {
        locality_of(self.url.expose_secret())
    }

    /// 相对路径的 SQLite 文件此刻不存在时给出它的绝对路径：命令进程据此提示本次打开新建了一份空库。
    pub(crate) fn missing_relative_file(&self) -> Option<std::path::PathBuf> {
        let url = self.url.expose_secret();
        if locality_of(url) != TaskStoreLocality::SqliteRelativePath {
            return None;
        }
        let rest = url.strip_prefix("sqlite:")?;
        let rest = rest.strip_prefix("//").unwrap_or(rest);
        let path = rest.split_once('?').map_or(rest, |(path, _)| path);
        let file = std::env::current_dir().ok()?.join(path);
        (!file.exists()).then_some(file)
    }
}

pub(super) fn locality_of(url: &str) -> TaskStoreLocality {
    let Some(rest) = url.strip_prefix("sqlite:") else {
        return TaskStoreLocality::Shared;
    };
    if super::driver::sqlite::is_memory(url) {
        return TaskStoreLocality::SqliteInMemory;
    }
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let path = rest.split_once('?').map_or(rest, |(path, _)| path);
    if path.is_empty() {
        TaskStoreLocality::SqliteInMemory
    } else if path.starts_with('/') {
        TaskStoreLocality::SqliteAbsolutePath
    } else {
        TaskStoreLocality::SqliteRelativePath
    }
}

/// 认识的 scheme 缺 feature 时报出 feature 名；不认识的 scheme 才是 `UnsupportedBackend`。
pub(super) fn check_scheme(url: &str) -> Result<(), TaskStoreError> {
    let (enabled, feature, facade_feature) = match url.split_once(':').map(|(scheme, _)| scheme) {
        Some("sqlite") => (
            cfg!(feature = "storage-sqlite"),
            "storage-sqlite",
            "task-sqlite",
        ),
        Some("postgres" | "postgresql") => (
            cfg!(feature = "storage-postgres"),
            "storage-postgres",
            "task-postgres",
        ),
        Some("mysql") => (
            cfg!(feature = "storage-mysql"),
            "storage-mysql",
            "task-mysql",
        ),
        _ => return Err(TaskStoreError::UnsupportedBackend),
    };
    if enabled {
        Ok(())
    } else {
        Err(TaskStoreError::FeatureDisabled {
            feature,
            facade_feature,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{check_scheme, locality_of};
    use crate::storage::{TaskStoreError, TaskStoreLocality};

    #[test]
    fn locality_is_read_from_the_url_alone() {
        for (url, locality) in [
            ("sqlite::memory:", TaskStoreLocality::SqliteInMemory),
            (
                "sqlite://file:tasks?mode=memory&cache=shared",
                TaskStoreLocality::SqliteInMemory,
            ),
            (
                "sqlite://kxed-tasks.sqlite?mode=rwc",
                TaskStoreLocality::SqliteRelativePath,
            ),
            (
                "sqlite:///var/lib/kxed/tasks.sqlite?mode=rwc",
                TaskStoreLocality::SqliteAbsolutePath,
            ),
            ("postgres://kxed@db/kxed", TaskStoreLocality::Shared),
            ("mysql://kxed@db/kxed", TaskStoreLocality::Shared),
        ] {
            assert_eq!(locality_of(url), locality, "{url}");
        }
    }

    #[test]
    fn only_a_relative_file_that_does_not_exist_yet_is_reported_missing() {
        let config = |url: &str| crate::storage::SqlTaskStoreConfig {
            url: url.to_owned().into(),
            ..Default::default()
        };
        let missing = config("sqlite://kxed-no-such-file.sqlite?mode=rwc").missing_relative_file();
        assert!(missing.is_some_and(|file| file.is_absolute()));
        for url in [
            "sqlite://Cargo.toml?mode=rwc",
            "sqlite:///nonexistent/kxed-no-such-file.sqlite",
            "sqlite::memory:",
            "postgres://kxed@db/kxed",
        ] {
            assert_eq!(config(url).missing_relative_file(), None, "{url}");
        }
    }

    #[test]
    fn a_known_scheme_without_its_feature_names_the_feature() {
        for (url, enabled, facade_feature) in [
            (
                "sqlite::memory:",
                cfg!(feature = "storage-sqlite"),
                "task-sqlite",
            ),
            (
                "postgres://db/kxed",
                cfg!(feature = "storage-postgres"),
                "task-postgres",
            ),
            (
                "mysql://db/kxed",
                cfg!(feature = "storage-mysql"),
                "task-mysql",
            ),
        ] {
            match check_scheme(url) {
                Ok(()) => assert!(enabled, "{url}"),
                Err(error) => {
                    assert!(!enabled, "{url}");
                    assert!(matches!(error, TaskStoreError::FeatureDisabled { .. }));
                    assert!(error.to_string().contains(facade_feature), "{error}");
                }
            }
        }
        assert_eq!(
            check_scheme("oracle://db"),
            Err(TaskStoreError::UnsupportedBackend)
        );
    }
}
