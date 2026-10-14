//! `object_store.s3.*`：S3 兼容存储的连接参数。凭据字段是 `SecretString`，
//! Debug 与报错都不回显；注册 [`ObjectStorePlugin`](crate::ObjectStorePlugin) 后缺 bucket 让预检与 build 同样失败。
//! `object_store.local.*`：本机目录后端，见 [`LocalSettings`]。

use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3Settings {
    pub bucket: String,
    pub region: String,
    /// 留空走 AWS 官方端点；MinIO、R2、RustFS 等兼容存储填它们的 URL。
    pub endpoint: String,
    pub access_key_id: SecretString,
    pub secret_access_key: SecretString,
    pub allow_http: bool,
    pub virtual_hosted_style: bool,
    /// 单次存储请求的上限，含客户端重试；超时按存储暂不可用处理。
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
}

kxed_core::config_section!(
    S3Settings,
    plugins = [crate::ObjectStorePlugin],
    cluster_consistent = ["bucket", "region", "endpoint"],
    secret_keys = ["access_key_id", "secret_access_key"]
);

impl ConfigSection for S3Settings {
    const NAMESPACE: &'static str = "object_store.s3";

    fn defaults() -> Value {
        json!({
            "bucket": "",
            "region": "us-east-1",
            "endpoint": "",
            "access_key_id": "",
            "secret_access_key": "",
            "allow_http": false,
            "virtual_hosted_style": false,
            "timeout": "10s"
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.bucket.trim().is_empty() {
            return Err(invalid("bucket is required"));
        }
        if self.region.trim().is_empty() {
            return Err(invalid("region is required"));
        }
        let plain_http = self
            .endpoint
            .get(..7)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"));
        if plain_http && !self.allow_http {
            return Err(invalid(
                "endpoint uses http:// but allow_http is false: set object_store.s3.allow_http = true or use an https:// endpoint",
            ));
        }
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "timeout",
            self.timeout,
            Duration::from_secs(1),
            Duration::from_secs(300),
        )
    }
}

fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: S3Settings::NAMESPACE,
        message: message.to_string(),
    }
}

/// `object_store.local.*`：本机目录后端。写了这一段，[`ObjectStorePlugin::new`](crate::ObjectStorePlugin::new) 就把对象存到 `root` 下，
/// 不再读 `object_store.s3`；两段同时配置时预检与 build 同样失败。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalSettings {
    /// 对象根目录，相对路径按进程工作目录解析，start 时不存在就创建。
    pub root: String,
}

kxed_core::config_section!(LocalSettings, plugins = [crate::ObjectStorePlugin]);

impl ConfigSection for LocalSettings {
    const NAMESPACE: &'static str = "object_store.local";

    fn defaults() -> Value {
        json!({ "root": "" })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.root.trim().is_empty() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "root is required".to_string(),
            });
        }
        Ok(())
    }
}
