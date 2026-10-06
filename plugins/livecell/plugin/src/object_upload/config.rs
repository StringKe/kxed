//! `livecell.uploads.s3.*`：S3 兼容存储的连接参数。凭据字段是 `SecretString`，
//! Debug 与报错都不回显；`LivecellPlugin::s3_uploads` 打开后缺 bucket 让启动失败。

use kxed_core::{ConfigError, ConfigSection, SecretString};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Deserialize)]
pub struct S3UploadSettings {
    pub bucket: String,
    pub region: String,
    /// 留空走 AWS 官方端点；MinIO、R2 等兼容存储填它们的 URL。
    pub endpoint: String,
    pub access_key_id: SecretString,
    pub secret_access_key: SecretString,
    /// 对象 key 的前缀段，上传落在 `<prefix>/<page>/<uuid>-<name>`。
    pub prefix: String,
    pub allow_http: bool,
    pub virtual_hosted_style: bool,
    /// 单次存储请求的上限，超时按存储暂不可用回 503。
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
}

kxed_core::config_section!(S3UploadSettings);

impl ConfigSection for S3UploadSettings {
    const NAMESPACE: &'static str = "livecell.uploads.s3";

    fn defaults() -> Value {
        json!({
            "bucket": "",
            "region": "us-east-1",
            "endpoint": "",
            "access_key_id": "",
            "secret_access_key": "",
            "prefix": "uploads",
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
        if super::prefix_path(&self.prefix).is_err() {
            return Err(invalid(
                "prefix must be a non-empty object path without `.` or `..` segments",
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
        namespace: S3UploadSettings::NAMESPACE,
        message: message.to_string(),
    }
}
