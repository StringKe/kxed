//! `object_store.s3.*`：S3 兼容存储的连接参数。凭据字段是 `SecretString`，Debug 与报错都不回显；注册 [`ObjectStorePlugin`](crate::object_store::ObjectStorePlugin) 后缺 bucket 让预检与 build 同样失败。
//! `object_store.local.*`：本机目录后端，见 [`LocalStoreConfig`](crate::object_store::LocalStoreConfig)。

use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// `object_store.disks.<name>.s3` 不经 section 合并缺省值，没写的键由 `serde(default)` 取 [`ConfigSection::defaults`]。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
#[non_exhaustive]
pub struct S3Config {
    pub bucket: String,
    pub region: String,
    /// 留空走 AWS 官方端点；MinIO、R2、RustFS 等兼容存储填它们的 URL。
    pub endpoint: String,
    pub access_key_id: SecretString,
    pub secret_access_key: SecretString,
    pub allow_http: bool,
    pub virtual_hosted_style: bool,
    /// 单次存储请求的上限，含客户端重试；超时按存储暂不可用处理。
    #[serde(with = "kxed_duration")]
    pub timeout: Duration,
}

kxed_core::config_section!(
    S3Config,
    owners = [crate::object_store::ObjectStorePlugin],
    cluster_consistent = ["bucket", "region", "endpoint"],
    secret_keys = ["access_key_id", "secret_access_key"]
);

impl ConfigSection for S3Config {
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

/// 取值与 [`ConfigSection::defaults`] 相同；serde 每次反序列化 `S3Config` 都先调用它，不能再经反序列化构造。
impl Default for S3Config {
    fn default() -> Self {
        Self {
            bucket: String::new(),
            region: "us-east-1".to_owned(),
            endpoint: String::new(),
            access_key_id: SecretString::from(""),
            secret_access_key: SecretString::from(""),
            allow_http: false,
            virtual_hosted_style: false,
            timeout: Duration::from_secs(10),
        }
    }
}

/// 不读配置直接构造 [`ObjectStoreClient::s3`](crate::object_store::ObjectStoreClient::s3) 的参数；构造出的值未经 `validate`。
impl S3Config {
    pub fn with_bucket(mut self, bucket: impl Into<String>) -> Self {
        self.bucket = bucket.into();
        self
    }

    pub fn with_region(mut self, region: impl Into<String>) -> Self {
        self.region = region.into();
        self
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    pub fn with_access_key_id(mut self, access_key_id: impl Into<SecretString>) -> Self {
        self.access_key_id = access_key_id.into();
        self
    }

    pub fn with_secret_access_key(mut self, secret_access_key: impl Into<SecretString>) -> Self {
        self.secret_access_key = secret_access_key.into();
        self
    }

    pub fn with_allow_http(mut self, allow_http: bool) -> Self {
        self.allow_http = allow_http;
        self
    }

    pub fn with_virtual_hosted_style(mut self, virtual_hosted_style: bool) -> Self {
        self.virtual_hosted_style = virtual_hosted_style;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: S3Config::NAMESPACE,
        message: message.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::S3Config;
    use kxed_core::{ConfigSection, ExposeSecret};

    #[test]
    fn the_serde_default_matches_the_section_defaults() {
        let parsed: S3Config = serde_json::from_value(S3Config::defaults()).unwrap();
        let unset = S3Config::default();
        assert_eq!(
            (&parsed.bucket, &parsed.region, &parsed.endpoint),
            (&unset.bucket, &unset.region, &unset.endpoint)
        );
        assert_eq!(
            parsed.access_key_id.expose_secret(),
            unset.access_key_id.expose_secret()
        );
        assert_eq!(
            parsed.secret_access_key.expose_secret(),
            unset.secret_access_key.expose_secret()
        );
        assert_eq!(
            (
                parsed.allow_http,
                parsed.virtual_hosted_style,
                parsed.timeout
            ),
            (unset.allow_http, unset.virtual_hosted_style, unset.timeout)
        );
    }
}
